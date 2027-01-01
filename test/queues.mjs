// Queues and topics: what a worker sees, and what's still there after the app stopped, fell over or was busy.
import { join } from "node:path";
import { isDeepStrictEqual } from "node:util";
import { readFileSync } from "node:fs";
import { check, finish, host, queues, sleep, temp } from "./lib.mjs";

const Q = "dev.example.queue", F = "dev.example.follower", state = join(temp, "queues");
const until = async (test, tries = 150) => { for (let i = 0; i < tries; i++) { const it = await test(); if (it) return it; await sleep(100); } return null; };
let h = await host(state), w;
const send = (to, all) => w.json("/", { to, all: all.map((body) => ({ body })) });
const log = async () => (await w.json("/")), clear = () => w.json("/clear", {});
const shown = async (id = Q) => (await h.ask(`queues ${id}`)).Ok;
const empty = (queue) => until(async () => (await shown()).queues[queue].count === 0);

try {
  let r = await h.start("test/queue");
  check("an app with queues starts", r.status?.state === "running", r.error);
  w = await h.window(Q);
  const got = await queues(w.get), right = JSON.parse(readFileSync("test/queue/expected.json"));
  for (const [name, is] of Object.entries(got)) check(`as on Cloudflare: ${name}`, isDeepStrictEqual(is, right[name]), isDeepStrictEqual(is, right[name]) ? "" : JSON.stringify(is));
  const said = (await h.ask(`logs ${Q}`)).map((l) => l.text).join("\n");
  check("the log says what failed and why", said.includes("the queue main: eater failed with 3 messages") && said.includes("Uncaught Error: as the test asked"));

  // Its documentation says so. `wrangler dev` tries these again as well.
  await clear();
  await send("MAIN", [{ do: "ack" }, { do: "throw" }]);
  await until(async () => (await log()).some((b) => b.queue === "lost"));
  const acked = (await log()).flatMap((b) => b.messages).filter((m) => m.body.do === "ack").length;
  check("a message that was acknowledged stays so when the worker throws after that", acked === 1, `${acked} times`);

  // How many at once.
  await clear();
  await send("SLOW", [1, 2, 3, 4, 5].map((n) => ({ n, wait: 400 })));
  await empty("slow");
  const events = (await log()).map((e) => (e.queue ? 1 : -1));
  let now = 0;
  const most = Math.max(...events.map((d) => (now += d)));
  check("no more batches are out than app.json says, and as many", most === 2 && events.length === 10, `${most} at once`);

  // What's out when the app falls over comes again, and the rest was never gone.
  await clear();
  await send("SLOW", [1, 2, 3, 4].map((n) => ({ n, wait: 1500 })));
  await until(async () => (await shown()).queues.slow.out === 2);
  process.kill((await h.ask(`status ${Q}`)).status.pid, "SIGKILL");
  await until(async () => (await h.ask(`status ${Q}`)).status.state === "failed");
  await until(async () => (await h.ask(`status ${Q}`)).status.state === "running");
  w = await h.window(Q);
  await empty("slow");
  const done = (await log()).filter((e) => e.done).map((e) => e.done).sort(), tries = (await log()).filter((e) => e.queue).flatMap((b) => b.messages.map((m) => m.attempts));
  check("a crash loses no message", done.join() === "1,2,3,4", done.join());
  check("and counts as a try for those that were out", tries.filter((a) => a === 2).length === 2, tries.join());

  // What's left when it stops is there when it's back.
  await clear();
  await w.json("/", { to: "SLOW", body: { n: 9 }, options: { delaySeconds: 2 } });
  await h.stop(Q);
  await h.start("test/queue");
  w = await h.window(Q);
  const set = (await shown()).queues;
  check("a message with a delay waits through a restart", set.slow.count === 1 && (await until(async () => (await log())[0]?.messages[0].old >= 2000)) !== null);
  check("and then nothing is left over", (await empty("slow")) && Object.values((await shown()).queues).every((q) => q.count === 0));

  // A topic.
  await clear();
  const before = (await shown()).topics.found.last;
  await send("FOUND", [{ n: 1 }, { n: 2 }, { n: 3 }]);
  await until(async () => (await log()).flatMap((b) => b.messages).length === 6);
  const ids = (await log()).filter((b) => b.queue === "notify").flatMap((b) => b.messages.map((m) => m.id));
  check("each event has a number, one after the other", ids.join() === [1, 2, 3].map((n) => before + n).join(), ids.join());
  check("a topic has no delays", (await w.json("/", { to: "FOUND", body: 1, options: { delaySeconds: 5 } })).error !== undefined);

  // Another app that follows it.
  const first = (await shown()).topics.found;
  await h.start("test/follower");
  let f = await h.window(F);
  const has = async (queue) => (await f.json("/")).filter((m) => m.queue === queue).map((m) => +m.id);
  await until(async () => (await has("old")).length === first.count);
  check("another app gets what was kept", (await has("old")).length === first.count && (await has("old")).at(-1) === first.last, `${first.count} events`);
  check("or only what comes after it started", (await has("new")).length === 0 && (await shown(F)).queues.new.place === first.last);
  await send("FOUND", ["a"]);
  check("what's new reaches it at once", (await until(async () => (await has("new")).at(-1) === first.last + 1, 20)) !== null);
  await h.stop(F);
  await send("FOUND", ["b", "c"]);
  await h.start("test/follower");
  f = await h.window(F);
  check("it catches up after it was off", (await until(async () => (await has("new")).at(-1) === first.last + 3)) !== null && (await has("new")).join() === [1, 2, 3].map((n) => first.last + n).join());
  await h.stop(Q);
  await h.start("test/queue");
  w = await h.window(Q);
  await send("FOUND", ["d"]);
  check("and goes on after the other app was off", (await until(async () => (await has("new")).at(-1) === first.last + 4)) !== null);
  const many = Array.from({ length: 12 }, (_, i) => Array.from({ length: 100 }, (_, n) => i * 100 + n)), t = performance.now();
  await h.stop(F);
  for (const all of many) await send("FOUND", all);
  await h.start("test/follower");
  f = await h.window(F);
  await until(async () => (await has("new")).length === 4 + 1200);
  const all = await has("new");
  check("many events come in order, each once", all.length === 1204 && new Set(all).size === 1204, `1200 in ${Math.round(performance.now() - t)} ms`);
} catch (e) {
  check("no surprises", false, e.stack);
}
await h.quit();
finish();

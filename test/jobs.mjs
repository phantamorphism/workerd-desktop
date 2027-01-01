// Jobs: what goes in and comes out, the limits, and that nothing is left running.
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { check, finish, gone, host, sleep, temp, tree } from "./lib.mjs";

const J = "dev.example.job", state = join(temp, "jobs"), runs = (job) => join(state, J, "jobs", job);
const until = async (test, tries = 100) => { for (let i = 0; i < tries; i++) { const it = await test(); if (it) return it; await sleep(50); } return null; };
/** Processes that look like this, whoever started them. */
const like = (what) => execFileSync("ps", ["-A", "-o", "pid=,args="]).toString().split("\n").filter((l) => l.includes(what) && !l.includes("ps -A")).map((l) => +l.trim().split(" ")[0]);
let h = await host(state), w;
const create = (job, what) => w.json(`/${job}/create`, what), ask = (job, call, id) => w.json(`/${job}/${call}/${id}`);
const done = async (job, what) => ask(job, "wait", await create(job, what));

try {
  let r = await h.start("test/job");
  check("an app with jobs starts", r.status?.state === "running", r.error);
  w = await h.window(J);

  // In and out.
  const id = await create("WORK", { id: "first", params: { lang: "en" }, args: ["upper", "0.5"], files: { "in/words.txt": "some words\n" } });
  check("a run has the id that it was given", id === "first", JSON.stringify(id));
  check("it says how far it is", (await until(async () => (await ask("WORK", "status", id)).progress === "half way")) !== null);
  r = await ask("WORK", "wait", id);
  check("its output comes back", r.status === "complete" && r.exitCode === 0 && r.output === '{"lang":"en"}' && r.ended >= r.started && r.started >= r.created, JSON.stringify(r));
  check("and its files", (await (await w.get(`/WORK/file/${id}/out.txt`)).text()) === "SOME WORDS\n");
  check("which it can list", JSON.stringify(await ask("WORK", "files", id)) === '[{"name":"in/words.txt","size":11},{"name":"out.txt","size":11}]');
  check("a file that isn't there is null", (await w.json(`/WORK/file/${id}/nope`)) === null);
  const said = await h.ask(`logs ${J}`);
  check("what it says on stderr is in the log", said.some((l) => l.source === "work" && l.text === "a line for the log") && !said.some((l) => l.text.includes("half way")));
  check("the queue hears that it's over", (await until(async () => (await w.json("/heard")).some((m) => m.id === "first" && m.job === "work" && m.status === "complete"))) !== null);
  check("an id can't be used twice", /has a run called first already/.test((await create("WORK", { id: "first" })).threw));
  r = await done("WORK", { args: ["env", "a b", "$HOME", "*"] });
  const lines = r.output.trim().split("\n");
  check("arguments arrive as they are, with no shell between", lines.slice(3).join("|") === "a b|$HOME|*", lines.slice(3).join("|"));
  check("it works in a folder of its own, and hears nothing of Cell's", lines[0] === join(runs("work"), r.id, "files") && lines[1] === "1" && lines[2] === r.id);
  const big = await create("WORK", { stream: { name: "big.bin", chunks: 40 }, args: ["wait", "0"] });
  check("a large file streams in", (await ask("WORK", "files", big)).find((f) => f.name === "big.bin")?.size === 40 * 1024 * 1024);
  check("and out", (await (await w.get(`/WORK/file/${big}/big.bin`)).arrayBuffer()).byteLength === 40 * 1024 * 1024);
  r = await create("WORK", { id: "broken", broken: true, args: ["env"] });
  check("a file that breaks off on its way in says why, and its job never runs", /the download stopped/.test(r.threw) && /no run called broken/.test((await ask("WORK", "status", "broken")).threw) && !existsSync(join(runs("work"), "broken")), JSON.stringify(r));
  const empty = await create("WORK", { files: { "none.txt": "" }, args: ["env"] });
  check("one with nothing in it is a file", (await ask("WORK", "files", empty)).find((f) => f.name === "none.txt")?.size === 0);
  const escapes = await Promise.all(["../run.json", "/etc/passwd", "a/../../x", "."].map((name) => create("WORK", { files: { [name]: "x" } })));
  check("no file goes outside that folder", escapes.every((e) => /isn't the name of a file/.test(e.threw)), escapes.map((e) => e.threw).join(" | "));
  r = await done("WORK", { args: ["link"] });
  check("nor is one read from there", (await w.json(`/WORK/file/${r.id}/name`)) === null);

  // What can go wrong.
  r = await done("WORK", { args: ["fail"] });
  check("a program that fails says so", r.status === "errored" && r.exitCode === 3 && r.error.message === "it ended with code 3" && r.output === "what went before\n", r.error?.message);
  r = await done("NONE", {});
  check("so does one that isn't there", r.status === "errored" && r.error.name === "NotStarted", r.error?.message);
  const t = Date.now();
  r = await done("WORK", { args: ["leave", "30"] });
  check("one that takes too long is ended", r.status === "errored" && r.error.name === "Timeout" && Date.now() - t < 6000, `${r.error?.message}, after ${Date.now() - t} ms`);
  check("with everything that it started", like("sleep 987").length === 0);
  r = await done("SMALL", {});
  check("so is one that takes too much memory", r.error?.name === "Memory", r.error?.message);
  const stop = await create("WORK", { args: ["wait", "1.9"] });
  await until(async () => (await ask("WORK", "status", stop)).status === "running");
  await ask("WORK", "terminate", stop);
  r = await ask("WORK", "wait", stop);
  check("one can be ended", r.status === "terminated" && r.ended - r.started < 1500, r.status);
  await ask("WORK", "restart", "first");
  r = await ask("WORK", "wait", "first");
  check("and run again, with the files it had", r.status === "complete" && r.output === '{"lang":"en"}');
  await ask("WORK", "delete", "first");
  check("and taken away", /has no run called first/.test((await ask("WORK", "status", "first")).threw) && !existsSync(join(runs("work"), "first")));

  // Taking turns, and an app that stops.
  const all = await Promise.all(Array.from({ length: 5 }, () => create("BUSY", {})));
  const states = async () => Promise.all(all.map(async (id) => (await ask("BUSY", "status", id)).status));
  const now = await states();
  check("no more run at once than app.json says", now.filter((s) => s === "running").length === 2 && now.filter((s) => s === "queued").length === 3, now.join());
  await h.stop(J);
  check("stopping the app ends its jobs", await gone(like("work.sh wait 1")));
  await h.start("test/job");
  w = await h.window(J);
  const ends = await Promise.all(all.map((id) => ask("BUSY", "wait", id)));
  check("those that waited run when it's back, and the others say what happened", ends.filter((e) => e.status === "complete").length === 3 && ends.filter((e) => e.error?.name === "Interrupted").length === 2, ends.map((e) => e.status).join());

  // However the host goes.
  for (const how of ["quits", "is killed"]) {
    await create("BUSY", {});
    await create("WORK", { args: ["leave", "60"] });
    await until(() => like("sleep 987").length > 0);
    const kids = [...tree(h.p.pid).map((p) => p.pid), ...like("sleep 987")];
    if (how === "quits") await h.quit(); else h.p.kill("SIGKILL");
    check(`nothing is left running when the host ${how}`, kids.length >= 6 && (await gone(kids)), `${kids.length} processes`);
    h = await host(state);
    await h.start("test/job");
    w = await h.window(J);
  }
  check("the queue hears about those as well", (await until(async () => (await w.json("/heard")).filter((m) => m.status === "errored").length >= 4)) !== null);
  check("each run has a folder", readdirSync(runs("busy")).length === 7, readdirSync(runs("busy")).length);
} catch (e) {
  check("no surprises", false, e.stack);
}
await h.quit();
finish();

// Holds an app still while it writes, copies its data, and puts a copy in its place.
import { execFile } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync } from "node:fs";
import { join } from "node:path";
import { promisify } from "node:util";
import { alive, check, finish, gone, host, sleep, temp, tree } from "./lib.mjs";

const K = "dev.example.kept", state = join(temp, "hold"), live = join(state, K), room = join(state, ".restore", K);
// Never one of the Sync calls while something writes: those would hold the writers up too, and prove nothing.
const run = promisify(execFile), copy = (from, to) => run("cp", ["-R", `${from}/.`, to]);
let h = await host(state), ids = [];

try {
  let r = await h.start("test/kept");
  check("the app starts", r.status?.state === "running", r.error);
  let w = await h.window(K, "/state");
  const pid = r.status.pid, stat = async () => (await run("ps", ["-o", "stat=", "-p", pid])).stdout.trim()[0];
  for (let i = 0; i < 20; i++) await w.get("/add?of=big&pad=300000");

  r = await h.ask(`hold ${K}`);
  check("it can be held still", r.runs === true && (await stat()) === "T", r.error);
  let answered = false;
  const waits = w.json("/add").then((n) => { answered = true; return n; });
  await sleep(300);
  check("a request waits meanwhile", !answered);
  r = await h.ask("release");
  check("and is answered after", r.error === null && (await waits) === 1, r.error);

  // Copies while it writes, each opened by workerd.
  let on = true, writes = 0, acked = 0;
  const load = async (path, then = () => {}) => { while (on) { then(await w.json(path)); writes++; } };
  const all = [load("/add?pad=2000", (n) => { acked = n; }), load("/add?of=big&pad=300000"), load("/add?of=big&pad=5000"), load("/put?size=100000"), load("/put?size=3000"), load("/send?n=1")];
  const copies = [];
  let longest = 0;
  for (let i = 0; i < 12; i++) {
    await sleep(Math.random() * 250);
    const to = join(temp, `copy-${i}`), before = acked;
    mkdirSync(to);
    const t = performance.now();
    await h.ask(`hold ${K}`);
    await copy(live, to);
    const { error } = await h.ask("release");
    longest = Math.max(longest, performance.now() - t);
    copies.push({ to, before, error });
  }
  on = false;
  await Promise.all(all);
  check("nothing went on too soon", copies.every((c) => c.error === null));
  const other = await host(join(temp, "opened")), wrong = [];
  for (const { to, before } of copies) {
    const at = join(temp, "opened", K);
    rmSync(at, { recursive: true, force: true });
    renameSync(to, at);
    rmSync(join(at, "lock"));
    const { error } = await other.start("test/kept");
    if (error) { wrong.push(error); continue; }
    const c = await other.window(K, "/state"), [main, big, files] = [await c.json("/state"), await c.json("/state?of=big"), await c.json("/files")];
    // A file is there before the app notes it, so one or two can be ahead. None can be behind.
    if (!main.fits || main.count < before || !big.fits || files.broken.length || files.count < files.noted || files.count > files.noted + 2) wrong.push({ before, main, big, files });
    await other.stop(K);
  }
  await other.quit();
  check("every copy is whole, and has all that was answered by then", wrong.length === 0, wrong.length ? JSON.stringify(wrong) : `${copies.length} copies during ${writes} writes, held for ${Math.round(longest)} ms at most`);

  // What gets in the way.
  await h.ask(`hold ${K}`);
  let t = Date.now();
  r = await h.stop(K);
  check("it can be stopped while it's held", r.status.state === "stopped" && Date.now() - t < 2500 && !alive(pid), `${Date.now() - t} ms`);
  r = await h.ask("release");
  check("and whoever held it hears of that", /stopped, or went on/.test(r.error), r.error);
  r = await h.ask(`hold ${K} 700`);
  t = Date.now();
  check("one that's stopped can be held too", r.runs === false, r.error);
  r = await h.start("test/kept");
  check("and starts only after that", r.status?.state === "running" && Date.now() - t >= 690, r.error ?? `${Date.now() - t} ms`);
  const is = async (state) => { for (let i = 0; i < 100; i++) { if ((await h.ask(`status ${K}`)).status.state === state) return true; await sleep(50); } return false; };
  process.kill(r.status.pid, "SIGKILL");
  await is("failed");
  r = await h.ask(`hold ${K} 10`);
  check("so can one that fell over", r.runs !== undefined, r.error);
  check("and it still comes back", await is("running"));

  // Other data in its place.
  w = await h.window(K, "/state");
  const now = await w.json("/state"), port = readFileSync(join(live, "port"), "utf8");
  await h.ask(`hold ${K}`);
  mkdirSync(join(room, "part"), { recursive: true });
  await copy(live, join(room, "part"));
  await h.ask("release");
  await w.json("/add");
  r = await h.ask(`swap ${K}`);
  check("with no data ready, nothing happens", /no data ready/.test(r.error) && existsSync(live), r.error);
  rmSync(join(room, "part/port"));
  renameSync(join(room, "part"), join(room, "new"));
  r = await h.ask(`swap ${K}`);
  const old = r.old;
  check("other data takes its place, and the old is kept", !!old && existsSync(join(old, "objects")) && !existsSync(join(room, "new")), r.error);
  await h.start("test/kept");
  w = await h.window(K, "/state");
  check("the app has the data from before", (await w.json("/state")).count === now.count && readFileSync(join(live, "port"), "utf8") === port);

  // Cell is killed between the two renames, and while it holds an app.
  await h.stop(K);
  await h.quit();
  renameSync(live, join(room, "old-9999999999999"));
  renameSync(old, join(room, "new"));
  h = await host(state);
  await h.start("test/kept");
  w = await h.window(K, "/state");
  check("a swap that was cut short is finished at the next start", (await w.json("/state")).count === now.count + 1 && readdirSync(room).join() === "old-9999999999999");
  await h.ask(`hold ${K}`);
  ids = tree(h.p.pid).map((p) => p.pid);
  h.p.kill("SIGKILL");
  check("nothing stays behind when Cell is killed while it holds an app", ids.length > 1 && (await gone(ids)));
  h = await host(state);
  r = await h.start("test/kept");
  check("and the app starts as usual", r.status?.state === "running", r.error);

  // Its supervisor is killed as well, so that nobody stops workerd.
  const left = r.status.pid, [, supervisor] = [h.p.pid, tree(h.p.pid)[0].pid];
  process.kill(supervisor, "SIGKILL");
  h.p.kill("SIGKILL");
  await h.exited;
  const alone = alive(left);
  h = await host(state);
  r = await h.ask(`hold ${K}`);
  check("a workerd that nobody looks after is ended before anyone reads its data", alone && r.runs === false && (await gone([left])), r.error);
  await h.ask("release");
  r = await h.start("test/kept");
  check("and the app starts after that", r.status?.state === "running", r.error);
} catch (e) {
  check("no surprises", false, e.stack);
}
await h.quit();
finish();

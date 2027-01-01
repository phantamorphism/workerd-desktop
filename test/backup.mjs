// Backups of real apps through Cell's core: while they run, back again, and with everything that can go wrong.
import { execFile } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { join, resolve } from "node:path";
import { check, core as program, coreEnv, coreTree, finish, gone, serve, sleep, temp } from "./lib.mjs";

const K = "dev.example.kept";
const until = async (test, tries = 150) => { for (let i = 0; i < tries; i++) { const it = await test(); if (it) return it; await sleep(100); } return null; };

/** A core with its own data, and what one does with it. */
function cell(name) {
  const env = coreEnv(name, { CELL_NAME: name }), data = join(temp, name);
  const it = {
    data, live: (id) => join(data, "apps", id),
    async start(...apps) { it.p = await serve(env, ...apps); },
    async stop() { it.p.kill("SIGTERM"); await it.p.code; },
    async kill() { const all = coreTree(data).map((p) => p.pid); process.kill(all[0], "SIGKILL"); await it.p.code; await gone(all); },
    ask: (command, args = {}) => new Promise((done, no) => {
      const r = request({ socketPath: JSON.parse(readFileSync(join(data, "core.json"))).socket, method: "POST", path: `/api/${command}` }, (a) => {
        let s = "";
        a.on("data", (d) => { s += d; }).on("end", () => (a.statusCode === 200 ? done(JSON.parse(s)) : done({ error: JSON.parse(s) })));
      });
      r.on("error", no).end(JSON.stringify(args));
    }),
    cli: (...args) => new Promise((done) => execFile(program, args, { env }, (e, out, err) => done({ code: e?.code ?? 0, out, err }))),
    async app(id) {
      const url = await until(async () => { const u = await it.ask("window_url", { id, path: "/" }); return typeof u === "string" && u; });
      const r = await fetch(url, { redirect: "manual" }), headers = { cookie: r.headers.get("set-cookie").split(";")[0] }, origin = new URL(url).origin;
      return (path, opts = {}) => fetch(origin + path, { headers, ...opts }).then((r) => r.json());
    },
    status: async (id) => (await it.ask("apps")).find((a) => a.id === id)?.status.state,
    copies: async (id) => (await it.ask("backups", { id })).copies,
  };
  return it;
}
const copyOf = (name) => { const dir = join(temp, "apps", name); cpSync(`test/${name}`, dir, { recursive: true }); return dir; };
const place = join(temp, "place");
mkdirSync(place);
const one = cell("one"), two = cell("two");

try {
  const kept = copyOf("kept");
  await one.start(kept);
  await one.ask("start", { id: K });
  let get = await one.app(K);
  check("without a place, it says what to do", /choose where/.test((await one.ask("back_up", { id: K })).error) && /--to/.test((await one.cli("backup")).out));
  check("a place has to be there, and not in the data itself", /no such folder/.test((await one.cli("backup", "--to", join(temp, "nowhere"))).err) && /outside it/.test((await one.ask("set_backup", { backup: { to: { folder: one.live("") } } })).error));

  // Copies during writes.
  for (let i = 0; i < 5; i++) { await get("/add?pad=5000"); await get("/put?size=200000"); await get("/send?n=1"); }
  let r = await one.cli("backup", "--to", place);
  check("the command takes a folder and copies every app", r.code === 0 && /Backups go to .*every hour.*30 days/.test(r.out) && /copied as [0-9a-f]{16}/.test(r.out), r.err || r.out.trim());
  const first = (await one.copies(K))[0];
  const atFirst = { main: await get("/state"), files: await get("/files") };
  let on = true, writes = 0, acked = 0;
  const load = async (path, then = () => {}) => { while (on) { then(await get(path)); writes++; } };
  const all = [load("/add?pad=3000", (n) => { acked = n; }), load("/add?of=big&pad=200000"), load("/add?of=big&pad=200000"), load("/put?size=50000"), load("/send?n=1")];
  const during = [];
  let held = 0;
  for (let i = 0; i < 6; i++) {
    await sleep(Math.random() * 300);
    const before = acked, made = await one.ask("back_up", { id: K });
    held = Math.max(held, made.held);
    during.push({ before, made });
  }
  on = false;
  await Promise.all(all);
  check("copies are made while it writes", during.every((d) => d.made.copy && !d.made.same && d.made.copy.damaged === 0), `6 copies during ${writes} writes, held for ${held} ms at most`);
  await sleep(300);
  await one.ask("back_up", { id: K });
  const same = await one.ask("back_up", { id: K }), files = readdirSync(join(place, K)).length;
  check("when nothing changed there is no new one, and it isn't held up", same.same && same.held === 0 && files === 1, JSON.stringify(same));

  // Back to each of them.
  const wrong = [];
  for (const { before, made } of during) {
    const back = await one.ask("restore", { id: K, by: made.copy.by, check: made.copy.check });
    get = await one.app(K);
    const [main, big, f] = [await get("/state"), await get("/state?of=big"), await get("/files")];
    if (back.error || back.aside || back.stopped || !main.fits || main.count < before || !big.fits || f.broken.length || f.count < f.noted || f.count > f.noted + 1) wrong.push({ back, before, main, big, f });
  }
  check("each one comes back whole, with all that was answered by then", wrong.length === 0, JSON.stringify(wrong.slice(0, 2)));
  const now = await get("/state");
  r = await one.cli("restore", "kept", first.check.slice(0, 6));
  get = await one.app(K);
  check("the command puts one back too, and the app runs again", r.code === 0 && JSON.stringify({ main: await get("/state"), files: await get("/files") }) === JSON.stringify(atFirst), r.err || r.out.trim());
  const twins = (await one.ask("backups", { id: K })).copies;
  check("no two copies have the same name", new Set(twins.map((c) => c.check)).size === twins.length);
  const undo = /is a backup too: ([0-9a-f]{16})/.exec(r.out)?.[1];
  r = await one.cli("copies", K);
  check("what was there before is a backup as well", r.out.includes(`${undo}  `) && /from before another one was put back/.test(r.out.split("\n").find((l) => l.includes(undo))));
  await one.cli("restore", K, undo);
  get = await one.app(K);
  check("so going back can be undone", (await get("/state")).count === now.count);
  check("nothing is left beside the data", !existsSync(join(one.data, "apps/.restore")) && !(existsSync(join(one.data, "apps/.backup")) && readdirSync(join(one.data, "apps/.backup")).length));

  // What fails leaves the app as it is.
  const before = await get("/state"), victim = (await one.copies(K)).find((c) => c.check === first.check);
  check("a copy that isn't there", /isn't there any more/.test((await one.ask("restore", { id: K, by: victim.by, check: "0123456789abcdef" })).error) && /isn't one of/.test((await one.cli("restore", K, "ffff")).err));
  const pieces = join(place, K, victim.by, "data"), moved = `${pieces}-moved`;
  renameSync(pieces, moved);
  const broken = await one.ask("restore", { id: K, by: victim.by, check: victim.check });
  const unharmed = await get("/state");
  check("a copy with parts missing", /missing/.test(broken.error) && JSON.stringify(unharmed) === JSON.stringify(before) && (await one.status(K)) === "running", broken.error);
  renameSync(moved, pieces);
  renameSync(place, `${place}-off`);
  await get("/add");
  const off = await one.ask("back_up", { id: K });
  check("a disk that isn't connected", /isn't there/.test(off.error) && !existsSync(place) && /isn't there/.test((await one.ask("backups", { id: K })).error), off.error);
  renameSync(`${place}-off`, place);
  check("and it says so afterwards", /The last try, at .*, failed: .*isn't there/.test((await one.cli("copies", K)).out));

  // Cell is killed at any moment while data is put back. The app has the one or the other, whole.
  for (let i = 0; i < 40; i++) await get("/put?size=300000");
  const larger = (await one.ask("back_up", { id: K })).copy, count = (await get("/files")).count, found = [];
  const room = join(one.data, "apps/.restore", K), inRoom = (start) => existsSync(room) && readdirSync(room).some((f) => f.startsWith(start));
  let t = Date.now();
  await one.ask("restore", { id: K, by: first.by, check: first.check });
  await one.ask("restore", { id: K, by: larger.by, check: larger.check });
  const takes = (Date.now() - t) / 2;
  // At moments all along the way, and right when the data is ready and when it has just been swapped.
  const moments = [0.02, 0.2, 0.4, 0.6, 0.8, 1, 1.2].map((part) => () => sleep(part * takes)).concat(["new", "old-", "new", "old-"].map((start) => async () => { while (!inRoom(start)) await sleep(1); }));
  for (const moment of moments) {
    const from = (await (await one.app(K))("/files")).count, to = from === count ? first : larger;
    one.ask("restore", { id: K, by: to.by, check: to.check }).catch(() => {});
    await moment();
    await one.kill();
    await one.start();
    await one.ask("start", { id: K });
    get = await one.app(K);
    const f = await get("/files"), s = await get("/state");
    found.push({ changed: f.count !== from, whole: s.fits && !f.broken.length && (f.count === count || f.count === atFirst.files.count) });
  }
  check("killed while it puts data back, it has the one or the other", found.every((f) => f.whole) && found.some((f) => f.changed) && found.some((f) => !f.changed), `${found.filter((f) => f.changed).length} of ${found.length} had got to the other`);
  await one.ask("back_up", { id: K });
  check("and what was put aside became a backup at last", !existsSync(join(one.data, "apps/.restore", K)) && (await one.ask("backups", { id: K })).failed === undefined);

  // By itself.
  const went = join(one.data, "backup", K, "went.json");
  await get("/add");
  const n = (await one.copies(K)).length;
  await one.stop();
  writeFileSync(went, JSON.stringify({ ...JSON.parse(readFileSync(went)), tried: 0 }));
  const due = JSON.parse(readFileSync(went)).good;
  await one.start();
  const auto = await until(async () => { const c = await one.copies(K); return c.length > n && c[0]; });
  check("when it's time, it makes one by itself", auto?.why === "time" && JSON.parse(readFileSync(went)).good > due, JSON.stringify(auto));

  // Another Cell, as on a new computer.
  await two.start(kept);
  await two.ask("start", { id: K });
  await (await two.app(K))("/add");
  await two.cli("backup", "--to", place);
  const theirs = (await two.copies(K)).filter((c) => !c.own);
  check("another Cell with this place sees them", theirs.length >= n && theirs.some((c) => c.check === first.check) && /, by one-/.test((await two.cli("copies", K)).out));
  const over = await two.ask("restore", { id: K, by: first.by, check: first.check });
  check("and can take one over", over.before && JSON.stringify(await (await two.app(K))("/state")) === JSON.stringify(atFirst.main), over.error);

  // An app that follows another one's events keeps hearing of new ones.
  const Q = "dev.example.queue", F = "dev.example.follower";
  for (const name of ["queue", "follower"]) await two.ask("open", { dir: copyOf(name) });
  const q = async (what) => (await two.app(Q))("/", { method: "POST", body: JSON.stringify(what) });
  const heard = async () => JSON.stringify(await (await two.app(F))("/"));
  await q({ to: "FOUND", body: "a1" });
  await until(async () => (await heard()).includes("a1"));
  const early = (await two.ask("back_up", { id: Q })).copy;
  for (const body of ["a2", "a3", "a4"]) await q({ to: "FOUND", body });
  await until(async () => (await heard()).includes("a4"));
  const queued = await two.ask("restore", { id: Q, by: early.by, check: early.check });
  await q({ to: "FOUND", body: "b1" });
  check("whoever follows a topic misses nothing after it went back", (await until(async () => (await heard()).includes("b1"))) === true, queued.error ?? (await heard()).slice(0, 300));

  // Left out, moved elsewhere, and off.
  const other = join(temp, "other");
  mkdirSync(other);
  await one.ask("set_backup", { backup: { to: { folder: other }, without: [K] } });
  check("an app can be left out", Object.keys(await one.ask("back_up_all", { why: "update" })).length === 0 && (await one.ask("backups", { id: K })).without);
  await one.ask("set_backup", { backup: { to: { folder: other } } });
  const fresh = (await one.ask("back_up_all", { why: "update" }))[K];
  check("a new place gets everything", fresh.Ok?.copy.why === "update" && !fresh.Ok.same && (await one.copies(K)).length === 1, JSON.stringify(fresh));
  await one.cli("backup", "--to", "off");
  check("off is off", /Backups are off/.test((await one.cli("backup")).out) && (await one.copies(K)).length === 0);
  check("the copies are for this user only", (statSync(join(other, K)).mode & 0o777) === 0o700);
} catch (e) {
  check("no surprises", false, e.stack);
}
for (const c of [one, two]) await c.stop().catch(() => {});
finish();

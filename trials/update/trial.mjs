// What happens today when Cell changes under a core that runs, and whether switching between whole folders of
// programs can put a bad update back. Nothing in Cell uses this: see README.md beside it.
//   npm ci && cargo build -p cell-core && node trials/update/trial.mjs [a cell-core whose hello has one more field]
import { spawn, spawnSync } from "node:child_process";
import { constants, copyFileSync, cpSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, symlinkSync, readlinkSync, utimesSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const require = createRequire(import.meta.url), temp = mkdtempSync(join(tmpdir(), "cell-update-"));
const esbuild = join(dirname(require.resolve(`@esbuild/${process.platform}-${process.arch}/package.json`)), "bin/esbuild");
const say = (name, ok, detail = "") => { console.log(`${ok ? "ok  " : "FAIL"} ${name}${detail === "" ? "" : `: ${detail}`}`); if (!ok) process.exitCode = 1; };

/** A version: one folder with every program that belongs together. */
let made = 0;
function version(name, { core = "target/debug/cell-core", workerd = require("workerd").default } = {}) {
  const dir = join(temp, "versions", name);
  mkdirSync(dir, { recursive: true });
  for (const [to, from] of [["cell-core", core], ["workerd", workerd], ["esbuild", esbuild]]) copyFileSync(from, join(dir, to), constants.COPYFILE_FICLONE);
  utimesSync(join(dir, "cell-core"), 1_700_000_000 + ++made, 1_700_000_000 + made); // Cell tells builds apart by this
  return dir;
}
/** A version whose core or workerd ends at once. */
function broken(name, program) {
  const dir = version(name);
  rmSync(join(dir, program));
  writeFileSync(join(dir, program), "#!/bin/sh\necho 'this one is broken' >&2\nexit 1\n", { mode: 0o755 });
  return dir;
}
function app(id) {
  const dir = join(temp, "apps", id);
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "app.json"), JSON.stringify({ id, name: id, compatibilityDate: "2026-12-01", workers: { web: { main: "web.js", objects: { Count: {} }, bindings: { COUNT: { object: "Count" } } } } }));
  writeFileSync(join(dir, "web.js"), `import { DurableObject } from "cloudflare:workers";
export class Count extends DurableObject { async add() { const n = (await this.ctx.storage.get("n") ?? 0) + 1; await this.ctx.storage.put("n", n); return n; } }
export default { async fetch(r, env) { return new Response(String(await env.COUNT.get(env.COUNT.idFromName("a")).add())); } };`);
  return dir;
}

/** One folder of data, and what can be asked of the core on it. */
function cell(name) {
  const data = join(temp, "data", name), env = { PATH: process.env.PATH, HOME: temp, CELL_DATA: data, CELL_SECRETS: "file" };
  const self = {
    data,
    run: (dir, ...args) => { const r = spawnSync(join(dir, "cell-core"), args, { env, encoding: "utf8", timeout: 20_000 }); return { code: r.status, out: (r.stdout + r.stderr).trim() }; },
    found: () => { try { return JSON.parse(readFileSync(join(data, "core.json"))); } catch { return null; } },
    ask: (command, args = {}) => new Promise((done, fail) => {
      const at = self.found();
      if (!at) return fail(new Error("no core"));
      request({ socketPath: at.socket, path: `/api/${command}`, method: "POST", headers: { host: "cell" } }, (r) => { let s = ""; r.on("data", (d) => (s += d)).on("end", () => (r.statusCode === 200 ? done(JSON.parse(s)) : fail(new Error(s)))); }).on("error", fail).end(JSON.stringify(args));
    }),
    /** Counts one up in the app, which shows that it runs and has its data. */
    async count(id) {
      try {
        const url = await self.ask("window_url", { id, path: "/" }), first = await fetch(url, { redirect: "manual" });
        return +(await (await fetch(new URL(url).origin, { headers: { cookie: first.headers.get("set-cookie").split(";")[0] } })).text());
      } catch { return null; }
    },
    async until(f, ms = 15_000) { for (const end = Date.now() + ms; Date.now() < end; await sleep(25)) { const r = await f(); if (r) return r; } return null; },
    program: async () => { const at = self.found(); return at && dirname(readlinkSync(`/proc/${at.pid}/exe`)).split("/").at(-1); },
    stop: (dir) => self.run(dir, "stop"),
  };
  return self;
}

const V1 = version("v1"), V2 = version("v2"), A = app("app.a"), B = app("app.b");

// --- Today: whoever comes with another build takes over ---
async function takesOver() {
  const c = cell("takes-over");
  c.run(V1, "start", A);
  await c.until(() => c.count("app.a"));
  const t = Date.now();
  const end = c.run(V2, "start");
  const n = await c.until(() => c.count("app.a"));
  say("today: a new build takes over, and the app is back with its data", n === 2 && (await c.program()) === "v2", `${Date.now() - t} ms; ${end.out.split("\n")[0]}`);
  c.run(V1, "start");
  say("today: the old build takes it back just as easily, without asking", (await c.program()) === "v1", `v2 ran, then \`start\` from v1: ${await c.program()} runs`);
  await c.until(() => c.count("app.a"));
  await c.ask("change_settings", { place: "inside", resume: false, saveLogs: true, logMegabytes: 10 });
  c.run(V2, "start");
  await sleep(2500);
  say("today: with \"start the apps that ran\" off, an update leaves them stopped", (await c.count("app.a")) === null);
  c.stop(V2);
}
async function brokenToday() {
  const c = cell("broken-today"), bad = broken("bad-today", "cell-core");
  c.run(V1, "start", A);
  await c.until(() => c.count("app.a"));
  // The two steps of Client::find_or_start, one after the other: the old core is told to end, then the new one starts.
  await c.ask("quit").catch(() => {});
  const r = spawnSync(join(bad, "cell-core"), ["serve-apart"], { env: { CELL_DATA: c.data }, encoding: "utf8" });
  say("today: a new core that can't start leaves nothing running, and nothing puts the old one back", r.status === 1 && !(await c.until(() => c.found(), 1000)), r.stderr.trim());
}
async function helloToday(next) {
  const c = cell("hello"), newer = version("next", { core: next });
  c.run(V1, "start", A);
  const r = c.run(newer, "start");
  say("today: a new build whose `hello` has one more field can't take over at all", r.code === 1 && /missing field/.test(r.out), r.out);
  c.stop(V1);
}
async function settingsToday() {
  const c = cell("settings"), file = join(c.data, "settings.json");
  mkdirSync(c.data, { recursive: true });
  writeFileSync(file, JSON.stringify({ fromLater: "kept?" }));
  c.run(V1, "start");
  await c.ask("change_settings", { place: "inside", resume: true, saveLogs: true, logMegabytes: 20 });
  say("today: an older Cell drops a setting that it doesn't know", !readFileSync(file, "utf8").includes("fromLater"));
  c.stop(V1);
  writeFileSync(file, JSON.stringify({ sources: [{ git: { url: "https://example.com/apps" } }] }));
  const r = c.run(V1, "start");
  say("today: an older Cell doesn't start with a kind of source that it doesn't know", r.code === 1, r.out.split("\n")[0].replace(temp, ""));
  c.stop(V1);
}

// --- Proposed: the version that runs, and is known to work, makes the switch and can undo it ---
async function update(c, from, to, { copyData }) {
  const t = Date.now(), times = {}, link = join(c.data, "program");
  // 1. Try the new programs while everything goes on.
  for (const p of ["cell-core", "workerd"]) if (spawnSync(join(to, p), p === "workerd" ? ["--version"] : ["status"], { env: { HOME: temp, CELL_DATA: join(temp, "nowhere") } }).status !== 0) return { done: false, at: "before", why: `${p} doesn't run here` };
  const ran = Object.keys((await c.ask("hello")).running);
  times.tried = Date.now() - t;
  // 2. Stop, and keep what there is.
  const down = Date.now();
  c.stop(from);
  const kept = `${c.data}.before`;
  const keep = copyData ? () => true : (f) => !f.startsWith(join(c.data, "apps/"));
  rmSync(kept, { recursive: true, force: true });
  cpSync(c.data, kept, { recursive: true, filter: keep, mode: constants.COPYFILE_FICLONE, verbatimSymlinks: true });
  // 3. Switch and start. One rename, so there is always exactly one version in place.
  const point = (dir) => { symlinkSync(dir, `${link}.new`); renameSync(`${link}.new`, link); };
  point(to);
  c.run(to, "start");
  const up = await c.until(async () => { const s = await c.ask("apps").catch(() => null); return s && ran.every((id) => s.find((a) => a.id === id)?.status.state === "running"); }, 8000);
  if (up) return { done: true, down: Date.now() - down, ...times };
  // 4. Put back both, before anyone has used the new one.
  c.stop(from);
  if (copyData) { renameSync(c.data, `${c.data}.failed`); renameSync(kept, c.data); } else cpSync(kept, c.data, { recursive: true, force: true, verbatimSymlinks: true });
  point(from);
  c.run(from, "start");
  await c.until(async () => (await c.ask("hello").catch(() => ({ running: {} }))).running[ran[0]]);
  return { done: false, at: "after", down: Date.now() - down };
}
async function proposed(name, to, copyData, expect) {
  const c = cell(`proposed-${name}`);
  c.run(V1, "start", A);
  c.run(V1, "start", B);
  await c.until(() => c.count("app.a"));
  await c.until(() => c.count("app.b"));
  const r = await update(c, V1, to, { copyData });
  const n = await c.until(() => c.count("app.a")), m = await c.until(() => c.count("app.b"));
  say(`proposed: ${name}`, n === 2 && m === 2 && (await c.program()) === expect, `${JSON.stringify(r)}, ${await c.program()} runs, both apps count ${n}, ${m}`);
  c.stop(V1);
}

const next = process.argv[2];
await Promise.all([
  takesOver(), brokenToday(), settingsToday(), ...(next ? [helloToday(next)] : []),
  proposed("a good update", V2, true, "v2"),
  proposed("a core that doesn't run here stops before anything else does", broken("bad-core", "cell-core"), true, "v1"),
  proposed("a workerd that starts no app: programs and data go back", (() => { const d = version("bad-workerd"); rmSync(join(d, "workerd")); writeFileSync(join(d, "workerd"), "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\nexit 1\n", { mode: 0o755 }); return d; })(), true, "v1"),
]);
rmSync(temp, { recursive: true, force: true });

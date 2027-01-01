// What happens when Cell has changed and its core still runs: the new one takes over, or nothing changes. It
// needs no screen and no webview.
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdirSync, readFileSync, realpathSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { createServer, request } from "node:http";
import { join } from "node:path";
import { alive, check, core, coreEnv, corePid, coreTree, esbuild, finish, gone, sleep, temp, workerd } from "./lib.mjs";
import { app as about, page, repos } from "./repos.mjs";

const here = realpathSync(temp);
/** A copy of Cell in a folder of its own. `n` makes its build another one. */
let made = 0;
function copy(name, tools = {}) {
  const dir = join(here, "cells", name);
  mkdirSync(dir, { recursive: true });
  rmSync(join(dir, "cell-core"), { force: true });
  copyFileSync(core, join(dir, "cell-core"));
  const at = 1_700_000_000 + ++made;
  utimesSync(join(dir, "cell-core"), at, at);
  return { dir, env: (data, more) => coreEnv(data, { CELL_WORKERD: workerd, CELL_ESBUILD: esbuild, ...tools, ...more }) };
}
const script = (name, text) => { const file = join(here, name); writeFileSync(file, `#!/bin/sh\n${text}\n`); chmodSync(file, 0o755); return file; };
const run = (cell, data, ...args) => { const r = spawnSync(join(cell.dir, "cell-core"), args, { env: cell.env(data), encoding: "utf8", timeout: 30_000 }); return { code: r.status, out: r.stdout + r.stderr }; };
const ask = (data, command, args = {}) => new Promise((done, fail) => {
  const { socket } = JSON.parse(readFileSync(join(temp, data, "core.json")));
  request({ socketPath: socket, path: `/api/${command}`, method: "POST", headers: { host: "cell" } }, (r) => { let s = ""; r.on("data", (d) => (s += d)).on("end", () => (r.statusCode === 200 ? done(JSON.parse(s)) : fail(new Error(s)))); }).on("error", fail).end(JSON.stringify(args));
});
function app(id) {
  const dir = join(here, "apps", id);
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "app.json"), JSON.stringify({ id, name: id, compatibilityDate: "2026-12-01", workers: { web: { main: "web.js", objects: { Count: {} }, bindings: { COUNT: { object: "Count" } } } } }));
  writeFileSync(join(dir, "web.js"), `import { DurableObject } from "cloudflare:workers";
export class Count extends DurableObject { async add() { const n = (await this.ctx.storage.get("n") ?? 0) + 1; await this.ctx.storage.put("n", n); return n; } }
export default { async fetch(r, env) { return new Response(String(await env.COUNT.get(env.COUNT.idFromName("a")).add())); } };`);
  return dir;
}
/** Counts one up in the app, once it runs. That shows that it has its data. */
async function count(data, id) {
  for (let i = 0; i < 200; i++, await sleep(50)) {
    try {
      const url = await ask(data, "window_url", { id, path: "/" }), first = await fetch(url, { redirect: "manual" });
      return +(await (await fetch(new URL(url).origin, { headers: { cookie: first.headers.get("set-cookie").split(";")[0] } })).text());
    } catch { /* not yet */ }
  }
  return null;
}
const state = async (data, id) => (await ask(data, "apps")).find((a) => a.id === id)?.status.state;
const pids = [];
const note = (...data) => pids.push(...data.flatMap((d) => coreTree(join(temp, d)).map((t) => t.pid)));

const one = app("app.one"), two = app("app.two"), first = copy("first");
const { env: gitEnv, repo } = repos(), from = repo("far");
from.put({ "app.json": about("app.far"), "web.js": page("far") }, "v1.0.0");
Object.assign(process.env, gitEnv);

// Built again in the same place, as after a pull in a clone.
run(first, "same", "start", one);
run(first, "same", "start", two);
await count("same", "app.one"); await count("same", "app.two");
run(first, "same", "install", from.bare, "--yes");
await ask("same", "stop", { id: "app.two" });
await ask("same", "change_settings", { place: "inside", resume: false, saveLogs: true, logMegabytes: 10 });
note("same");
const before = corePid(join(temp, "same"));
copy("first");
let r = run(first, "same", "start");
check("a new build in the same folder takes over", r.code === 0 && corePid(join(temp, "same")) !== before, r.out.split("\n")[0]);
check("the app that ran is back with its data, also when Cell doesn't start apps by itself", (await count("same", "app.one")) === 2);
const far = (await ask("same", "apps")).find((a) => a.id === "app.far");
check("so is the one from Git, which still knows where it came from", far?.at === "1.0.0" && far.git?.address === from.bare && await state("same", "app.far") !== "stopped", JSON.stringify(far));
check("the one that was stopped stays so", (await state("same", "app.two")) === "stopped");
check("the old core and its app have gone", await gone(pids));

// Another copy, with the same data.
const second = copy("second"), mine = corePid(join(temp, "same"));
r = run(second, "same", "start");
check("a copy in another folder takes nothing over", r.code === 1 && corePid(join(temp, "same")) === mine && alive(mine), r.out.trim());
check("and says how to go on", r.out.includes("cell stop") && r.out.includes("--data") && r.out.includes(first.dir));
check("it can still say what runs, and stop it", run(second, "same", "status").out.includes("app.one") && run(second, "same", "stop").code === 0);
check("then it starts", run(second, "same", "start").code === 0 && run(second, "same", "stop").code === 0);

// One that can't start here.
run(first, "kept", "start", one);
await count("kept", "app.one");
const works = corePid(join(temp, "kept"));
const no = copy("first", { CELL_WORKERD: script("no-workerd", "echo 'wrong kind of computer' >&2; exit 1") });
r = run(no, "kept", "start");
check("one whose workerd doesn't run leaves the old one alone", r.code === 1 && r.out.includes("wrong kind of computer") && corePid(join(temp, "kept")) === works, r.out.trim());
check("and its apps too", (await count("kept", "app.one")) === 2);
note("kept");
run(first, "kept", "stop");

// A core that says less about itself than this one expects, and more. Nothing has to be there but the build.
let quit = false;
mkdirSync(join(temp, "older"), { recursive: true });
const socket = join(temp, "older/old.sock"); // Node removes it at some later time, so not where the new core has its own
const old = createServer((req, res) => {
  const said = { "/api/hello": { build: "another", fromLater: {} }, "/api/apps": [{ dir: two, status: { state: "running" } }], "/api/quit": null }[req.url];
  res.setHeader("content-type", "application/json");
  res.end(JSON.stringify(said));
  if (req.url === "/api/quit") { quit = true; rmSync(join(temp, "older/core.json")); old.close(); old.closeAllConnections(); }
});
await new Promise((ready) => old.listen(socket, ready));
writeFileSync(join(temp, "older/core.json"), JSON.stringify({ socket, pid: process.pid }));
const child = await new Promise((done) => { const p = spawn(join(first.dir, "cell-core"), ["start"], { env: first.env("older") }); let out = ""; p.stdout.on("data", (d) => (out += d)); p.stderr.on("data", (d) => (out += d)); p.on("exit", (code) => done({ code, out })); });
check("a core that says little about itself gives way too", quit && child.code === 0, child.code ? child.out.trim() : "");
check("and what it ran goes on", (await count("older", "app.two")) === 1);
note("older");
run(first, "older", "stop");

check("nothing is left running", await gone(pids));
finish();

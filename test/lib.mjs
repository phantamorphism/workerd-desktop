import { execFile, execFileSync, spawn } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { get, request } from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as sleep } from "node:timers/promises";
import { isDeepStrictEqual } from "node:util";

const require = createRequire(import.meta.url);
export const workerd = require("workerd").default;
export const esbuild = join(dirname(require.resolve(`@esbuild/${process.platform}-${process.arch}/package.json`)), "bin/esbuild");
export const temp = mkdtempSync(join(tmpdir(), "wdt-"));
export { sleep };

let failed = 0, passed = 0;
export function check(name, ok, detail = "") {
  ok ? passed++ : failed++;
  console.log(`${ok ? "ok  " : "FAIL"} ${name}${detail === "" || detail === undefined ? "" : `: ${detail}`}`);
}
export function finish() {
  rmSync(temp, { recursive: true, force: true });
  console.log(failed ? `\n${failed} failed, ${passed} passed` : `\nall ${passed} passed`);
  process.exit(failed ? 1 : 0);
}

// A process that has exited but that nothing has collected yet (state Z) counts as gone.
export const alive = (pid) => {
  try { return !execFileSync("ps", ["-o", "stat=", "-p", pid]).toString().trim().startsWith("Z"); } catch { return false; }
};
export const gone = async (pids) => { for (let i = 0; i < 100 && pids.some(alive); i++) await sleep(50); return !pids.some(alive); };
export const tree = (root) => {
  const all = execFileSync("ps", ["-A", "-o", "pid=,ppid=,args="]).toString().trim().split("\n")
    .map((l) => /^\s*(\d+)\s+(\d+)\s+(.*)$/.exec(l)).map((m) => ({ pid: +m[1], parent: +m[2], args: m[3] }));
  const out = [];
  (function add(pid) { for (const p of all) if (p.parent === pid) { out.push(p); add(p.pid); } })(root);
  return out;
};

/** The core that runs with this data, if one does. It's a program of its own, so it's in nobody's tree. */
export const corePid = (data) => { try { return JSON.parse(readFileSync(join(data, "core.json"))).pid; } catch { return null; } };
/** That core and everything that it runs. */
export const coreTree = (data) => { const pid = corePid(data); return pid ? [{ pid, args: "" }, ...tree(pid)] : []; };

/** The core with no window, and what it starts with: `name` is its folder of data. */
export const core = resolve("target/debug/cell-core");
export const coreEnv = (name, more) => ({ ...process.env, CELL_WORKERD: workerd, CELL_ESBUILD: esbuild, CELL_DATA: join(temp, name), CELL_SECRETS: "file", ...more });
export const addressIn = (text) => /http:\S+/.exec(text)?.[0];
/** A core in the foreground, as in a container. */
export const serve = async (env, ...apps) => {
  const p = spawn(core, ["serve", ...apps], { env, stdio: ["ignore", "pipe", "inherit"] });
  p.code = new Promise((r) => p.on("exit", r));
  p.address = await new Promise((r) => { let s = ""; p.stdout.on("data", (d) => { s += d; if (s.includes("\n")) r(addressIn(s)); }); p.on("exit", () => r(null)); });
  return p;
};

/** What `test` gives once it gives something, or nothing after so many tries. */
export const until = async (test, tries = 150) => { for (let i = 0; i < tries; i++) { const it = await test(); if (it) return it; await sleep(100); } return null; };

/** What an app says on its first page when it runs with no Cell, or why it doesn't run. */
export async function byItself(env, dir) {
  const p = spawn(core, ["run", dir], { env, stdio: ["ignore", "ignore", "pipe"] }), over = new Promise((done) => p.on("exit", done));
  let said = "";
  p.stderr.on("data", (d) => { said += d; });
  // Its address has a name of its own, which only browsers know without asking.
  const read = (url, headers) => new Promise((done, no) => get(url, { headers, lookup: (_, o, back) => (o.all ? back(null, [{ address: "127.0.0.1", family: 4 }]) : back(null, "127.0.0.1", 4)) }, (r) => {
    let s = "";
    r.on("data", (d) => { s += d; }).on("end", () => done({ s, cookie: r.headers["set-cookie"]?.[0].split(";")[0] }));
  }).on("error", no));
  const at = await until(() => p.exitCode !== null || addressIn(said));
  if (at === true) return said;
  const it = JSON.parse((await read(new URL("/", at), { cookie: (await read(at)).cookie })).s);
  p.kill("SIGTERM");
  await over;
  return it;
}

/** A core with its own data, and what one does with it. */
export function cell(name, more) {
  const env = coreEnv(name, { CELL_NAME: name, ...more }), data = join(temp, name);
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
    cli: (...args) => new Promise((done) => execFile(core, args, { env: { ...env, ...it.says } }, (e, out, err) => done({ code: e?.code ?? 0, out, err }))),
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

/** A workerd for which the internet is this computer, so that servers here can stand in for sites. That's changed in the
 * config that workerd gets, and nowhere else. */
export function house() {
  const around = join(temp, "workerd");
  writeFileSync(around, `#!/bin/sh
for a; do
  case "$a" in */workerd.capnp) to="\${a%workerd.capnp}test.capnp"; /usr/bin/env sed 's/"internet", network = (allow = \\["public"/&, "private"/' "$a" > "$to"; a=$to;; esac
  set -- "$@" "$a"; shift
done
exec ${workerd} "$@"
`);
  chmodSync(around, 0o755);
  return around;
}

/** What test/bucket says about its buckets, and whether that's what R2 does. */
export async function buckets(origin, long = 1024) {
  const r = await fetch(`${origin}/ask?long=${long}`), said = await r.text();
  const got = r.ok ? JSON.parse(said) : { failed: said }, right = JSON.parse(readFileSync("test/bucket/expected.json"));
  return Object.keys({ ...right, ...got }).filter((k) => !isDeepStrictEqual(got[k], right[k])).map((k) => `${k} is ${JSON.stringify(got[k])}`);
}

/** What an app's queues do with messages, asked through test/queue. The same here and on Cloudflare. */
/** What test/site answers. The same everywhere, and test/site/expected.json is what `wrangler dev` said. */
export async function site(origin) {
  const all = {};
  for (const path of ["/", "/index.html", "/app.js", "/style.css", "/fonts/own.woff2", "/about", "/about.html", "/old", "/none", "/_headers", "/api/hidden.txt", "/api/page", "/api/none", "/docs/", "/docs/guide", "/docs/guide/", "/docs/none"]) {
    const r = await fetch(origin + path, { redirect: "manual" }), body = Buffer.from(await r.arrayBuffer());
    all[path] = [r.status, r.headers.get("content-type"), r.headers.get("location"), r.headers.get("x-from"), body.length, body.includes(0) ? "" : body.toString().trim().split("\n").find((l) => /title|^[^<]/.test(l)) ?? ""];
  }
  const tag = (await fetch(`${origin}/app.js`)).headers.get("etag");
  all.again = (await fetch(`${origin}/app.js`, { headers: { "if-none-match": tag } })).status;
  all.posted = (await fetch(`${origin}/app.js`, { method: "POST", body: "x" })).status;
  return all;
}

export async function queues(get) {
  const send = (what) => get("/", { method: "POST", body: JSON.stringify(what) }).then((r) => r.json()), log = () => get("/").then((r) => r.json());
  /** Sends, and waits for so many messages to have been handled, or for the time to be up. */
  const see = async (what, n, wait = 12000) => {
    await get("/clear", { method: "POST" });
    const said = await send(what);
    let all = [];
    for (const end = Date.now() + wait; Date.now() < end; await sleep(100)) { all = (await log()).filter((b) => b.queue); if (all.reduce((t, b) => t + b.messages.length, 0) >= n) break; }
    await sleep(300);
    return { said, all: (await log()).filter((b) => b.queue) };
  };
  const bodies = (all) => all.flatMap((b) => b.messages.map((m) => [b.queue, m.body, m.attempts])), got = {};
  let r = await see({ to: "MAIN", all: [{ body: { a: 1 } }, { body: "text", contentType: "text" }, { body: "bytes", contentType: "bytes" }] }, 3);
  got.formats = bodies(r.all);
  got.batches = r.all.length;
  got.metrics = r.said.metrics;
  r = await see({ to: "MAIN", body: "odd", options: { contentType: "v8" } }, 1);
  got.v8 = bodies(r.all);
  r = await see({ to: "MAIN", body: "later", options: { delaySeconds: 2 } }, 1);
  got.delay = r.all[0]?.messages[0].old >= 2000;
  r = await see({ to: "MAIN", all: [{ body: { do: "ack" } }, { body: { do: "retry", delay: 1 } }, { body: { n: 3 } }] }, 4);
  got.retry = bodies(r.all);
  got.retryDelay = r.all[1]?.at - r.all[0]?.at >= 1000;
  r = await see({ to: "MAIN", all: [{ body: { do: "throw" } }, { body: { n: 2 } }, { body: { n: 3 } }] }, 12);
  const counts = {};
  for (const [queue, body] of bodies(r.all)) counts[`${queue} ${JSON.stringify(body)}`] = (counts[`${queue} ${JSON.stringify(body)}`] ?? 0) + 1;
  got.thrown = Object.entries(counts).sort();
  got.attempts = r.all.filter((b) => b.queue === "main").map((b) => b.messages[0].attempts);
  got.tooLarge = "error" in (await send({ to: "MAIN", body: "x".repeat(130_000) }));
  got.tooMany = "error" in (await send({ to: "MAIN", all: Array.from({ length: 101 }, (_, n) => ({ body: n })) }));
  r = await see({ to: "FOUND", all: [{ body: 1 }, { body: 2 }, { body: 3 }] }, 6);
  got.topic = ["index", "notify"].map((q) => r.all.filter((b) => b.queue === q).flatMap((b) => b.messages.map((m) => m.body)).sort());
  return got;
}

/** An app whose packages name Node's modules in every way that there is, and what it answers. Gives back its folder. */
export function nodeApp(name, change = () => {}) {
  const dir = join(temp, name), put = (file, text) => { mkdirSync(dirname(join(dir, file)), { recursive: true }); writeFileSync(join(dir, file), text); };
  const json = { id: `dev.example.${name}`, name, compatibilityDate: "2026-06-01", workers: { web: { main: "web.js", compatibilityFlags: ["nodejs_compat"] } }, access: "local", windows: { main: {} } };
  put("web.js", `import { AsyncLocalStorage } from "async_hooks";\nimport { join } from "path/posix";\nimport old from "old";\nimport own from "punycode";\nimport { createRequire } from "node:module";\nconst als = new AsyncLocalStorage();\nexport default { fetch: () => als.run("kept", async () => Response.json([als.getStore(), join("a", "b"), old, own, typeof createRequire])) };\n`);
  put("node_modules/old/package.json", JSON.stringify({ name: "old", main: "index.js" }));
  put("node_modules/old/index.js", `const E = require("events"), util = require("util"), { readFile } = require("fs/promises");\nlet none; try { none = require("not-there"); } catch { none = "none"; }\nmodule.exports = [new E().listenerCount("x"), E === require("node:events"), util.inspect({ a: [1] }), typeof readFile, none];\n`);
  // Someone's own package with the name of one of Node's.
  put("node_modules/punycode/package.json", JSON.stringify({ name: "punycode", main: "index.js" }));
  put("node_modules/punycode/index.js", `module.exports = "from npm";\n`);
  change(json, put);
  put("app.json", JSON.stringify(json));
  return dir;
}
export const nodeSays = ["kept", "a/b", [0, true, "{ a: [ 1 ] }", "function", "none"], "from npm", "function"];

/** A module in WebAssembly with one function, `go`, that adds two numbers or takes one from the other. */
export const wasm = (op) => Buffer.from(`0061736d0100000001070160027f7f017f0302010007060102676f00000a09010700200020016${{ add: "a", sub: "b" }[op]}0b`, "hex");
/** An app with two workers, and a package for each that comes with a `.wasm` file of the same name. */
export const wasmApp = () => nodeApp("wasm", (a, put) => {
  const answers = (more) => `export default { async fetch(req, env) { const { exports } = new WebAssembly.Instance(it); return Response.json([exports.go(7, 2)${more}]); } };`;
  a.entry = "web";
  a.workers = { web: { main: "web.js", bindings: { MINUS: { worker: "minus" } } }, minus: { main: "minus.js" } };
  put("web.js", `import it from "plus/it.wasm";\nimport same from "plus/it.wasm?module";\n${answers(", same instanceof WebAssembly.Module, ...(await (await env.MINUS.fetch(req)).json())")}`);
  put("minus.js", `import it from "minus/it.wasm";\n${answers("")}`);
  for (const [name, op] of [["plus", "add"], ["minus", "sub"]]) { put(`node_modules/${name}/package.json`, JSON.stringify({ name })); put(`node_modules/${name}/it.wasm`, wasm(op)); }
});
export const wasmSays = [9, true, 5];

/** A host with no windows, driven over its stdin. */
export async function host(state = join(temp, "state"), env = {}) {
  const p = spawn("target/debug/examples/drive", [workerd, esbuild, state], { stdio: ["pipe", "pipe", "inherit"], env: { ...process.env, ...env } });
  const lines = createInterface({ input: p.stdout })[Symbol.asyncIterator]();
  const next = async () => JSON.parse((await lines.next()).value ?? "null");
  const exited = new Promise((r) => p.on("exit", r));
  const first = await next();
  const ask = async (command) => { p.stdin.write(command + "\n"); return next(); };
  return {
    p, first, exited, ask,
    start: (dir) => ask(`start ${dir}`),
    stop: (id) => ask(`stop ${id}`),
    quit: () => { p.stdin.end(); return exited; },
    /** What a window does: open the address, keep the cookie. */
    async window(id, path = "/") {
      const { url, error } = await ask(`url ${id} ${path}`);
      if (error) throw new Error(error);
      const r = await fetch(url, { redirect: "manual" });
      const cookie = (r.headers.get("set-cookie") ?? "").split(";")[0], origin = new URL(url).origin;
      const get = (path, opts = {}) => fetch(origin + path, { redirect: "manual", ...opts, headers: { cookie, ...opts.headers } });
      return {
        url, origin, cookie, status: r.status, location: r.headers.get("location"), get,
        json: (path, body) => get(path, body === undefined ? {} : { method: "POST", body: JSON.stringify(body) }).then((r) => r.json()),
      };
    },
  };
}

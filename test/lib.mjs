import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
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

/** What test/bucket says about its buckets, and whether that's what R2 does. */
export async function buckets(origin) {
  const r = await fetch(`${origin}/ask`), said = await r.text();
  const got = r.ok ? JSON.parse(said) : { failed: said }, right = JSON.parse(readFileSync("test/bucket/expected.json"));
  return Object.keys({ ...right, ...got }).filter((k) => !isDeepStrictEqual(got[k], right[k])).map((k) => `${k} is ${JSON.stringify(got[k])}`);
}

/** A host with no windows, driven over its stdin. */
export async function host(state = join(temp, "state")) {
  const p = spawn("target/debug/examples/drive", [workerd, esbuild, state], { stdio: ["pipe", "pipe", "inherit"] });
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

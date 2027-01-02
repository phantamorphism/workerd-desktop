// A small repo of Cell, with programs that are built already, and a clone of it that Cell runs from.
import { spawnSync } from "node:child_process";
import { appendFileSync, cpSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { join, resolve } from "node:path";
import { core, esbuild, sleep, temp, workerd } from "./lib.mjs";

const here = realpathSync(temp), origin = join(here, "origin"), work = join(here, "work");
export const clone = join(here, "clone"), home = join(here, "home"), data = join(home, "cell");
/** Made once the version that starts nothing has written over what apps had stored. */
export const ruined = join(here, "ruined");
/** A build waits for as long as this is there. */
export const hold = join(here, "hold");
const { CELL_DATA: _, ...rest } = process.env;
export const env = { ...rest, HOME: here, XDG_DATA_HOME: home, CELL_WORKERD: workerd, CELL_ESBUILD: esbuild, CELL_SECRETS: "file", GIT_CONFIG_GLOBAL: join(here, "gitconfig") };
writeFileSync(env.GIT_CONFIG_GLOBAL, "[user]\n\tname = a\n\temail = a@example.com\n[init]\n\tdefaultBranch = main\n");
export const git = (dir, ...args) => { const r = spawnSync("git", ["-C", dir, ...args], { env, encoding: "utf8" }); if (r.status) throw new Error(`git ${args.join(" ")}: ${r.stderr}`); return r.stdout.trim(); };
export const ask = (command, args = {}) => new Promise((done, fail) => {
  const { socket } = JSON.parse(readFileSync(join(data, "core.json")));
  request({ socketPath: socket, path: `/api/${command}`, method: "POST", headers: { host: "cell" } }, (r) => { let s = ""; r.on("data", (d) => (s += d)).on("end", () => (r.statusCode === 200 ? done(JSON.parse(s)) : fail(new Error(JSON.parse(s))))); }).on("error", fail).end(JSON.stringify(args));
});
export const until = async (f, ms = 30_000) => { for (const end = Date.now() + ms; Date.now() < end; await sleep(50)) { const r = await f(); if (r) return r; } return null; };
/** Counts one up in the app, once it runs. That shows that it has its data. */
export const count = () => until(async () => {
  try {
    const url = await ask("window_url", { id: "a.count", path: "/" }), first = await fetch(url, { redirect: "manual" });
    return +(await (await fetch(new URL(url).origin, { headers: { cookie: first.headers.get("set-cookie").split(";")[0] } })).text());
  } catch { return null; }
});
// The repo. What its programs do wrong is in a file, since a real one would be wrong in its code.
spawnSync("git", ["init", "-q", "--bare", "-b", "main", origin], { env });
spawnSync("git", ["clone", "-q", origin, work], { env });
mkdirSync(join(work, "crates/core"), { recursive: true });
mkdirSync(join(work, "crates/manager"), { recursive: true });
mkdirSync(join(work, "scripts"));
writeFileSync(join(work, "crates/core/here"), "");
writeFileSync(join(work, "crates/manager/Cargo.toml"), "");
writeFileSync(join(work, ".gitignore"), "target\n");
cpSync("packages/sdk", join(work, "packages/sdk"), { recursive: true });
writeFileSync(join(work, "scripts/programs.mjs"), `import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
while (existsSync(${JSON.stringify(hold)})) await new Promise((r) => setTimeout(r, 20));
const to = process.argv[2], wrong = readFileSync("wrong", "utf8").trim(), script = (name, text) => writeFileSync(to + "/" + name, "#!/bin/sh\\n" + text, { mode: 0o755 });
if (wrong === "build") { console.error("it can't be built"); process.exit(1); }
if (wrong === "slow") { (await import("node:child_process")).spawnSync("sleep", ["61"]); }
mkdirSync(to, { recursive: true });
copyFileSync(${JSON.stringify(core)}, to + "/cell-core");
copyFileSync(${JSON.stringify(workerd)}, to + "/workerd");
copyFileSync(${JSON.stringify(esbuild)}, to + "/esbuild");
if (!process.argv.includes("--no-window")) copyFileSync(${JSON.stringify(resolve("target/debug/Cell"))}, to + "/Cell");
if (wrong === "check") script("workerd", "echo 'not for this computer' >&2; exit 1\\n");
// It runs, writes over what an app has stored, and then starts nothing.
if (wrong === "start") script("workerd", '[ "$1" = --version ] && { echo workerd later; exit 0; }\\necho > ${ruined}\\nfor a in "$@"; do case "$a" in objects=*) find "\${a#objects=}" -name "*.sqlite" -exec sh -c \\'echo ruined > "$1"\\' sh {} \\\\; ;; esac; done\\nexit 1\\n');
`);
/** What these programs say they are, and then the last version that `push` made. */
let last = JSON.parse(readFileSync("package.json", "utf8")).version;
const commit = (what) => { appendFileSync(join(work, "log"), "x\n"); git(work, "add", "-A"); git(work, "commit", "-qm", what); return git(work, "rev-parse", "HEAD"); };
/** Merges something, by what is wrong with it, and makes the next version of it as .github/actions/versions does, or the
 *  one named. Without a name for it, there's none. `aside` is for when somebody merged meanwhile: then the commit with the
 *  number is on no branch. Gives back what the version is, where its tag is, and where it is on main. */
export const push = (wrong, { version = last.replace(/\d+$/, (n) => +n + 1), aside } = {}) => {
  writeFileSync(join(work, "wrong"), `${wrong}\n`);
  const main = commit(`wrong: ${wrong}`);
  if (aside) commit(version);
  const tagged = git(work, "rev-parse", "HEAD");
  if (version) { git(work, "tag", `v${version}`); if (!/-/.test(version)) last = version; }
  git(work, "push", "-q", "origin", `${main}:refs/heads/main`, "--tags");
  git(work, "reset", "-q", "--hard", main);
  return { version, tagged, main };
};
push("nothing", { version: last });
spawnSync("git", ["clone", "-q", origin, clone], { env });
mkdirSync(join(clone, "target/debug"), { recursive: true });
cpSync(core, join(clone, "target/debug/cell-core"));
/** Gives the clone a window too. Without one, it builds versions without. */
export const withWindow = () => cpSync("target/debug/Cell", join(clone, "target/debug/Cell"));
export const app = join(here, "app");
mkdirSync(app);
writeFileSync(join(app, "app.json"), JSON.stringify({ id: "a.count", name: "Count", compatibilityDate: "2026-12-01", workers: { web: { main: "web.js", objects: { Count: {} }, bindings: { COUNT: { object: "Count" } } } } }));
writeFileSync(join(app, "web.js"), `import { DurableObject } from "cloudflare:workers";
export class Count extends DurableObject { async add() { const n = (await this.ctx.storage.get("n") ?? 0) + 1; await this.ctx.storage.put("n", n); return n; } }
export default { async fetch(r, env) { return new Response(String(await env.COUNT.get(env.COUNT.idFromName("a")).add())); } };`);

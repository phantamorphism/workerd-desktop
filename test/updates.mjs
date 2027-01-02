// An app whose folder is a clone that someone brings up to date: a `git pull`, then `npm ci`, then a build, with pauses
// between them. That's one restart, once all of it is there. Nothing else that changes in the folder is one, and an app
// that writes into its own folder doesn't start itself again and again.
import { execFile } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { cell, check, esbuild, finish, sleep, temp, until } from "./lib.mjs";
import { put, registry } from "./registry.mjs";
import { repos } from "./repos.mjs";

const npm = await registry(), { env: gitEnv, git, repo } = repos(), c = cell("main", { ...npm.env, ...gitEnv, CELL_ESBUILD: join(temp, "esbuild.sh") });
const greet = (v) => npm.publish("greet", v, { "index.js": `export const greet = "greet ${v}";` });
greet("1.0.0"); greet("2.0.0");
npm.publish("other", "1.0.0", { "index.js": `export const other = "other";` });
// As tools do: the old output goes first, and the new one takes a while.
const build = (says) => `import { mkdirSync, rmSync, writeFileSync } from "node:fs";\nrmSync("dist", { recursive: true, force: true });\nawait new Promise((r) => setTimeout(r, 1500));\nmkdirSync("dist");\nwriteFileSync("dist/page.html", "${says}");\nwriteFileSync("dist/more.js", "// more");\n`;
const web = (n) => `import { greet } from "greet"; import page from "../dist/page.html"; export default { fetch: () => Response.json({ n: ${n}, greet, page }) };`;
const wants = (v) => ({ private: true, type: "module", scripts: { build: "node build.mjs" }, dependencies: { greet: v } });
const id = "dev.test.clone", app = (more) => ({ id, name: "Clone", compatibilityDate: "2026-12-01", build: ["npm ci", "npm run build"], workers: { web: { main: "src/web.js" } }, windows: { main: {} }, ...more });
/** esbuild, which fails once after as many calls as `later` says. */
const later = join(temp, "later"), flaky = join(temp, "esbuild.sh");
writeFileSync(flaky, `#!/bin/sh\nif [ -f '${later}' ]; then n=$(cat '${later}'); if [ "$n" = 1 ]; then rm '${later}'; echo "the file is being written" >&2; exit 1; fi; echo $((n - 1)) > '${later}'; fi\nexec '${esbuild}' "$@"\n`, { mode: 0o755 });
const run = (dir, program, ...args) => new Promise((done, no) => execFile(program, args, { cwd: dir, env: { ...process.env, ...npm.env, ...gitEnv } }, (e, out, err) => (e ? no(new Error(`${program} ${args.join(" ")}: ${out}${err}`)) : done(out))));
const ci = (dir) => run(dir, "npm", "ci", "--no-audit", "--no-fund"), lock = (dir) => run(dir, "npm", "install", "--package-lock-only", "--no-audit", "--no-fund");

const from = repo("clone"), dir = join(temp, "apps/clone");
/** A new version, as its author pushes it. */
const push = async (files, v) => { put(from.work, files); if (v) { put(from.work, { "package.json": wants(v) }); await lock(from.work); } from.put({}); };
const listed = async (of = id) => (await c.ask("apps")).find((a) => a.id === of), get = async (of = id) => (await c.app(of))("/");
/** Each process that an app had while something went on, and a while after. */
async function during(what, of = id, rest = 7500) {
  const pids = [], states = new Set(), whys = new Set();
  let on = true;
  const looks = (async () => { while (on) { const a = await listed(of); states.add(a.status.state); if (a.stays) whys.add(a.stays.why); if (a.status.pid && pids.at(-1) !== a.status.pid) pids.push(a.status.pid); await sleep(60); } })();
  await what(); await sleep(rest); on = false; await looks;
  return { starts: pids.length - 1, whys: [...whys].join(), failed: states.has("failed") };
}
const once = (r, starts = 1) => r.starts === starts && !r.failed;

try {
  await push({ "app.json": app(), "src/web.js": web(1), "build.mjs": build("page 1"), ".gitignore": "node_modules\ndist\n*.log\n" }, "1.0.0");
  mkdirSync(join(temp, "apps"));
  git(temp, "clone", "-q", from.bare, dir);
  await ci(dir); await run(dir, "npm", "run", "build");
  await c.start(dir);
  let said = await until(async () => (await listed())?.status.state === "running" && get());
  check("a clone runs", said?.n === 1 && said.greet === "greet 1.0.0" && said.page === "page 1", JSON.stringify(said));

  console.log("# One update, one restart");
  await push({ "src/web.js": web(2), "build.mjs": build("page 2") }, "2.0.0");
  let r = await during(async () => { git(dir, "pull", "-q"); await sleep(7000); await ci(dir); await sleep(7000); await run(dir, "npm", "run", "build"); });
  said = await get();
  check("a pull, npm ci and a build with pauses are one", once(r) && said.n === 2 && said.greet === "greet 2.0.0" && said.page === "page 2", JSON.stringify({ ...r, said }));
  check("meanwhile it says what it waits for, and not that something is wrong", r.whys === "update", r.whys);
  check("after that it's done", !(await listed()).stays);
  await push({ "src/web.js": web(3), "build.mjs": build("page 3") }, "1.0.0");
  r = await during(async () => { git(dir, "pull", "-q"); await ci(dir); await run(dir, "npm", "run", "build"); });
  said = await get();
  check("so are they without pauses", once(r) && said.n === 3 && said.greet === "greet 1.0.0" && said.page === "page 3", JSON.stringify({ ...r, said }));
  await push({ "build.mjs": build("page 4") });
  r = await during(async () => { git(dir, "pull", "-q"); await sleep(1000); await ci(dir); await sleep(2500); await run(dir, "npm", "run", "build"); });
  said = await get();
  check("one that changes only what's built is one too", once(r) && said.page === "page 4", JSON.stringify({ ...r, said }));
  await push({ "README.md": "Words" });
  r = await during(async () => { git(dir, "pull", "-q"); await sleep(1000); await ci(dir); await run(dir, "npm", "run", "build"); });
  check("one that changes nothing in the app is none", once(r, 0), JSON.stringify(r));

  // Without a build of its own, Cell can get its packages itself.
  await push({ "app.json": app({ build: undefined }), "src/web.js": web(4) }, "2.0.0");
  r = await during(async () => { git(dir, "pull", "-q"); await until(async () => (await listed()).stays?.why === "packages", 200); await ci(dir); await sleep(7000); await run(dir, "npm", "run", "build"); });
  said = await get();
  check("where Cell could get the packages it offers that, and it's still one", once(r) && r.whys.startsWith("packages") && said.n === 4 && said.greet === "greet 2.0.0", JSON.stringify({ ...r, said }));

  console.log("# What isn't a save");
  r = await during(async () => {
    put(dir, { "node_modules/greet/README.md": "x", "node_modules/new/index.js": "x", "app.log": "one line\n", "dist/more.js": "// other", "notes.txt": "x" });
    git(dir, "fetch", "-q"); git(dir, "add", "notes.txt"); git(dir, "commit", "-qm", "x"); git(dir, "gc", "-q");
    for (let i = 0; i < 10; i++) { writeFileSync(join(dir, "app.log"), `${i}\n`, { flag: "a" }); await sleep(200); }
  }, id, 3000);
  check("packages' own files, Git's, logs and other output", once(r, 0) && r.whys === "", JSON.stringify(r));
  r = await during(() => ci(dir), id, 3000);
  check("npm ci alone, with the same versions", once(r, 0) && r.whys === "", JSON.stringify(r));
  r = await during(() => run(dir, "npm", "run", "build"), id, 3000);
  check("a build alone that makes the same", once(r, 0) && r.whys === "", JSON.stringify(r));
  r = await during(() => put(dir, { "src/web.js": web(5) }), id, 2500);
  check("a file that someone saves still counts at once", once(r) && (await get()).n === 5, JSON.stringify(r));

  console.log("# An app that writes into its own folder");
  const own = join(temp, "apps/own"), oid = "dev.test.own";
  put(own, { "app.json": { id: oid, name: "Own", compatibilityDate: "2026-12-01", workers: { web: { main: "web.js" } }, services: { log: { command: ["./log.sh"] } }, windows: { main: {} } },
    "web.js": `import { at } from "./made.js"; export default { fetch: () => Response.json({ n: 1, at }) };`, "made.js": "export const at = 0;", "log.sh": `#!/bin/sh\necho ready\n( sleep 1; echo "export const at = $$;" > made.js; while sleep 0.2; do date >> own.log; done ) &\nread pid; cat\nkill $!\n` });
  chmodSync(join(own, "log.sh"), 0o755);
  check("it's added", (await c.ask("add", { dir: own })) === oid);
  r = await during(async () => { const e = await c.ask("start", { id: oid }); if (e) throw new Error(e.error); await until(async () => (await listed(oid)).stays?.why === "own", 300); }, oid, 6000);
  const s = (await listed(oid)).stays;
  check("it stops starting again after a few times, and says why", s?.why === "own" && /^Own changes made\.js itself after each start/.test(s.text) && r.starts === 3, JSON.stringify({ ...r, s }));
  r = await during(async () => { put(own, { "web.js": `import { at } from "./made.js"; export default { fetch: () => Response.json({ n: 2, at }) };` }); }, oid, 9000);
  check("what someone saves still counts, once", once(r) && (await get(oid)).n === 2 && (await listed(oid)).stays?.why === "own", JSON.stringify(r));
  await c.ask("stop", { id: oid });

  console.log("# When it goes wrong in the middle");
  rmSync(join(dir, "node_modules"), { recursive: true });
  r = await during(() => sleep(1), id, 3000);
  check("packages that are gone don't stop it", once(r, 0) && !existsSync(join(dir, "node_modules")) && (await get()).n === 5, JSON.stringify(r));
  await ci(dir); await sleep(3000);
  writeFileSync(later, "3");
  r = await during(async () => { put(dir, { "src/web.js": web(6) }); await until(async () => !existsSync(later)); await until(async () => (await listed()).status.state === "running", 200); }, id, 3000);
  check("one that can't start as its files are being written does so a moment later", r.failed && (await get()).n === 6, JSON.stringify(r));
} catch (e) {
  check("the test ran to its end", false, e.stack);
} finally {
  await c.stop();
  npm.close();
}
finish();

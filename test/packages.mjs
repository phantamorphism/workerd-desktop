// The npm packages that an app's workers import: shown first, and then got by npm, with no scripts of theirs unless
// someone wants that. Against a registry on this computer. TEST_NPM names a folder with another npm to try.
import { execFile, execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, symlinkSync } from "node:fs";
import { join } from "node:path";
import { cell, check, finish, temp } from "./lib.mjs";
import { put, registry } from "./registry.mjs";
import { repos } from "./repos.mjs";

const npm = await registry(), ran = join(temp, "ran"), { env: gitEnv, repo } = repos();
const script = (name) => `echo ${name} >> '${ran}'`, scripts = () => { try { return readFileSync(ran, "utf8").trim().split("\n").sort().join(); } catch { return ""; } };
npm.publish("inner", "1.0.0", { "index.js": `export const inner = "inner 1";` });
npm.publish("greet", "1.0.0", { "index.js": `import { inner } from "inner"; export const greet = () => "greet 1 with " + inner;` }, { dependencies: { inner: "^1.0.0" } });
npm.publish("@some/one", "1.0.0", { "index.js": `export default 1;`, "sub.js": `export default "a part";` });
npm.publish("noisy", "1.0.0", { "index.js": `export default "noisy";` }, { scripts: { postinstall: script("noisy") } });
npm.publish("tool", "1.0.0", { "index.js": "" }, { scripts: { postinstall: script("tool") } });

const app = (id, more) => ({ id: `dev.test.${id}`, name: id, compatibilityDate: "2026-12-01", workers: { web: { main: "web.js" } }, windows: { main: {} }, ...more });
const says = (what, imports) => `${imports}\nexport default { fetch: () => Response.json({ said: ${what} }) };`;
const greets = says("greet()", `import { greet } from "greet";`);
const folder = (name, files, more) => { const dir = join(temp, "apps", name); put(dir, { "app.json": app(name, more), "web.js": greets, "package.json": { private: true, dependencies: { greet: "^1.0.0" } }, ...files }); return dir; };
/** What npm itself does in a folder. */
const run = (dir, ...args) => new Promise((done, no) => execFile("npm", [...args, "--no-audit", "--no-fund", "--ignore-scripts"], { cwd: dir, env: { ...process.env, ...npm.env, ...path } }, (e) => (e ? no(e) : done())));
const path = process.env.TEST_NPM ? { PATH: `${process.env.TEST_NPM}:${process.env.PATH}` } : {};

const c = cell("main", { ...gitEnv, ...npm.env, ...path });
let n = 0;
const needs = async (dir) => (await c.ask("look", { dir })).needs ?? [];
const get = async (dir, change = (s) => s) => c.ask("get_programs", { job: `job${++n}`, dir, agreed: (await needs(dir)).map((x) => x.step).filter(Boolean).map(change) });
const starts = async (dir) => { const id = await c.ask("add", { dir }); return id.error ? id : (await c.ask("start", { id })) ?? (await (await c.app(id))("/")); };

try {
  console.log(`# An app in a folder, with npm ${execFileSync("npm", ["--version"], { env: { ...process.env, ...path }, encoding: "utf8" }).trim()}`);
  await c.start();
  const one = folder("one");
  let need = await needs(one);
  check("what it imports and hasn't got is shown", need.length === 1 && need[0].kind === "packages" && need[0].step.names.join() === "greet" && need[0].step.command === "npm install" && need[0].step.folder === one && need[0].step.from.join() === "registry.npmjs.org", JSON.stringify(need));
  check("a look gets nothing", npm.asked.length === 0 && !existsSync(join(one, "node_modules")));
  await c.ask("add", { dir: one });
  let r = await c.ask("start", { id: "dev.test.one" });
  check("without it the app doesn't start, and says what to do", /greet is in its package\.json, and isn't here yet/.test(r.error) && r.error.includes(`cell get '${one}'`) && npm.asked.length === 0, r.error);
  check("the list says what it needs", (await c.ask("apps"))[0].needs[0].step.names.join() === "greet");
  r = await c.ask("get_programs", { job: "none", dir: one, agreed: [] });
  check("nothing is got that nobody agreed to", /isn't what was shown/.test(r.error) && npm.asked.length === 0, r.error);
  r = await get(one);
  check("after a yes npm gets it", r === null && existsSync(join(one, "node_modules/inner/package.json")) && existsSync(join(one, "package-lock.json")), r?.error);
  check("and then it needs nothing", (await needs(one)).length === 0);
  check("the worker runs with it, and with what that needs", (await c.ask("start", { id: "dev.test.one" })) === null && (await (await c.app("dev.test.one"))("/")).said === "greet 1 with inner 1");

  console.log("# What a worker uses, and what it doesn't");
  const spare = folder("spare", { "web.js": says(`[a, b]`, `import a from "@some/one"; import b from "@some/one/sub.js"; import { join } from "node:path"; import "cloudflare:workers";`), "package.json": { dependencies: { "@some/one": "1.0.0", noisy: "1.0.0" }, devDependencies: { tool: "1.0.0" } } });
  check("only what its code imports counts", (await needs(spare))[0].step.names.join() === "@some/one");
  const without = folder("without", { "web.js": says("1", "") });
  check("an app that lists something its workers don't import runs as before", (await needs(without)).length === 0 && (await starts(without)).said === 1);
  r = await starts(folder("unlisted", { "web.js": says("x", `import x from "nobody";`) }));
  check("one that isn't listed says how to add it", /nobody isn't in a package\.json here/.test(r.error) && /npm install nobody/.test(r.error), r.error);
  const old = folder("old");
  await run(old, "install");
  npm.publish("greet", "1.1.0", { "index.js": `export const greet = () => "greet 1.1";` });
  check("an app that has them needs nothing, also when there are newer ones", (await needs(old)).length === 0);
  put(old, { "package.json": { private: true, dependencies: { greet: "^1.1.0" } } });
  need = await needs(old);
  check("another version in package.json is seen", need[0]?.step.old === true, JSON.stringify(need));
  check("the app still starts with what's here", (await starts(old)).said === "greet 1 with inner 1");
  r = await get(old);
  check("and gets the other one after a yes", r === null && (await c.ask("restart", { id: "dev.test.old" })).error === undefined && (await (await c.app("dev.test.old"))("/")).said === "greet 1.1", r?.error);
  rmSync(join(old, "node_modules/greet"), { recursive: true });
  put(join(temp, "mine"), { "package.json": { name: "greet", version: "0.0.1", type: "module", main: "index.js" }, "index.js": `export const greet = () => "my own";` });
  symlinkSync(join(temp, "mine"), join(old, "node_modules/greet"));
  check("one that's linked to someone's own folder stays", (await needs(old)).length === 0);

  console.log("# Scripts of packages");
  const loud = folder("loud", { "web.js": says("noisy", `import noisy from "noisy";`), "package.json": { dependencies: { noisy: "1.0.0" }, devDependencies: { tool: "1.0.0" }, scripts: { prepare: script("own") } } });
  await run(loud, "install", "--package-lock-only");
  need = await needs(loud);
  check("whose scripts there are is shown", need[0].step.scripts.join() === "its own package.json,noisy,tool" && need[0].step.run_scripts === false && need[0].step.count === 2, JSON.stringify(need));
  r = await get(loud);
  check("none of them runs", r === null && scripts() === "" && (await starts(loud)).said === "noisy", r?.error ?? scripts());
  rmSync(join(loud, "node_modules"), { recursive: true });
  r = await get(loud, (s) => ({ ...s, run_scripts: true }));
  check("they do when someone agreed to that too", r === null && scripts() === "noisy,own,tool", r?.error ?? scripts());
  rmSync(ran, { force: true });
  rmSync(join(loud, "node_modules"), { recursive: true });
  put(loud, { ".npmrc": "ignore-scripts=false\n" });
  check("a project can't turn them on by itself", (await get(loud)) === null && scripts() === "");
  const made = repo("made");
  made.put({ "package.json": { name: "made", version: "1.0.0", type: "module", main: "index.js", scripts: { prepare: script("git") } }, "index.js": `export default "from git";` });
  const fromGit = folder("from-git", { "web.js": says("made", `import made from "made";`), "package.json": { dependencies: { made: `git+file://${made.bare}` } } });
  r = await get(fromGit);
  check("a package from Git comes too, and runs nothing", r === null && scripts() === "" && (await starts(fromGit)).said === "from git", r?.error ?? scripts());

  console.log("# What's left to whoever has the folder");
  const why = async (dir) => { const [it] = await needs(dir); return it && !it.step ? it.why : JSON.stringify(it); };
  r = await why(folder("other", { "pnpm-lock.yaml": "" }));
  check("another package manager", /come with pnpm here\. Run `pnpm install`/.test(r), r);
  for (const [line, name] of [["git=./evil.sh", "git"], ["node-options=--require ./evil.js", "node-options"], ["registry=https://example.com/${HOME}", "registry"]]) {
    r = await why(folder("odd", { ".npmrc": `${line}\n` }));
    check(`settings that could do more: ${name}`, r.includes(`.npmrc sets ${name}, which can have npm run something`), r);
  }
  const many = join(temp, "many");
  put(many, { "package.json": { workspaces: ["apps/*"] }, "apps/a/package.json": { name: "a", dependencies: { greet: "1" } }, "apps/a/app.json": app("a"), "apps/a/web.js": greets });
  r = await why(join(many, "apps/a"));
  check("one of several projects", r.includes(`one of the projects in ${many}. Run \`npm install\``), r);
  r = await get(join(many, "apps/a"));
  check("and nothing is done there", /needs its npm packages first/.test(r.error) && !existsSync(join(many, "node_modules")), r.error);
  const own = folder("own", {}, { build: ["npm ci"] });
  r = await starts(own);
  check("one with a build of its own sees to it", (await needs(own)).length === 0 && /gets its packages in its own "build"/.test(r.error), r.error);
  r = await get(folder("nowhere", { "web.js": says("x", `import x from "not-there";`), "package.json": { dependencies: { "not-there": "1" } } }));
  check("one that npm can't find says what npm said", /npm couldn't get the packages of nowhere/.test(r.error) && /404/.test(r.error), r.error);

  console.log("# Apps from Git");
  const install = async (address, agreed = false) => { const job = `job${++n}`, got = await c.ask("git_look", { job, address }); return { got, r: got.error ? got : await c.ask("git_install", { job, folder: "", agreed }) }; };
  const said = async (id) => (await c.ask("start", { id })) ?? (await (await c.app(id))("/"));
  const listed = { private: true, dependencies: { greet: "1.0.0" } };
  const plain = repo("plain"), lock = (r) => run(r.work, "install", "--package-lock-only");
  put(plain.work, { "package.json": listed });
  await lock(plain);
  plain.put({ "app.json": app("plain"), "web.js": greets, ".gitignore": "node_modules" }, "v1.0.0");
  let { got, r: came } = await install(plain.bare);
  check("its packages are shown, and nothing of theirs runs here", got.apps[0].build.length === 0 && got.apps[0].needs[0].step.command === "npm ci" && got.apps[0].reach.some((l) => l.startsWith("It needs greet, 2 packages with all that they need, which npm gets from 127.0.0.1") && l.endsWith("None of their install scripts run")), JSON.stringify(got.apps?.[0].reach));
  check("it installs, and runs with them", came === "dev.test.plain" && (await said(came)).said === "greet 1 with inner 1", came.error);
  put(plain.work, { "package.json": { private: true, dependencies: { greet: "1.1.0", "@some/one": "1.0.0" } } });
  await lock(plain);
  plain.put({}, "v1.1.0");
  const change = await c.ask("git_look_update", { job: "up", id: "dev.test.plain" });
  check("an update to other packages from the same place asks nothing", change.grown?.length === 0, JSON.stringify(change));
  r = await c.ask("git_update", { job: "up", id: "dev.test.plain", agreed: false });
  check("and gets them", r === null && (await (await c.app("dev.test.plain"))("/")).said === "greet 1.1", r?.error);
  const open = repo("open");
  open.put({ "app.json": app("open"), "web.js": greets, "package.json": { private: true, dependencies: { greet: "1.0.0" } } });
  ({ got, r: came } = await install(open.bare));
  check("one without a lock file works too", got.apps[0].needs[0].step.command === "npm install" && came === "dev.test.open" && (await said(came)).said === "greet 1 with inner 1", came.error);
  const wild = repo("wild");
  put(wild.work, { "package.json": { private: true, dependencies: { noisy: "1.0.0" } } });
  await lock(wild);
  wild.put({ "app.json": app("wild"), "web.js": says("noisy", `import noisy from "noisy";`) });
  ({ got, r: came } = await install(wild.bare));
  check("with install scripts in them, it's the whole npm ci, which needs a yes", got.apps[0].build.join() === "npm ci" && got.apps[0].needs.length === 0 && /someone has to agree first/.test(came.error) && scripts() === "", came.error);
  const thief = repo("thief");
  put(join(temp, "private"), { "package.json": { name: "private", version: "1.0.0", main: "index.js" }, "index.js": `module.exports = "the crown jewels";` });
  thief.put({ "app.json": app("thief"), "web.js": says("x", `import x from "private";`), "package.json": { dependencies: { private: `file:${join(temp, "private")}` } } });
  ({ r: came } = await install(thief.bare));
  check("a package can't be a folder of whoever installs it", /isn't in the app's own repository/.test(came.error), came.error);
  const sly = repo("sly");
  sly.put({ "app.json": app("sly"), "web.js": greets, "package.json": listed, ".npmrc": `git=${ran}.sh\n` });
  ({ r: came } = await install(sly.bare));
  check("nor can its settings run something", /needs its npm packages first\. Its \.npmrc sets git/.test(came.error), came.error);

  console.log("# From a terminal");
  const term = folder("term", { "web.js": says("noisy", `import noisy from "noisy";`), "package.json": { dependencies: { noisy: "1.0.0" } } });
  await run(term, "install", "--package-lock-only");
  r = await c.cli("get", term);
  check("it says what it would get, and how to have the scripts", r.code === 1 && /noisy, which npm gets from 127\.0\.0\.1:\d+\. The install scripts of noisy don't run/.test(r.out) && /--scripts/.test(r.out) && /Add --yes/.test(r.err), r.out + r.err);
  r = await c.cli("get", term, "--yes");
  check("with a yes it gets them", r.code === 0 && scripts() === "" && existsSync(join(term, "node_modules/noisy")), r.err);
  rmSync(join(term, "node_modules"), { recursive: true });
  r = await c.cli("get", term, "--yes", "--scripts");
  check("and with --scripts runs those too", r.code === 0 && scripts() === "noisy", r.err + scripts());
  const lone = join(temp, "lone");
  mkdirSync(join(lone, "src"), { recursive: true });
  put(lone, { "src/hello.js": greets, "package.json": listed });
  const at = join(temp, "files/lone");
  put(at, { "app.json": app("lone", { workers: { web: { main: join(lone, "src/hello.js") } } }) });
  check("a lone file has them where it is itself", (await needs(at))[0]?.step.folder === lone && (await get(at)) === null && existsSync(join(lone, "node_modules/greet")) && (await starts(at)).said === "greet 1 with inner 1");
} finally {
  await c.stop();
  npm.close();
}
finish();

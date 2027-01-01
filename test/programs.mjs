// The programs that an app needs: shown first, and then fetched or installed by Cell. Without a window, against a
// server on this computer, and nothing is installed outside the folder of this test.
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join, resolve } from "node:path";
import { cell, check, esbuild, finish, temp, tree, until } from "./lib.mjs";
import { repos } from "./repos.mjs";

// --- What there is to get ---

/** A server that says which one it is. It comes with the version in it, as a real one does. */
const program = (version) => `#!/usr/bin/env node
require("http").createServer((q, r) => r.end(JSON.stringify({ version: "${version}", file: __filename }))).listen(process.argv[2]);
`;
const stuff = join(temp, "stuff"), tools = join(temp, "tools"), asked = [];
mkdirSync(tools, { recursive: true });
/** An archive of a version, as its makers give it out, and its checksum. */
function archive(version) {
  const top = `tool-${version}`, dir = join(stuff, top), file = join(stuff, `${top}.tar.gz`);
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "tool"), program(version));
  writeFileSync(join(dir, "LICENSE"), "Do as you like.");
  execFileSync("tar", ["-czf", file, "-C", stuff, top]);
  return { download: `${origin}/${top}.tar.gz`, sha256: createHash("sha256").update(readFileSync(file)).digest("hex"), file: `${top}/tool` };
}
const files = createServer((req, res) => {
  asked.push(req.url);
  if (req.url === "/slow") { res.writeHead(200, { "content-length": 1e9 }); return void res.write("x".repeat(1000)); }
  const file = join(stuff, req.url);
  if (!existsSync(file)) return void res.writeHead(404).end();
  res.end(readFileSync(file));
});
await new Promise((r) => files.listen(0, "127.0.0.1", r));
const origin = `http://127.0.0.1:${files.address().port}`;

const app = (id, programs, more) => ({
  id, name: id.split(".").at(-1), compatibilityDate: "2026-12-01", workers: { web: { main: "web.js", bindings: { TOOL: { service: "it" } } } },
  services: { it: { command: ["cell-test-tool", "{socket}"] } }, programs: { "cell-test-tool": programs }, windows: { main: {} }, ...more,
});
const web = "export default { fetch: (req, env) => env.TOOL.fetch(req) };";
/** An app in a folder of its own. */
function folder(name, programs, more = {}) {
  const dir = join(temp, "apps", name);
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "app.json"), JSON.stringify(app(`dev.test.${name}`, programs, more)));
  writeFileSync(join(dir, "web.js"), web);
  return dir;
}

const { env: gitEnv, repo } = repos();
const c = cell("main", { ...gitEnv, PATH: `${process.env.PATH}:${tools}`, TOOLS: tools });
const kept = (at = c) => { try { return readdirSync(join(at.data, "programs")).filter((f) => f !== "commands.json"); } catch { return []; } };
let n = 0;
const needs = async (dir) => (await c.ask("look", { dir })).needs;
const get = async (dir, agreed, job = `job${++n}`) => c.ask("get_programs", { job, dir, agreed: agreed ?? (await needs(dir)).map((x) => x.step).filter(Boolean) });
const listed = async (id) => (await c.ask("apps")).find((a) => a.id === id);
const says = async (id) => (await c.app(id))("/");

try {
  await c.start();
  console.log("# A download");
  const one = archive("1.0"), two = archive("2.0");
  const dir = folder("one", [{ on: "windows", run: "winget install tool" }, { on: ["mac", "linux"], ...one }]);
  let need = await needs(dir);
  check("what it needs is shown before anything happens", need.length === 1 && need[0].step.how === "download" && need[0].step.url === one.download && need[0].step.sha256 === one.sha256 && need[0].sure, JSON.stringify(need));
  check("looking fetches nothing", asked.length === 0 && kept().length === 0);
  await c.ask("add", { dir });
  let r = await c.ask("start", { id: "dev.test.one" });
  check("without it the app doesn't start, and says what it needs", /needs cell-test-tool, which isn't on this computer yet/.test(r.error) && asked.length === 0, r.error);
  check("the list says so too", (await listed("dev.test.one")).needs[0].step.url === one.download);
  r = await get(dir, []);
  check("nothing is fetched that nobody agreed to", /isn't what was shown/.test(r.error) && asked.length === 0, r.error);
  r = await get(dir, [{ ...need[0].step, sha256: two.sha256 }]);
  check("nor something else than what was shown", /isn't what was shown/.test(r.error) && asked.length === 0, r.error);
  r = await get(dir);
  check("after a yes it's fetched", r === null && asked.join() === "/tool-1.0.tar.gz" && kept().join() === one.sha256, r?.error);
  check("with its license", readFileSync(join(c.data, "programs", one.sha256, "tool-1.0/LICENSE"), "utf8") === "Do as you like.");
  check("the app starts with it", (await c.ask("start", { id: "dev.test.one" })) === null && (await says("dev.test.one")).version === "1.0" && (await listed("dev.test.one")).needs.length === 0);
  const again = folder("again", [one]);
  check("another app that names the same one has it already", (await needs(again)).length === 0 && (await c.ask("add", { dir: again })) === "dev.test.again" && (await c.ask("start", { id: "dev.test.again" })) === null && asked.length === 1);
  await c.ask("forget", { id: "dev.test.one" });
  check("it stays as long as one of them is here", kept().join() === one.sha256 && (await says("dev.test.again")).version === "1.0");
  await c.ask("forget", { id: "dev.test.again" });
  check("and goes with the last", kept().length === 0, kept().join());

  console.log("# When a download isn't right");
  r = await get(folder("wrong", [{ ...one, sha256: two.sha256 }]));
  check("another checksum: it's thrown away", /isn't what the app expects/.test(r.error) && kept().length === 0, r.error);
  r = await get(folder("gone", [{ ...one, download: `${origin}/gone.tar.gz` }]));
  check("an address with nothing there", /404/.test(r.error) && kept().length === 0, r.error);
  r = await get(folder("empty", [{ ...one, file: "tool-1.0/other" }]));
  check("an archive without the program", /There's no tool-1.0\/other in/.test(r.error) && kept().length === 0, r.error);
  writeFileSync(join(stuff, "plain"), program("plain"));
  const plain = folder("plain", [{ download: `${origin}/plain`, sha256: createHash("sha256").update(program("plain")).digest("hex") }]);
  r = await get(plain);
  await c.ask("add", { dir: plain });
  check("a download can be the program itself", r === null && (await c.ask("start", { id: "dev.test.plain" })) === null && (await says("dev.test.plain")).version === "plain", r?.error);
  await c.ask("forget", { id: "dev.test.plain" });
  const slow = get(folder("slow", [{ ...one, download: `${origin}/slow` }]), undefined, "slow");
  await until(() => asked.includes("/slow"));
  await c.ask("git_drop", { job: "slow" });
  check("one that's cancelled leaves nothing", /cancelled/.test((await slow).error) && kept().length === 0, (await slow).error);

  console.log("# From the app's own folder");
  const own = folder("own", [{ on: "linux", file: "bin/linux" }, { on: "mac", file: "bin/mac" }]);
  check("one that isn't there is missed", /should be in the app's folder as bin\//.test((await needs(own))[0].why), (await needs(own))[0].why);
  check("and it can't be got", /can't run here/.test((await get(own)).error));
  mkdirSync(join(own, "bin"));
  for (const f of ["linux", "mac"]) { writeFileSync(join(own, "bin", f), program(f)); chmodSync(join(own, "bin", f), 0o755); }
  await c.ask("add", { dir: own });
  check("one that is needs nothing", (await needs(own)).length === 0 && (await c.ask("start", { id: "dev.test.own" })) === null && (await says("dev.test.own")).version === (process.platform === "darwin" ? "mac" : "linux"));
  const none = folder("none", [{ on: "windows", file: "bin/windows.exe" }]);
  check("none for this system", /has no cell-test-tool for this system/.test((await needs(none))[0].why), (await needs(none))[0].why);

  console.log("# A command");
  const script = (version, more = "") => `echo ran >> "$TOOLS/ran"\n${more}\ncp "${version}" "$TOOLS/cell-test-tool" && chmod +x "$TOOLS/cell-test-tool" && echo installed`;
  const ran = () => { try { return readFileSync(join(tools, "ran"), "utf8").trim().split("\n").length; } catch { return 0; } };
  const com = folder("com", [{ run: "sh get.sh" }]);
  writeFileSync(join(com, "get.sh"), script("com-1"));
  writeFileSync(join(com, "com-1"), program("com-1"));
  need = await needs(com);
  check("the exact command is shown", need[0].step.how === "run" && need[0].step.command === "sh get.sh" && ran() === 0, JSON.stringify(need));
  check("another one isn't a yes to it", /isn't what was shown/.test((await get(com, [{ ...need[0].step, command: "sh other.sh" }])).error) && ran() === 0);
  check("after a yes it runs", (await get(com)) === null && ran() === 1);
  await c.ask("add", { dir: com });
  check("the app starts with what it installed", (await c.ask("start", { id: "dev.test.com" })) === null && (await says("dev.test.com")).version === "com-1");
  const has = folder("has", [{ run: "sh get.sh" }]);
  check("another app that needs the program finds it there, and runs nothing", (await needs(has)).length === 0 && (await get(has)) === null && ran() === 1);
  folder("com", [{ run: "sh get.sh --new" }]);
  await c.ask("stop", { id: "dev.test.com" });
  check("a command that changed asks again", (await listed("dev.test.com")).needs[0]?.step.command === "sh get.sh --new" && /isn't on this computer yet/.test((await c.ask("start", { id: "dev.test.com" })).error) && ran() === 1);
  check("and counts once it ran", (await get(com)) === null && ran() === 2 && (await listed("dev.test.com")).needs.length === 0);
  check("the list knows what it installed", (await listed("dev.test.com")).installed["cell-test-tool"] === "sh get.sh --new");
  await c.ask("forget", { id: "dev.test.com" });
  check("that stays when the app goes", existsSync(join(tools, "cell-test-tool")) && !readFileSync(join(c.data, "programs/commands.json"), "utf8").includes("dev.test.com"));
  rmSync(join(tools, "cell-test-tool"));

  r = await get(folder("fails", [{ run: "echo no luck; exit 3" }]));
  check("one that fails says what it printed", /`echo no luck; exit 3` didn't work[^]*no luck/.test(r.error), r.error);
  r = await get(folder("asks", [{ run: "read word < /dev/tty || read word || echo 'a password is required'; test -n \"$word\"" }]));
  check("one that asks for a password gets none, and the message says what to do", /administrator's password/.test(r.error), r.error);
  r = await get(folder("brewed", [{ run: "brew install cell-test-tool" }]));
  check("one for Homebrew, where that isn't", ["/opt/homebrew/bin/brew", "/usr/local/bin/brew", "/home/linuxbrew/.linuxbrew/bin/brew"].some((f) => existsSync(f)) || /needs Homebrew, which isn't on this computer/.test(r.error), r.error);
  r = await get(folder("idle", [{ run: "true" }]));
  check("one that installs nothing", /still no cell-test-tool/.test(r.error), r.error);
  const brew = folder("brew", [{ run: "no-such-installer install it" }, { on: "windows", ...one }]);
  check("one whose own program isn't there", /needs no-such-installer, a program that isn't on this computer/.test((await needs(brew))[0].why), (await needs(brew))[0].why);
  const second = folder("second", [{ run: "no-such-installer install it" }, one]);
  check("gives way to the next way there is", (await needs(second))[0].step.how === "download");
  for (const [run, why] of [["sudo brew install x", /administrator/], ["sh -c 'true;sudo x'", /administrator/], ["echo \u202e", /plain characters/]]) {
    check(`this isn't taken: ${JSON.stringify(run)}`, why.test((await c.ask("look", { dir: folder("bad", [{ run }]) })).error));
  }
  const long = get(folder("long", [{ run: "sleep 1000" }]), undefined, "long");
  await until(() => tree(c.p.pid).some((p) => p.args === "sleep 1000"));
  await c.ask("git_drop", { job: "long" });
  check("one that's cancelled ends, with all that it started", /cancelled/.test((await long).error) && !tree(c.p.pid).some((p) => p.args === "sleep 1000"));

  console.log("# From Git");
  asked.length = 0;
  const g = repo("g");
  g.put({ "app.json": app("dev.test.g", [one]), "web.js": web }, "v1.0.0");
  const look = async (job) => c.ask("git_look", { job, address: g.bare });
  let got = await look("g1");
  check("the dialog has what to read", got.apps[0].needs[0].step.url === one.download && got.apps[0].reach.some((l) => l.includes(one.download)) && asked.length === 0, got.error ?? got.apps[0].reach.join("\n"));
  check("without a yes nothing is fetched", /someone has to agree/.test((await c.ask("git_install", { job: "g1", folder: "", agreed: false })).error) && asked.length === 0);
  await look("g1");
  r = await c.ask("git_install", { job: "g1", folder: "", agreed: true });
  check("with one it's here at once", r === "dev.test.g" && kept().join() === one.sha256 && (await c.ask("start", { id: r })) === null && (await says(r)).version === "1.0", r.error);
  g.put({ "app.json": app("dev.test.g", [two]) }, "v1.1.0");
  let change = await c.ask("git_look_update", { job: "g2", id: "dev.test.g" });
  check("an update with another version of it says so", change.grown.length === 1 && change.grown[0].includes(two.download) && !asked.includes("/tool-2.0.tar.gz"), change.grown?.join("\n"));
  r = await c.ask("git_update", { job: "g2", id: "dev.test.g", agreed: true });
  check("and brings that one, and the old one goes", r === null && (await says("dev.test.g")).version === "2.0" && kept().join() === two.sha256, r?.error ?? kept().join());
  g.put({ "app.json": app("dev.test.g", [{ ...one, sha256: "0".repeat(64) }]) }, "v1.2.0");
  await c.ask("git_look_update", { job: "g3", id: "dev.test.g" });
  r = await c.ask("git_update", { job: "g3", id: "dev.test.g", agreed: true });
  check("one that can't be had leaves the app as it was", /isn't what the app expects/.test(r.error) && (await says("dev.test.g")).version === "2.0" && kept().join() === two.sha256, r?.error);
  g.put({ "app.json": app("dev.test.g", [{ run: "sh get.sh" }]), "get.sh": script("prog"), prog: program("com-2") }, "v1.3.0");
  change = await c.ask("git_look_update", { job: "g4", id: "dev.test.g" });
  check("one with a command shows the command", change.grown.some((l) => l.endsWith(": sh get.sh")) && ran() === 2, change.grown?.join("\n"));
  r = await c.ask("git_update", { job: "g4", id: "dev.test.g", agreed: true });
  check("and runs it after a yes", r === null && ran() === 3 && (await says("dev.test.g")).version === "com-2", r?.error);
  g.put({ "app.json": app("dev.test.g", [{ run: "sh get.sh again" }]) }, "v1.4.0");
  change = await c.ask("git_look_update", { job: "g5", id: "dev.test.g" });
  check("another command asks again, though the program is there", change.grown.some((l) => l.endsWith(": sh get.sh again")), change.grown?.join("\n"));
  await c.ask("git_drop", { job: "g5" });
  await c.ask("forget", { id: "dev.test.g" });
  rmSync(join(tools, "cell-test-tool"));
  const bad = repo("bad");
  bad.put({ "app.json": app("dev.test.bad", [{ run: "exit 1" }]), "web.js": web });
  await c.ask("git_look", { job: "b", address: bad.bare });
  r = await c.ask("git_install", { job: "b", folder: "", agreed: true });
  check("an install whose command fails leaves no app", /didn't work/.test(r.error) && !(await listed("dev.test.bad")) && !existsSync(join(c.data, "git/dev.test.bad")), r.error);

  console.log("# In a terminal");
  asked.length = 0;
  const term = folder("term", [one]);
  r = await c.cli("get", term);
  check("where nobody can answer, it takes a flag", r.code === 1 && r.out.includes(one.download) && /--yes/.test(r.err) && asked.length === 0, r.err);
  r = await c.cli("get", term, "--yes");
  check("with it the program comes", r.code === 0 && kept().join() === one.sha256 && /has all that it needs now/.test(r.out), r.err);
  await c.ask("add", { dir: term });
  check("an app in the list goes by its name", /has all that it needs here/.test((await c.cli("get", "term")).out));
  await c.ask("forget", { id: "dev.test.term" });
  r = await c.cli("open", folder("opened", [two]), "--yes");
  check("so does one that's opened with the flag", r.code === 0 && (await says("dev.test.opened")).version === "2.0", r.err);
  await c.ask("forget", { id: "dev.test.opened" });
  const fresh = repo("fresh");
  fresh.put({ "app.json": app("dev.test.fresh", [one]), "web.js": web });
  r = await c.cli("install", fresh.bare, "--yes");
  check("an install from Git shows it and brings it", r.code === 0 && r.out.includes(`Cell downloads from ${one.download}`) && (await says("dev.test.fresh")).version === "1.0", r.err);
  await c.stop();

  console.log("# With no core, and published");
  const d = cell("image", { PATH: process.env.PATH });
  r = await d.cli("get", term, "--yes");
  check("it comes without a core, as in the making of an image", r.code === 0 && kept(d).join() === one.sha256, r.err);
  const pack = (from) => { const out = join(temp, "out"); rmSync(out, { recursive: true, force: true }); return { out, ...spawnSync("target/debug/app-tool", ["package", from, out, resolve(esbuild)], { env: { ...process.env, CELL_DATA: d.data }, encoding: "utf8" }) }; };
  let made = pack(term);
  const ships = made.status === 0 && JSON.parse(made.stdout).programs;
  check("a published app takes the program along", ships && ships["service-it"] === join(d.data, "programs", one.sha256, one.file), made.stderr);
  check("with its license, and asks for nothing", ships && readFileSync(join(made.out, "licenses/cell-test-tool/LICENSE"), "utf8") === "Do as you like." && !JSON.parse(readFileSync(join(made.out, "app.json"))).programs);
  made = pack(folder("unfetched", [two]));
  check("one that isn't here yet is named", made.status === 1 && /cell get/.test(made.stderr), made.stderr);
  made = pack(com);
  check("and one that a command installs can't go along", made.status === 1 && /with a command, which a published app can't do yet/.test(made.stderr), made.stderr);
} finally {
  files.closeAllConnections();
  if (c.p && c.p.exitCode === null) await c.stop();
  files.close();
}
finish();

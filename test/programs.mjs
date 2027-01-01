// The programs that an app needs: shown first, and then fetched or installed by Cell. Without a window, against a
// server on this computer, and nothing is installed outside the folder of this test.
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createServer, request } from "node:http";
import { join, resolve } from "node:path";
import { cell, check, esbuild, finish, sleep, temp, tree, until } from "./lib.mjs";
import { repos } from "./repos.mjs";

// --- What there is to get ---

/** A server that says which one it is. It comes with the version in it, as a real one does. */
const program = (version) => `#!/usr/bin/env node
require("http").createServer((q, r) => r.end(JSON.stringify({ version: "${version}", file: __filename }))).listen(process.argv[2]);
`;
const stuff = join(temp, "stuff"), tools = join(temp, "tools"), asked = [], offers = new Map();
mkdirSync(tools, { recursive: true });
/** What app.json says of a download. Without a file in it, it's the thing itself. */
function offer(name, what, file, unpacked) {
  offers.set(`/${name}`, what);
  return { download: `${origin}/${name}`, sha256: createHash("sha256").update(what).digest("hex"), bytes: what.length, ...(file && { unpacked, file }) };
}
/** An archive of a version, as its makers give it out, and its checksum. */
function archive(version) {
  const top = `tool-${version}`, dir = join(stuff, top), file = join(stuff, `${top}.tar.gz`);
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "tool"), program(version));
  writeFileSync(join(dir, "LICENSE"), "Do as you like.");
  execFileSync("tar", ["-czf", file, "-C", stuff, top]);
  return offer(`${top}.tar.gz`, readFileSync(file), `${top}/tool`, 2000);
}
/** How the server gives out a large file: what it does on each request, and after that it gives all that's asked. */
let plan = [];
const files = createServer((req, res) => {
  asked.push(req.url);
  const what = offers.get(req.url);
  if (!what) return void res.writeHead(404).end();
  const way = plan.shift(), from = way === "whole" ? 0 : Number(/^bytes=(\d+)-$/.exec(req.headers.range ?? "")?.[1] ?? 0);
  if (way === "busy") return void res.writeHead(503).end();
  if (from > what.length) return void res.writeHead(416).end();
  if (from) ranges.push(from);
  res.writeHead(from ? 206 : 200, { "content-length": what.length - from, ...(from && { "content-range": `bytes ${from}-${what.length - 1}/${what.length}` }) });
  if (way === "stall") return void res.write(what.subarray(from, from + 300_000));
  if (way === "break") return void res.write(what.subarray(from, from + 300_000), () => setTimeout(() => res.destroy(), 100));
  res.end(what.subarray(from));
});
const ranges = [];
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
/** What's there of downloads, also of those that aren't whole. A lock says nothing. */
const kept = (at = c) => { try { return readdirSync(join(at.data, "programs")).filter((f) => f !== "commands.json" && !f.startsWith(".lock-")); } catch { return []; } };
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
  check("what it needs is shown before anything happens", need.length === 1 && need[0].step.how === "download" && need[0].step.url === one.download && need[0].step.sha256 === one.sha256 && need[0].step.bytes === one.bytes && need[0].step.unpacked === 2000 && need[0].sure, JSON.stringify(need));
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
  const plain = folder("plain", [offer("plain", Buffer.from(program("plain")))]);
  r = await get(plain);
  await c.ask("add", { dir: plain });
  check("a download can be the program itself", r === null && (await c.ask("start", { id: "dev.test.plain" })) === null && (await says("dev.test.plain")).version === "plain", r?.error);
  await c.ask("forget", { id: "dev.test.plain" });

  console.log("# Data for a program, and large downloads");
  // The program is told where its data is, and says what it finds there.
  const model = Buffer.alloc(3_000_000, "a small model. "), listener = `#!/usr/bin/env node
const [at, ...files] = process.argv.slice(2), fs = require("fs"), crypto = require("crypto");
require("http").createServer((q, r) => r.end(JSON.stringify({ files: files.map((f) => (fs.statSync(f).isDirectory() ? fs.readdirSync(f) : crypto.createHash("sha256").update(fs.readFileSync(f)).digest("hex"))), tool: process.env.OTHER }))).listen(at);
`;
  const voice = { model: [offer("model.bin", model)], "detector.onnx": [offer("detector", Buffer.from("finds a voice"))], words: [{ ...one, file: "tool-1.0" }] };
  /** An app whose own script gets data, and a program that it isn't started with. */
  const hears = (name, files = voice, more = {}) => {
    const dir = folder(name, [one], { files, services: { it: { command: ["./hear.js", "{socket}", ...Object.keys(files).map((f) => `{file:${f}}`)], env: { OTHER: "{program:cell-test-tool}" } } }, ...more });
    writeFileSync(join(dir, "hear.js"), listener);
    chmodSync(join(dir, "hear.js"), 0o755);
    return dir;
  };
  asked.length = 0;
  const hear = hears("hear");
  need = await needs(hear);
  check("data is shown as a program is, with its size", need.map((n) => `${n.kind} ${n.name} ${n.step.bytes}`).join() === `program cell-test-tool ${one.bytes},file detector.onnx 13,file model ${model.length},file words ${one.bytes}` && asked.length === 0, JSON.stringify(need));
  const parts = [], events = JSON.parse(readFileSync(join(c.data, "core.json"))).socket, watch = request({ socketPath: events, path: "/api/events" }, (a) => { let s = ""; a.on("data", (d) => { s += d; const all = s.split("\n"); s = all.pop(); parts.push(...all.filter(Boolean).map((l) => JSON.parse(l))); }).on("error", () => {}); });
  watch.on("error", () => {}).end();
  await until(() => watch.res);
  r = await get(hear);
  check("and is got with it, an archive only once", r === null && asked.filter((a) => a.includes("tool-1.0")).length === 1 && kept().length === 3, r?.error ?? kept().join());
  await until(() => JSON.stringify(parts).includes(`"done":${model.length}`));
  check("how far it is can be followed", JSON.stringify(parts).includes(`"total":${model.length}`));
  watch.destroy();
  await c.ask("add", { dir: hear });
  r = (await c.ask("start", { id: "dev.test.hear" })) ?? (await says("dev.test.hear"));
  check("its programs are told where each thing is", r.files?.join("|") === [voice.model[0].sha256, voice["detector.onnx"][0].sha256, "LICENSE,tool"].join("|") && r.tool === join(c.data, "programs", one.sha256, one.file), JSON.stringify(r));
  const other = folder("other", [{ on: "windows", file: "x" }], { services: {}, programs: {}, workers: { web: { main: "web.js" } }, files: { "another name": voice.model }, jobs: { it: { command: ["./x", "{file:another name}"] } } });
  check("a name has to be one for a file", /use letters, digits/.test((await c.ask("look", { dir: other })).error));
  const jobs = folder("job", [], { services: {}, programs: {}, workers: { web: { main: "web.js", bindings: { J: { job: "it" } } } }, files: { same: voice.model }, jobs: { it: { command: ["./cat.sh", "{file:same}"] } } });
  writeFileSync(join(jobs, "cat.sh"), "#!/bin/sh\nhead -c 14 \"$1\"\n");
  chmodSync(join(jobs, "cat.sh"), 0o755);
  writeFileSync(join(jobs, "web.js"), "export default { async fetch(req, env) { const run = await env.J.create(); await run.start?.(); return Response.json(await run.wait()); } };");
  asked.length = 0;
  r = await get(jobs);
  check("another app has the same file by its own name, and fetches nothing", r === null && asked.length === 0, r?.error);
  await c.ask("add", { dir: jobs });
  r = (await c.ask("start", { id: "dev.test.job" })) ?? (await says("dev.test.job"));
  check("a job is told too", r.output === "a small model.", JSON.stringify(r));
  await c.ask("forget", { id: "dev.test.hear" });
  check("it stays for the other app, and the rest goes", kept().join() === `${voice.model[0].sha256}-whole`, kept().join());
  await c.ask("forget", { id: "dev.test.job" });
  check("and goes with that one", kept().length === 0, kept().join());

  const big = (name, more) => folder(name, [], { programs: {}, files: { it: [{ ...voice.model[0], ...more }] }, services: { it: { command: ["node", "{file:it}", "{socket}"] } } });
  [plan, ranges.length] = [["break", "busy", "break"], 0];
  r = await get(big("breaks"));
  check("one that breaks off goes on from where it was", r === null && ranges.length === 2 && ranges[1] > ranges[0] && ranges[0] > 0, r?.error ?? ranges.join());
  const forgets = async () => { for (const f of kept()) rmSync(join(c.data, "programs", f), { recursive: true }); };
  await forgets();
  plan = ["break", "whole"];
  r = await get(big("whole"));
  check("a server that can't go on halfway starts it over", r === null && kept().length === 1, r?.error);
  await forgets();
  plan = ["break", "busy", "busy", "busy", "busy"];
  r = await get(big("down"));
  check("when it doesn't come back, it says how much is here", /KB of 3 MB are here, and trying again within a day goes on from there/.test(r.error) && kept().join().startsWith(".part-"), r.error);
  check("half of it is never used", (await needs(big("down"))).length === 1);
  ranges.length = 0;
  await c.stop();
  await c.start();
  r = await get(big("down"));
  check("and the next time it goes on, after a restart too", r === null && ranges.length === 1 && kept().join() === `${voice.model[0].sha256}-whole`, r?.error);
  await forgets();
  [plan, asked.length] = [["stall"], 0];
  const slow = get(big("slow"), undefined, "slow");
  await until(() => asked.length && kept().length);
  await sleep(300);
  await c.ask("git_drop", { job: "slow" });
  check("one that's cancelled halfway leaves nothing", /cancelled/.test((await slow).error) && kept().length === 0, (await slow).error);
  r = await get(big("short", { bytes: 2_000_000 }));
  check("more than it should be is thrown away", /More comes than the 2000000 bytes/.test(r.error) && kept().length === 0, r.error);
  r = await get(big("long", { bytes: 4_000_000 }));
  check("less than it should be is never taken", /can't be fetched/.test(r.error), r.error);
  await forgets();
  asked.length = 0;
  r = await get(big("huge", { bytes: 4e15 }));
  check("what doesn't fit on the disk isn't begun", /doesn't fit. It takes [\d.]+ GB on the way, and the disk has .* left/.test(r.error) && asked.length === 0 && kept().length === 0, r.error);
  const [first, second_] = await Promise.all([get(big("two-a")), get(big("two-b"))]);
  check("two at once fetch it once", first === null && second_ === null && asked.length === 1, asked.join());
  await forgets();
  for (const [ways, why] of [[{ it: [{ ...voice.model[0], bytes: undefined }] }, /say how many bytes the download has/], [{ it: [{ ...one, unpacked: undefined }] }, /once it's unpacked/], [{ it: [{ run: "get it" }] }, /a command installs a program/], [{ it: voice.model, unused: voice.model }, /no service or job has {file:unused}/]]) {
    check(`this is refused: ${why.source}`, why.test((await c.ask("look", { dir: folder("bad", [], { programs: {}, files: ways, services: { it: { command: ["node", "{file:it}", "{socket}"] } } }) })).error));
  }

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
  const com = folder("cmd", [{ run: "sh get.sh" }]);
  writeFileSync(join(com, "get.sh"), script("com-1"));
  writeFileSync(join(com, "com-1"), program("com-1"));
  need = await needs(com);
  check("the exact command is shown", need[0].step.how === "run" && need[0].step.command === "sh get.sh" && ran() === 0, JSON.stringify(need));
  check("another one isn't a yes to it", /isn't what was shown/.test((await get(com, [{ ...need[0].step, command: "sh other.sh" }])).error) && ran() === 0);
  check("after a yes it runs", (await get(com)) === null && ran() === 1);
  await c.ask("add", { dir: com });
  check("the app starts with what it installed", (await c.ask("start", { id: "dev.test.cmd" })) === null && (await says("dev.test.cmd")).version === "com-1");
  const has = folder("has", [{ run: "sh get.sh" }]);
  check("another app that needs the program finds it there, and runs nothing", (await needs(has)).length === 0 && (await get(has)) === null && ran() === 1);
  folder("cmd", [{ run: "sh get.sh --new" }]);
  await c.ask("stop", { id: "dev.test.cmd" });
  check("a command that changed asks again", (await listed("dev.test.cmd")).needs[0]?.step.command === "sh get.sh --new" && /isn't on this computer yet/.test((await c.ask("start", { id: "dev.test.cmd" })).error) && ran() === 1);
  check("and counts once it ran", (await get(com)) === null && ran() === 2 && (await listed("dev.test.cmd")).needs.length === 0);
  check("the list knows what it installed", (await listed("dev.test.cmd")).installed["cell-test-tool"] === "sh get.sh --new");
  await c.ask("forget", { id: "dev.test.cmd" });
  check("that stays when the app goes", existsSync(join(tools, "cell-test-tool")) && !readFileSync(join(c.data, "programs/commands.json"), "utf8").includes("dev.test.cmd"));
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
  check("an install from Git shows it and brings it", r.code === 0 && r.out.includes(`Cell downloads from ${one.download} and checks. That's`) && (await says("dev.test.fresh")).version === "1.0", r.err);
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
  await d.cli("get", hear, "--yes");
  made = pack(hear);
  check("data goes along in the app, and another program beside it", made.status === 0 && readFileSync(join(made.out, "files/model")).equals(model) && existsSync(join(made.out, "files/words/tool")) && JSON.parse(made.stdout).programs["program-cell-test-tool"] && JSON.parse(readFileSync(join(made.out, "app.json"))).files.model[0].file === "files/model", made.stderr);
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

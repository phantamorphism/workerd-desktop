import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync, existsSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import { request } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";
const require = createRequire(import.meta.url), workerd = require("workerd").default, esbuild = resolve(`node_modules/@esbuild/darwin-arm64/bin/esbuild`);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms)), temp = mkdtempSync("/tmp/mic-"), out = resolve("shots"); mkdirSync(out, { recursive: true });
const MOCK = process.env.REAL ? {} : { CELL_MOCK_MICROPHONE: "1" };
const log = (...a) => console.log(...a);
const shot = () => {}; const unused = (n) => { try { execFileSync("screencapture", ["-x", `${out}/${n}.png`]); } catch (e) { log("no picture", e.message); } };
const osa = (s) => { try { return execFileSync("osascript", ["-e", s], { timeout: 20000, stdio: ["ignore", "pipe", "pipe"] }).toString().trim(); } catch (e) { return `ERR ${String(e.stderr ?? e.message).trim().slice(0, 300)}`; } };
const ASKS = `<script>onmessage = (e) => navigator.mediaDevices.getUserMedia(e.data).then(() => parent.postMessage("audio", "*"), (e) => parent.postMessage(e.name, "*"))</script>`;
const site = createServer((_, r) => r.writeHead(200, { "content-type": "text/html" }).end(ASKS)); await new Promise((d) => site.listen(9777, "127.0.0.1", d));
const PAGE = (name) => `<!doctype html><title>x</title><h1>${name}</h1><script>
  const born = Math.random(), frames = {}, tracks = [];
  const listen = (want) => navigator.mediaDevices.getUserMedia(want).then((s) => { tracks.push(...s.getTracks()); return s.getTracks().map((t) => t.kind).join(); }, (e) => e.name + ": " + e.message);
  const speak = () => new Promise((done) => { const S = window.SpeechRecognition ?? window.webkitSpeechRecognition; if (!S) return done("none"); const r = new S(), all = []; for (const e of ["start", "audiostart", "end", "error"]) r["on" + e] = (x) => { all.push(e + (x.error ? "=" + x.error + " " + x.message : "")); if (e !== "start") { done(all.join()); } }; r.start(); setTimeout(() => done("late " + all.join()), 60000); });
  const frame = (name, set) => { const f = document.createElement("iframe"); f.allow = "microphone; camera"; f.height = 20; set(f); document.body.append(f); frames[name] = f; };
  const A = ${JSON.stringify(ASKS).replaceAll("</", "<\\/")};
  frame("srcdoc", (f) => { f.srcdoc = A; }); frame("sandboxed", (f) => { f.sandbox = "allow-scripts"; f.srcdoc = A; }); frame("site", (f) => { f.src = "http://127.0.0.1:9777/"; }); frame("localhost", (f) => { f.src = "http://localhost:9777/"; });
  setInterval(async () => {
    const live = tracks.filter((t) => t.readyState === "live").length;
    const todo = await (await fetch("/state", { method: "POST", body: JSON.stringify({ born, live, hidden: document.hidden }) })).json();
    for (const { n, who, want } of todo) {
      const said = who === "page" ? listen(want) : who === "speech" ? speak() : new Promise((done) => { addEventListener("message", (e) => done(e.data), { once: true }); frames[who].contentWindow.postMessage(want, "*"); });
      said.then((came) => fetch("/came", { method: "POST", body: JSON.stringify({ n, came }) }));
    }
  }, 50);
</script>`;
const app = (name, port) => {
  const dir = join(temp, name), at = `http://127.0.0.1:${port}`; mkdirSync(dir);
  writeFileSync(join(dir, "app.json"), JSON.stringify({ id: `dev.example.${name.toLowerCase()}`, name, compatibilityDate: "2026-12-01", access: "local", port, frames: ["http://127.0.0.1:9777", "http://localhost:9777"], workers: { web: { main: "web.js" } }, windows: { main: { width: 700, height: 400 } } }));
  writeFileSync(join(dir, "web.js"), `let state = {}, todo = [], came = {}, n = 0;
    export default { async fetch(req) {
      const { pathname } = new URL(req.url), body = req.method === "POST" && await req.json();
      if (pathname === "/state") { if (!body) return Response.json({ ...state, came }); state = body; const now = todo; todo = []; return Response.json(now); }
      if (pathname === "/came") { came[body.n] = body.came; return new Response(); }
      if (pathname === "/ask") { todo.push({ n: ++n, ...body }); return Response.json(n); }
      return new Response(${JSON.stringify(PAGE(name))}, { headers: { "content-type": "text/html" } });
    } };`);
  const state = async () => { try { return await (await fetch(`${at}/state`)).json(); } catch { return { came: {} }; } };
  const ask = async (want = { audio: true }, who = "page") => {
    const n = await (await fetch(`${at}/ask`, { method: "POST", body: JSON.stringify({ who, want }) })).json();
    return async (ms = 5000) => { for (const end = Date.now() + ms; ;) { const c = (await state()).came[n]; if (c !== undefined) return c; if (Date.now() > end) return null; await sleep(100); } };
  };
  return { dir, id: `dev.example.${name.toLowerCase()}`, state, ask, up: async () => { for (let i = 0; i < 300 && !(await state()).born; i++) await sleep(100); return (await state()).born; } };
};
const voice = app("Voice", 9601), other = app("Other", 9602);
const env = { ...process.env, ...MOCK, CELL_WORKERD: workerd, CELL_ESBUILD: esbuild, CELL_SECRETS: "file" };
const buttons = (proc) => osa(`tell application "System Events" to tell process "${proc}" to get {name of windows, name of buttons of sheets of windows, name of static texts of sheets of windows}`);
const press = (proc, b) => osa(`tell application "System Events" to tell process "${proc}" to click button "${b}" of sheet 1 of window 1`);

log("=== by itself");
{
  const a = spawn("target/debug/shell", [voice.dir], { env: { ...env, CELL_DATA: join(temp, "alone") }, stdio: ["ignore", "inherit", "inherit"] });
  a.on("exit", (c, s) => log("shell ended", c, s));
  log("up", await voice.up()); await sleep(1500);
  for (const who of ["site", "localhost", "sandboxed"]) log("frame", who, await (await voice.ask({ audio: true }, who))());
  log("camera", await (await voice.ask({ video: true }))(), "| both", await (await voice.ask({ audio: true, video: true }))());
  log("no question so far:", buttons("shell"));
  let came = await voice.ask(); await sleep(1500);
  log("asked, before an answer:", await came(200), "|", buttons("shell")); shot("alone-question");
  log("press", press("shell", "Allow"));
  log("after Allow:", await came(8000)); 
  log("again:", await (await voice.ask())(), "| own frame:", await (await voice.ask({ audio: true }, "srcdoc"))(), "| site:", await (await voice.ask({ audio: true }, "site"))());
  log("speech after a yes:", await (await voice.ask(null, "speech"))(20000), "| questions", buttons("shell")); shot("alone-speech");
  log("state", JSON.stringify(await voice.state()));
  a.kill(); await sleep(1500);
}
log("=== speech first");
{
  const a = spawn("target/debug/shell", [voice.dir], { env: { ...env, CELL_DATA: join(temp, "alone") }, stdio: ["ignore", "inherit", "inherit"] });
  await sleep(1000); await voice.up(); await sleep(2500);
  const came = await voice.ask(null, "speech"); await sleep(2500);
  log("asked:", await came(200), "|", buttons("shell")); shot("speech-question");
  log("press", press("shell", "Don't allow")); log("after a no:", await came(8000));
  a.kill(); await sleep(1500);
}
log("=== in Cell");
{
  const data = join(temp, "data");
  const a = spawn("target/debug/Cell", [voice.dir], { env: { ...env, CELL_DATA: data }, stdio: ["ignore", "inherit", "inherit"] });
  a.on("exit", (c, s) => log("Cell ended", c, s));
  const say = (command, args = {}) => new Promise((done, no) => { const r = request({ socketPath: JSON.parse(readFileSync(join(data, "core.json"))).socket, method: "POST", path: `/api/${command}` }, (x) => { let s = ""; x.on("data", (d) => { s += d; }).on("end", () => done(s)); }); r.on("error", no).end(JSON.stringify(args)); });
  log("up", await voice.up()); await sleep(2500);
  const key = (k) => osa(`tell application "System Events" to ${k}`);
  /** The one that has the keyboard is no, and the next one is yes. A Mac goes past buttons unless Option is held. */
  const yes = async () => {
    key('set frontmost of process "Cell" to true'); await sleep(500);
    const [x, y, w, h] = osa(`tell application "System Events" to tell process "Cell" to get {position of window 1, size of window 1}`).split(",").map(Number);
    return [x, y, w, h].join() + " " + osa(`tell application "System Events" to click at {${Math.round(x + w / 2 + 169)}, ${Math.round(y + 28 + (h - 28) / 2 + 46)}}`);
  };
  const no = async () => { key('set frontmost of process "Cell" to true'); await sleep(400); return key("key code 36"); };
  let came = await voice.ask(); await sleep(2500);
  log("asked:", await came(200)); shot("cell-question");
  log("return:", await no(), await came(8000), "kept", await say("microphone", { id: voice.id })); await say("set_microphone", { id: voice.id }); await sleep(3000); came = await voice.ask(); await sleep(2500); log("asked again:", await came(200), "hidden", (await voice.state()).hidden); log("return again:", await no(), await came(8000), "kept", await say("microphone", { id: voice.id }), "hidden", (await voice.state()).hidden); await say("set_microphone", { id: voice.id }); await sleep(3000); came = await voice.ask(); await sleep(2500); log("asked a third time:", await came(200), "hidden", (await voice.state()).hidden, "front", osa(`tell application "System Events" to get {name of first process whose frontmost is true, name of windows of process "Cell"}`));
  log(await yes(), "after yes:", await came(10000), "kept", await say("microphone", { id: voice.id }), "hidden", (await voice.state()).hidden, ""); shot("cell-after");
  await sleep(500);
  log("speech:", await (await voice.ask(null, "speech"))(20000));
  const was = await voice.state();
  log("live", was.live, await say("set_microphone", { id: voice.id, allow: false })); await sleep(3000);
  const now = await voice.state(); log("taken away: loaded again", now.born !== was.born, "live", now.live, "|", await (await voice.ask())());
  log("give back", await say("set_microphone", { id: voice.id, allow: true })); await sleep(3000); log(await (await voice.ask())(), "| speech", await (await voice.ask(null, "speech"))(20000));
  log("ask again", await say("set_microphone", { id: voice.id })); await sleep(3000);
  const s2 = await voice.ask(null, "speech"); await sleep(2500); shot("cell-speech-question"); log("speech with a question:", await s2(200), await yes(), await s2(20000), "kept", await say("microphone", { id: voice.id }));
  log("own window", await say("set_place", { id: voice.id, name: "main", place: "own" }));
  log("add other", await say("add", { dir: other.dir }), await say("start", { id: other.id })); await sleep(3000);
  await other.up(); came = await other.ask(); await sleep(1500); shot("cell-other"); log("another app, out of sight:", await came(200), "kept", await say("microphone", { id: other.id }));
  a.kill(); await sleep(1000);
  await say("quit", { now: true }).catch(() => {});
}
process.exit(0);

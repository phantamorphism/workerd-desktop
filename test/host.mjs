// Milestones 1 and 2: the library, without windows. Real workerd, real files, real kills.
import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { check, finish, gone, host, sleep, temp, tree, alive } from "./lib.mjs";

// The notes example, without the secret, so that no keychain is needed here.
const app = (name, from, change = () => {}) => {
  const dir = join(temp, name);
  cpSync(from, dir, { recursive: true, filter: (f) => !f.includes("/vault") });
  const file = join(dir, "app.json"), json = JSON.parse(readFileSync(file));
  change(json);
  writeFileSync(file, JSON.stringify(json));
  return dir;
};
const notes = app("notes", "examples/notes", (a) => {
  delete a.workers.web.bindings.AUTHOR;
  a.services.vault.command = [resolve("target/debug/notes-vault")];
});
const chat = (n) => app(`chat${n}`, "examples/chat", (a) => { a.id = `dev.example.chat${n}`; });
function post(path, body) {
  return new Promise((done) => {
    let out = "";
    const s = connect(path, () => s.write(`POST /windows HTTP/1.1\r\nContent-Length: ${body.length}\r\n\r\n${body}`));
    s.on("data", (d) => (out += d)).on("close", () => done(out)).on("error", (e) => done(e.code));
  });
}
const sockets = () => readdirSync(tmpdir()).filter((f) => /^wd-[0-9a-f]{12}$/.test(f)).map((f) => join(tmpdir(), f));
const N = "dev.example.notes";

function vault(path) {
  return new Promise((done) => {
    let out = "";
    const s = connect(path, () => s.write("GET /v1/signing-key HTTP/1.1\r\nHost: vault\r\n\r\n"));
    s.on("data", (d) => (out += d)).on("close", () => done(out)).on("error", (e) => done(e.code));
  });
}
async function socket(w) {
  const ws = new WebSocket(w.origin.replace("http", "ws") + "/room", { headers: { cookie: w.cookie } });
  const s = { ws, closed: false, got: [] };
  ws.onclose = () => (s.closed = true);
  ws.onmessage = (e) => s.got.push(e.data);
  await new Promise((r, j) => { ws.onopen = r; ws.onerror = () => j(new Error("the WebSocket was refused")); });
  s.say = async (text) => { ws.send(text); for (let i = 0; i < 100 && !s.got.includes(text); i++) await sleep(20); return s.got.includes(text); };
  return s;
}

try {
  console.log("# 1. Library and app config");
  let h = await host();
  let r = await h.start(notes);
  check("the example starts", r.status?.state === "running", r.error);
  let w = await h.window(N);
  check("its window gets in", w.status === 303 && (await w.get("/")).status === 200);
  check("nobody else does", (await fetch(w.origin + "/api/notes")).status === 403);
  if (process.platform === "linux") {
    const pid = (await h.ask(`status ${N}`)).status.pid;
    const token = /HOST_TOKEN=([0-9a-f]+)/.exec(readFileSync(`/proc/${pid}/environ`, "utf8"))?.[1];
    check("the token in workerd's environment no longer works", token && (await fetch(`${w.origin}/.host/session?token=${token}`)).status === 403);
  }
  const [note] = await w.json("/api/notes", { text: "first" });
  check("a worker reaches the native service it's bound to", /^[0-9a-f]{64}$/.test(note?.sig));
  const dir = sockets().find((d) => existsSync(join(d, "vault.sock"))), sock = join(dir, "vault.sock");
  const { port, host: address } = new URL(w.origin);
  const tried = await w.json("/api/unbound", {
    fetches: ["http://vault/v1/signing-key", `${w.origin}/`, `http://localhost:${port}/`],
    connects: [address, `localhost:${port}`, `unix:${sock}`],
  });
  check("a worker without that binding doesn't", tried.bindings.length === 0 && Object.entries(tried).every(([k, v]) => k === "bindings" || !v.reached));
  check("nor does another process", (await vault(sock)).startsWith("HTTP/1.1 403"));
  check("console output is in the log", JSON.stringify(await h.ask(`logs ${N}`)).includes("saving a note of 5 characters"));
  check("a second host on the same data is refused", /already running/.test((await host()).first.error));
  let kids = tree(h.p.pid).map((p) => p.pid);
  await h.quit();
  check("quitting leaves nothing running", kids.length === 3 && (await gone(kids)), `${kids.length} processes`);
  check("or behind", !existsSync(dir));

  h = await host();
  await h.start(notes);
  const before = w.origin;
  w = await h.window(N);
  const list = await w.json("/api/notes", { text: "first" });
  check("data survives a restart", list.length === 2 && list[1].sig === note.sig);
  check("the address stays the same between runs", w.origin === before, w.origin);
  kids = tree(h.p.pid).map((p) => p.pid);
  h.p.kill("SIGKILL");
  check("killing the app leaves nothing running", await gone(kids));

  h = await host();
  await h.start(notes);
  kids = tree(h.p.pid);
  const wd = kids.find((p) => p.args.includes("--control-fd")).pid;
  process.kill(kids.find((p) => p.args.includes("--workerd-host-supervise")).pid, "SIGKILL");
  await sleep(200);
  const left = alive(wd);
  h.p.kill("SIGKILL");
  h = await host();
  r = await h.start(notes);
  check("a workerd left by a killed supervisor is replaced", left && r.status?.state === "running" && !alive(wd), r.error);
  await h.stop(N);
  check("and its sockets are cleaned up", sockets().length === 1, `${sockets().length} folder, the host's own`);
  const own = join(sockets()[0], "host.sock");
  check("the host doesn't take calls from other processes", (await post(own, '{"op":"list"}')).endsWith("this process isn't a running app"));

  const broken = async (name, change, expected) => {
    const dir = app(name, "examples/chat", (a) => { a.id = `dev.example.${name}`; change(a); });
    const e = (await h.start(dir)).error ?? "it started";
    check(`a mistake is explained: ${name}`, expected.test(e), e.split("\n")[0]);
    return dir;
  };
  await broken("wrong-field", (a) => { a.workers.web.mian = a.workers.web.main; delete a.workers.web.main; }, /^app\.json, workers\.web\.mian: unknown field/);
  await broken("missing-file", (a) => { a.workers.web.main = "src/nope.ts"; }, /src\/nope\.ts: there is no such file/);
  await broken("wrong-class", (a) => { a.workers.web.objects = { Rooom: {} }; a.workers.web.bindings.ROOMS.object = "Rooom"; }, /^app\.json, workers\.web\.objects\.Rooom: src\/web\.ts doesn't export this class/);
  const typo = join(temp, "typo");
  cpSync("examples/chat", typo, { recursive: true });
  writeFileSync(join(typo, "src/web.ts"), "export default { fetch( { return new Response() } }");
  check("a mistake is explained: syntax", /src\/web\.ts:1:/.test((await h.start(typo)).error));
  await h.quit();

  console.log("\n# 2. Several at once");
  h = await host(join(temp, "many"));
  const id = (n) => `dev.example.chat${n}`;
  check("one starts", (await h.start(chat(1))).status?.state === "running");
  const one = await h.window(id(1)), line = await socket(one);
  const pid = (await h.ask(`status ${id(1)}`)).status.pid;
  let drops = 0;
  const steady = async (what) => {
    const ok = (await line.say(what)) && !line.closed && (await h.ask(`status ${id(1)}`)).status.pid === pid;
    if (!ok) drops++;
    check(`the first app's connection holds while another ${what}`, ok);
  };
  let t = performance.now();
  r = await h.start(chat(2));
  const added = performance.now() - t;
  const two = await h.window(id(2)), line2 = await socket(two);
  await line2.say("in two");
  await steady("is added");
  await h.stop(id(2));
  await steady("is stopped");
  await h.start(chat(2));
  const again = await socket(await h.window(id(2)));
  await sleep(100);
  check("the restarted app has its data", again.got.includes("in two"));
  await steady("is restarted");
  process.kill((await h.ask(`status ${id(2)}`)).status.pid, "SIGKILL");
  await sleep(300);
  r = await h.ask(`status ${id(2)}`);
  check("the killed app is reported", r.status.state === "failed", r.status.reason);
  await steady("is killed");
  check("the first app answers only its own windows", (await fetch(one.origin + "/", { headers: { cookie: two.cookie } })).status === 403);
  check("an app can't be started twice", /already running/.test((await h.start(join(temp, "chat1"))).error));

  for (let n = 2; n <= 6; n++) await h.start(n === 2 ? join(temp, "chat2") : chat(n));
  const memory = await h.ask("memory");
  check("six run side by side", Object.keys(memory).length === 6);
  await steady("four more are added");
  console.log(`info adding an app took ${Math.round(added)} ms, bundling included`);
  console.log(`info resident memory each: ${Object.values(memory).map((b) => Math.round(b / 1048576)).join(", ")} MB`);
  if (process.platform === "linux") {
    const own = [];
    for (let n = 1; n <= 6; n++) {
      const s = readFileSync(`/proc/${(await h.ask(`status ${id(n)}`)).status.pid}/smaps_rollup`, "utf8");
      own.push(["Private_Clean", "Private_Dirty"].reduce((a, k) => a + +new RegExp(`${k}:\\s+(\\d+)`).exec(s)[1], 0) / 1024);
    }
    console.log(`info of which not shared with the others: ${own.map((m) => Math.round(m)).join(", ")} MB`);
  }
  kids = tree(h.p.pid).map((p) => p.pid);
  t = performance.now();
  await h.quit();
  check("quitting stops all six", await gone(kids), `${Math.round(performance.now() - t)} ms, with a connection open`);
} catch (e) {
  check("the test ran to its end", false, e.stack);
}
finish();

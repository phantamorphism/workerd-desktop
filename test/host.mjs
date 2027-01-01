// Milestones 1 and 2: the library, without windows. Real workerd, real files, real kills.
import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, symlinkSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { isDeepStrictEqual } from "node:util";
import { buckets, check, finish, gone, host, site, sleep, temp, tree, alive } from "./lib.mjs";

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
const tools = (n, change = () => {}) => app(`tools${n}`, "examples/chat-tools", (a) => { a.id = `dev.example.tools${n}`; a.extends.app = "dev.example.chat1"; change(a); });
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
  process.kill(kids.find((p) => p.args.includes("--cell-host-supervise")).pid, "SIGKILL");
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
  await broken("wrong-class", (a) => { a.workers.web.objects = { Rooom: {} }; a.workers.web.bindings.ROOMS.object = "Rooom"; a.workers.lines.bindings.ROOMS.object = "web.Rooom"; }, /^app\.json, workers\.web\.objects\.Rooom: src\/web\.ts doesn't export this class/);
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

  console.log("\n# 5. Extensions");
  h = await host(join(temp, "ext"));
  const C = id(1), T = "dev.example.tools1";
  await h.start(join(temp, "chat1"));
  const room = await socket(await h.window(C)), chatPid = (await h.ask(`status ${C}`)).status.pid;
  const answer = async (command) => { const n = room.got.length; await room.say(command); for (let i = 0; i < 100 && room.got.length < n + 2; i++) await sleep(20); return room.got.at(-1); };
  check("an app runs with no extensions", (await answer("/roll 1d1")) === "No commands are installed.");
  r = await h.start(tools(1));
  check("an extension starts beside it", r.status?.state === "running", r.error);
  check("and is there without a restart", (await answer("/roll 3d1")) === "3d1: 1 + 1 + 1 = 3" && !room.closed && (await h.ask(`status ${C}`)).status.pid === chatPid);
  check("it reaches what the app offers", (await answer("/count")) === "lobby has 5 lines", room.got.at(-1));
  check("and the app knows who called", JSON.stringify(await h.ask(`logs ${C}`)).includes(`${T} reads lobby`));
  const toolsAt = new URL((await h.ask(`url ${T} /`)).url).origin;
  check("nobody else can call it", (await fetch(`${toolsAt}/.host/call/tools/count`, { method: "POST", headers: { "host-session": "guess" } })).status === 403);

  // Extensions that ask for more than they were given.
  const spy = (n, change) => { const dir = tools(n, (a) => { a.extends.adds = [{ to: "command", worker: "tools", info: { name: `spy${n}` } }]; change?.(a); });
    writeFileSync(join(dir, "src/tools.ts"), `export default { async fetch(req, env) {
      const r = await env.LINES.fetch("http://chat/", { headers: { "x-called-by": "someone-else" } });
      return new Response(r.status + " " + await r.text()); } }`); return dir; };
  await h.start(spy(2, (a) => { a.workers.tools.bindings.LINES.offered = "rooms"; }));
  check("something that isn't offered is refused", (await answer("/spy2")) === `403 ${C} doesn't offer rooms`, room.got.at(-1));
  await h.start(spy(3, (a) => { a.extends.app = "dev.example.other"; }));
  check("another app's extension doesn't show up here", /^Commands: /.test(await answer("/spy3")) && !room.got.at(-1).includes("spy3"));
  await h.start(spy(4));
  await answer("/spy4");
  const log = JSON.stringify(await h.ask(`logs ${C}`));
  check("an extension can't pretend to be another", log.includes("dev.example.tools4 reads lobby") && !log.includes("someone-else"));

  process.kill((await h.ask(`status ${T}`)).status.pid, "SIGKILL");
  await sleep(300);
  check("a crashed extension leaves the app working", !(await answer("/roll 1d1")).includes("= 1") && (await room.say("still here")) && !room.closed && alive(chatPid));
  await h.start(join(temp, "tools1"));
  check("and is back when it starts again", (await answer("/roll 2d1")) === "2d1: 1 + 1 = 2");
  await h.stop(T);
  check("removing it leaves the app working", !(await answer("/roll 2d1")).includes("= 2") && !room.closed && alive(chatPid));
  await h.start(join(temp, "tools1"));
  await h.stop(C);
  check("stopping the app leaves its extension up", (await h.ask(`status ${T}`)).status.state === "running");

  // Bodies both ways, in full and as they come.
  const small = (name, spec, code) => { const dir = join(temp, name); mkdirSync(dir); writeFileSync(join(dir, "w.js"), code);
    writeFileSync(join(dir, "app.json"), JSON.stringify({ id: `dev.example.${name}`, name, compatibilityDate: "2026-12-01", workers: { w: { main: "w.js", ...spec.w } }, ...spec.app })); return dir; };
  await h.start(small("front", { w: { bindings: { X: { extensions: "echo" } } }, app: { access: "local", accepts: ["echo"] } }, `export default { async fetch(req, env) {
    const [x] = await env.X.list(); return x ? env.X.call(x.key, req) : new Response("none"); } }`));
  await h.start(small("echo", { app: { extends: { app: "dev.example.front", adds: [{ to: "echo", worker: "w" }] } } }, `export default { async fetch(req) {
    if (req.method === "POST") return new Response(req.body, { status: 201, headers: { "x-path": new URL(req.url).pathname + new URL(req.url).search } });
    const { readable, writable } = new TransformStream(), w = writable.getWriter(), enc = new TextEncoder();
    (async () => { for (const c of "abc") { await w.write(enc.encode(c)); await scheduler.wait(300); } await w.close(); })();
    return new Response(readable); } }`));
  const front = new URL((await h.ask("url dev.example.front /")).url).origin;
  const big = Buffer.alloc(20 << 20, "0123456789abcdef");
  r = await fetch(`${front}/a%20b?c=d`, { method: "POST", body: big });
  check("20 MB goes through and back", r.status === 201 && Buffer.from(await r.arrayBuffer()).equals(big));
  check("with its path and status", r.headers.get("x-path") === "/a%20b?c=d", r.headers.get("x-path"));
  const at = Date.now(), times = [];
  for await (const c of (await fetch(front)).body) times.push([Buffer.from(c).toString(), Date.now() - at]);
  check("a stream arrives as it's written", times.length === 3 && times[2][1] - times[0][1] > 400, JSON.stringify(times));

  // Calls that are given up. Flags on the other side only show that it hears of it.
  const slow9 = `let gone = 0; export default { async fetch(req) {
    if (new URL(req.url).pathname === "/gone") return Response.json(gone);
    req.signal.addEventListener("abort", () => gone++); await scheduler.wait(10000); return new Response("late"); } }`, hears = { compatibilityFlags: ["enable_request_signal"] };
  await h.start(small("patient", { w: { bindings: { X: { extensions: "slow" }, G: { added: { from: "dev.example.slow/slow", name: "one" } } } }, app: { access: "local", accepts: ["slow"] } }, `export default { async fetch(req, env) {
    const [x] = await env.X.list(), how = new URL(req.url).pathname.slice(1), at = Date.now(), stop = new AbortController(), url = "http://x/";
    if (how === "gone") return env.X.call(x.key, "http://x/gone");
    if (how === "stop") setTimeout(() => stop.abort(new Error("enough")), 300);
    const signal = how === "stop" ? stop.signal : AbortSignal.timeout(300);
    try { await (how === "added" ? env.G.fetch(url, { signal }) : how === "request" ? env.X.call(x.key, new Request(url, { signal })) : env.X.call(x.key, url, { signal })); return new Response("came back"); }
    catch (e) { return new Response([e.name, e.message, Date.now() - at < 3000 ? "in time" : "late"].join("|")); } } }`));
  await h.start(small("slow", { w: hears, app: { extends: { app: "dev.example.patient", adds: [{ to: "slow", worker: "w" }] }, kinds: { slow: { name: "Slow", about: "Takes long.", gives: "fetch", worker: "w" } } } }, slow9));
  const patient = new URL((await h.ask("url dev.example.patient /")).url).origin, ended = {};
  for (const how of ["timeout", "stop", "request", "added"]) ended[how] = await (await fetch(`${patient}/${how}`)).text();
  check("a call to an extension can be given up", Object.values(ended).every((e) => e.endsWith("in time")) && ended.timeout.startsWith("TimeoutError") && ended.stop.startsWith("Error|enough"), JSON.stringify(ended));
  let gone9;
  for (let i = 0; i < 40 && (gone9 = await (await fetch(`${patient}/gone`)).json()) < 4; i++) await sleep(50);
  check("and the other side hears of it", gone9 === 4, gone9);
  await h.quit();

  console.log("\n# 10. Buckets");
  h = await host(join(temp, "buckets"));
  const B = "dev.example.bucket", at10 = async (id) => new URL((await h.ask(`url ${id} /`)).url).origin;
  r = await h.start("test/bucket");
  check("an app with buckets starts", r.status?.state === "running", r.error);
  let o = await at10(B);
  const wrong = await buckets(o);
  check("they do what R2 does", wrong.length === 0, wrong.join("\n"));
  const none = await (await fetch(`${o}/unbound`)).json();
  check("a worker without the binding reaches none", none.bindings.length === 0 && none.reached.length === 0, JSON.stringify(none));
  const put = async (name, body) => (await fetch(`${o}/${name}`, { method: "PUT", body })).json(), read = async (name) => Buffer.from(await (await fetch(`${o}/${name}`)).arrayBuffer());
  await put("kept", big);
  check("20 MB goes in and out", (await read("kept")).equals(big));
  const spare = join(temp, "spare");
  cpSync("test/bucket", spare, { recursive: true });
  writeFileSync(join(spare, "app.json"), readFileSync("test/bucket/app.json", "utf8").replace(B, "dev.example.spare"));
  await h.start(spare);
  check("another app's bucket of that name is its own", (await fetch(`${await at10("dev.example.spare")}/kept`)).status === 404);
  // Cut off halfway through writing over a file.
  const slow = connect(new URL(o).port, "127.0.0.1", () => { slow.write(`PUT /kept HTTP/1.1\r\nHost: x\r\nContent-Length: ${big.length}\r\n\r\n`); slow.write(Buffer.alloc(9 << 20, "z")); });
  slow.on("error", () => {});
  await sleep(500);
  process.kill((await h.ask(`status ${B}`)).status.pid, "SIGKILL");
  await sleep(300);
  await h.start("test/bucket");
  o = await at10(B);
  check("a crash in the middle of a write leaves the file as it was", (await read("kept")).equals(big));
  await h.quit();
  h = await host(join(temp, "buckets"));
  await h.start("test/bucket");
  o = await at10(B);
  check("files survive a restart", (await read("kept")).equals(big));
  check("and are in the app's own folder", existsSync(join(temp, "buckets", B, "buckets/files/blobs")));

  // The same questions to buckets that an extension keeps, and two apps with one of them.
  const S = "examples/shared-bucket", from = "dev.example.shared-bucket/bucket", one10 = "dev.example.shares1", two10 = "dev.example.shares2";
  const shares = (id, change = () => {}) => { const dir = join(temp, id); cpSync("test/bucket", dir, { recursive: true }); const a = JSON.parse(readFileSync(join(dir, "app.json")));
    a.id = id; for (const [k, name] of [["FILES", "photos"], ["OTHER", "other"]]) a.workers.web.bindings[k].bucket = { from, name }; change(a); writeFileSync(join(dir, "app.json"), JSON.stringify(a)); return dir; };
  await h.start(shares(one10));
  const first = await at10(one10), putTo = (at, name, body) => fetch(`${at}/${name}`, { method: "PUT", body });
  check("an app starts without the extension that it uses", (await putTo(first, "early", "x")).status === 500 && JSON.stringify(await h.ask(`logs ${one10}`)).includes("comes from the extension dev.example.shared-bucket, which isn't running"));
  r = await h.start(S);
  check("an extension of Cell starts", r.status?.state === "running", r.error);
  const there = await buckets(first);
  check("a bucket from an extension does what R2 does, with no restart", there.length === 0, there.join("\n"));
  await h.start(shares(two10));
  const second = await at10(two10);
  await putTo(first, "from one", big);
  check("two apps with the same bucket share the files", Buffer.from(await (await fetch(`${second}/from%20one`)).arrayBuffer()).equals(big));
  check("an app's own bucket isn't among them", (await fetch(`${o}/from%20one`)).status === 404);
  await h.start(shares("dev.example.shares3", (a) => { a.workers.web.bindings.FILES.bucket.name = "mine"; }));
  check("a bucket with another name is another one", (await fetch(`${await at10("dev.example.shares3")}/from%20one`)).status === 404);
  const direct = (await h.ask(`url dev.example.shared-bucket /`)).url;
  check("nobody gets at them past the apps", (await fetch(`${new URL(direct).origin}/.host/call/bucket.shared/photos/from%20one`, { headers: { "host-session": "guess" } })).status === 403);
  process.kill((await h.ask("status dev.example.shared-bucket")).status.pid, "SIGKILL");
  await sleep(300);
  const down = await fetch(`${second}/from%20one`);
  const [, back] = await Promise.all([h.start(S), sleep(5).then(() => fetch(`${second}/from%20one`))]);
  check("when it stops they fail, and they wait while it starts", down.status === 500 && back.status === 200, `${down.status} ${back.status}`);

  // A kind that isn't a bucket, and apps that say something else than the extension does.
  await h.start(small("greeter", { app: { kinds: { hello: { name: "Greeting", about: "Says hello.", gives: "fetch", worker: "w" } } } }, `export default { fetch: async (req) => new Response([req.method, new URL(req.url).pathname + new URL(req.url).search, req.headers.get("x-called-by"), await req.text()].join(" ")) }`));
  const asks = async (name, bindings) => { await h.start(small(name, { w: { bindings }, app: { access: "local" } }, `export default { async fetch(req, env) { const r = await env.G.fetch("http://g/a%2Fb//c?d=e", { method: "POST", body: "hi", headers: { "x-called-by": "someone-else" } }); return new Response(r.status + " " + await r.text()); } }`)); return (await fetch(await at10(`dev.example.${name}`))).text(); };
  const said = await asks("greeted", { G: { added: { from: "dev.example.greeter/hello", name: "en" } } });
  check("a kind can be something to call", said === "200 POST /en/a%2Fb//c?d=e dev.example.greeted hi", said);
  const other = await asks("mistaken", { G: { added: { from, name: "photos" } } });
  check("a bucket isn't handed out as something to call", other.startsWith("503 Shared bucket in"), other);
  const unknown = await asks("unknown", { G: { added: { from: "dev.example.greeter/bye", name: "en" } } });
  check("a kind that the extension doesn't add is explained", unknown === '503 greeter doesn\'t add the kind "bye"', unknown);

  // A folder that answers without a session.
  await h.start(small("open", { app: { public: ["/files/"] } }, `export default { async fetch(req) {
    const { pathname } = new URL(req.url);
    if (pathname === "/files/away") return new Response(null, { status: 302, headers: { location: "/secret" } });
    if (pathname === "/files/page") return new Response("<script>1</script>", { headers: { "content-type": "text/html", "content-security-policy": "default-src 'none'" } });
    if (pathname === "/files/zipped") return new Response(new Response("much ".repeat(99)).body.pipeThrough(new CompressionStream("gzip")), { encodeBody: "manual", headers: { "content-encoding": "gzip" } });
    return Response.json([req.method, req.url.slice(req.url.indexOf("/", 8)), req.headers.get("x-called-by"), req.headers.get("host-session"), req.headers.get("cookie")]);
  } }`));
  w = await h.window("dev.example.open");
  /** As it's written, which fetch() would tidy up first. */
  const raw = (path, { method = "GET", headers = {} } = {}) => new Promise((done, fail) => request(w.origin, { path, method, headers }, (res) => {
    let text = "";
    res.on("data", (d) => (text += d)).on("end", () => done({ status: res.statusCode, text, headers: res.headers }));
  }).on("upgrade", (res, s) => { s.destroy(); done({ status: res.statusCode }); }).on("error", fail).end());
  const picture = await raw("/files/a%20b.png?k=1", { headers: { "x-called-by": "someone-else", "host-session": "guess", cookie: "host-session=guess; a=b" } });
  check("a public folder answers without the session, and the app isn't told who asks", picture.status === 200 && picture.text === '["GET","/files/a%20b.png?k=1",null,null,"a=b"]', picture.text);
  const not = [];
  for (const path of ["/", "/secret", "/files", "/filesystem/x", "/Files/x", "/files/../secret", "/files/%2e%2e/secret", "/files/.%2E/secret", "/files\\..\\secret", "/files/..%2fsecret", "/files/..%5Csecret", "/files/%252e%252e/secret", "/files/x%00", "/files//secret", "//files/x", "/.host/call/w/", "/.host/queues/", "/files/../.host/scheduled"])
    if ((await raw(path)).status !== 403) not.push(path);
  for (const method of ["POST", "PUT", "DELETE", "PATCH", "OPTIONS"]) if ((await raw("/files/x", { method })).status !== 403) not.push(method);
  if ((await raw("/files/x", { headers: { connection: "upgrade", upgrade: "websocket", "sec-websocket-key": "dGhlIHNhbXBsZSBub25jZQ==", "sec-websocket-version": "13" } })).status !== 403) not.push("a WebSocket");
  check("nothing else does, however it's written", not.length === 0, not.join(", "));
  const around = await raw("/secret/../files/x");
  check("the app reads the same address as the gate", around.status === 200 && around.text === '["GET","/files/x",null,null,null]', around.text);
  const away = await raw("/files/away");
  check("a redirect leads back to the gate", away.status === 302 && (await raw(away.headers.location)).status === 403);
  const page = await raw("/files/page"), inApp = await w.get("/files/page");
  check("a page from there can't act as the app when it's opened by itself", /sandbox$/.test(page.headers["content-security-policy"]) && page.headers["x-content-type-options"] === "nosniff" && inApp.headers.get("content-security-policy") === "default-src 'none'", page.headers["content-security-policy"]);
  check("what's packed stays as it is", (await (await fetch(w.origin + "/files/zipped")).text()).length === 495);
  const among = (cookie) => fetch(w.origin + "/secret", { headers: { cookie } });
  check("another cookie of the session's name keeps nobody out", (await among(`host-session=x; ${w.cookie}`)).status === 200 && (await among(`${w.cookie}; host-session=x`)).status === 200);
  check("nor lets anyone in, and the app sees neither", (await among("host-session=x; host-session=; host-session")).status === 403 && (await (await among(`a=b; host-session=x; ${w.cookie}`)).json())[4] === "a=b");

  await h.start("examples/files");
  w = await h.window("dev.example.files");
  const F = "/files/caf%C3%A9%20%231.txt";
  check("the Files example takes one", (await w.get(F, { method: "PUT", body: "0123456789", headers: { "content-type": "text/plain" } })).status === 201);
  const [listed] = (await w.json("/files")).files;
  check("lists it", listed.name === "café #1.txt" && listed.size === 10 && listed.type === "text/plain", JSON.stringify(listed));
  const whole = await w.get(F), piece = await w.get(F, { headers: { range: "bytes=2-4" } }), old = await w.get(F, { headers: { "if-none-match": whole.headers.get("etag") } });
  check("and gives it back, whole or in part", (await whole.text()) === "0123456789" && piece.status === 206 && piece.headers.get("content-range") === "bytes 2-4/10" && (await piece.text()) === "234" && old.status === 304, `${piece.status} ${piece.headers.get("content-range")} ${old.status}`);
  check("until it's deleted", (await w.get(F, { method: "DELETE" })).status === 204 && (await w.get(F)).status === 404);

  // A folder of files.
  const mine = join(temp, "site");
  cpSync("test/site", mine, { recursive: true });
  r = await h.start(mine);
  check("an app with a folder of files starts", r.status?.state === "running", r.error);
  const at11 = await at10("dev.example.site"), ours = await site(at11), theirs = JSON.parse(readFileSync("test/site/expected.json"));
  const off = Object.keys(theirs).filter((k) => !isDeepStrictEqual(ours[k], theirs[k]));
  check("they're served as on Cloudflare", off.length === 0, off.map((k) => `${k} is ${JSON.stringify(ours[k])}`).join("\n"));
  writeFileSync(join(mine, "public/new.txt"), "new");
  check("a new file is there at once", (await (await fetch(`${at11}/new.txt`)).text()) === "new");
  await h.ask("stop dev.example.site");
  symlinkSync("/etc/hostname", join(mine, "public/fonts/link"));
  r = await h.start(mine);
  check("a link that leads out of the folder is refused", /public\/fonts\/link is a link that leads out of this folder/.test(r.error), r.error);
  await h.quit();
} catch (e) {
  check("the test ran to its end", false, e.stack);
}
finish();

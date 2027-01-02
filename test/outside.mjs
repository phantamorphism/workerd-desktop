// Apps on the internet: who gets in through a tunnel, to what, and what's left when it ends. The tunnels' programs are
// stand-ins from test/tunnels, so nothing here leaves this computer. What a stand-in can't pass on, such as a broken
// request, goes straight to the door.
import { spawnSync } from "node:child_process";
import { cpSync, existsSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { request as plain } from "node:http";
import { request } from "node:https";
import { connect } from "node:net";
import { join } from "node:path";
import { isDeepStrictEqual } from "node:util";
import { browse } from "./driver.mjs";
import { check, core, coreEnv, corePid, finish, gone, serve, sleep, temp, tree } from "./lib.mjs";
import { ca, HOST, fake, programs, set, way } from "./tunnels/setup.mjs";

const OUT = "dev.example.out", OTHER = "dev.example.other";
const env = coreEnv("out", { CELL_NAME: "test", ...programs });
const until = async (test, tries = 100) => { for (let i = 0; i < tries; i++) { const it = await test(); if (it) return it; await sleep(100); } return null; };
const say = (...args) => { const r = spawnSync(core, args, { env, encoding: "utf8" }); return { code: r.status, out: r.stdout, err: r.stderr }; };

/** An app that only says what reaches it. */
const app = (id, more = {}) => {
  const dir = join(temp, id);
  cpSync("test/outside", dir, { recursive: true });
  const it = JSON.parse(readFileSync(join(dir, "app.json")));
  writeFileSync(join(dir, "app.json"), JSON.stringify({ ...it, outside: ["/"], id, name: id.split(".").at(-1), ...more }));
  return dir;
};
const ask = (send, options, body) => new Promise((done, fail) => {
  const r = send({ host: "127.0.0.1", ca, ...options }, (res) => {
    const all = [];
    res.on("data", (d) => all.push(d)).on("end", () => { const text = Buffer.concat(all).toString(); done({ status: res.statusCode, headers: res.headers, text, get json() { return JSON.parse(text); } }); }).on("error", fail);
  });
  r.on("error", fail).end(body);
});
/** A call from the internet, by way of a tunnel. */
const call = (path, { pass, port = 443, tunnel = `tailscale-${port}`, host = HOST, method = "GET", headers = {}, body } = {}) =>
  ask(request, { port: way(tunnel).at, servername: HOST, path, method, headers: { host, ...(pass && { authorization: `Bearer ${pass}` }), ...headers } }, body);
/** Bytes as they are, straight to a door. Gives back all that it says. */
const raw = (door, text) => new Promise((done) => {
  const s = connect(door, "127.0.0.1", () => s.write(text));
  let said = "";
  s.on("data", (d) => (said += d)).on("close", () => done(said)).on("error", () => done(said));
  setTimeout(() => s.end(), 600);
});
/** An open connection: what it has said so far, and whether it's still there. */
const opened = (path, pass, headers = {}) => new Promise((done, fail) => {
  const it = { said: "", open: true }, over = () => (it.open = false);
  const r = request({ host: "127.0.0.1", ca, port: way("tailscale-443").at, servername: HOST, path, headers: { host: HOST, authorization: `Bearer ${pass}`, ...headers } });
  it.close = () => r.destroy();
  r.on("response", (res) => { it.status = res.statusCode; res.on("data", (d) => (it.said += d)).on("close", over).on("error", over); done(it); });
  r.on("upgrade", (res, s) => { it.status = res.statusCode; it.socket = s; s.on("data", (d) => (it.said += d)).on("close", over).on("error", over); done(it); });
  r.on("error", (e) => { over(); fail(e); });
  r.end();
}).catch((e) => ({ status: 0, said: String(e), open: false }));
const WS = { connection: "upgrade", upgrade: "websocket", "sec-websocket-version": "13", "sec-websocket-key": "dGhlIHNhbXBsZSBub25jZQ==" };
/** One short text frame, masked with zeros. */
const frame = (text) => Buffer.concat([Buffer.from([0x81, 0x80 | text.length, 0, 0, 0, 0]), Buffer.from(text)]);

let c, p;

// A Cell that was in use before it could do any of this. Whatever it runs for a tunnel would leave a line in `ran`.
try {
  const ran = join(temp, "ran"), spy = join(temp, "spy"), old = coreEnv("before", { CELL_NAME: "before", CELL_TAILSCALE: spy, CELL_CLOUDFLARED: spy });
  writeFileSync(spy, `#!/bin/sh\necho "$@" >> '${ran}'\n`, { mode: 0o755 });
  const silent = app("dev.example.silent", { outside: undefined });
  const cell = async (name, args = {}) => { const at = new URL(c.address), r = await ask(plain, { port: +at.port, path: `/api/${name}`, method: "POST", headers: { host: at.host, authorization: `Bearer ${at.hash.slice(1)}` } }, JSON.stringify(args)); return r.status === 200 ? r.json : { error: r.json }; };
  const run = () => until(async () => { const all = await cell("apps"); return all.length === 2 && all.every((a) => a.status.state === "running"); });
  c = await serve(old, app("dev.example.ready"), silent);
  await run();
  c.kill("SIGTERM"); await c.code;
  c = await serve(old);
  check("its apps start again, as they did", await run());
  const page = await browse(c.address);
  await page.sees("2 running"); await page.click("css:[data-app='dev.example.ready']"); await page.tab("internet");
  await page.sees("Nobody outside this computer"); await page.click("css:[data-page=settings]"); await page.sees("Shared now");
  await page.leave();
  await sleep(1500);
  const shown = await cell("outside");
  check("nothing is shared, no program runs for it, and nothing of it is kept", shown.apps.length === 0 && shown.tunnel === null && !existsSync(ran) && !existsSync(join(old.CELL_DATA, "outside.json")), `${JSON.stringify(shown)} ${existsSync(ran) && readFileSync(ran, "utf8")}`);
  check("there's no keeper for a tunnel either", !tree(c.pid).some((t) => t.args.includes("--cell-host-keeper")));
  const r = await cell("share", { id: "dev.example.silent" });
  check("an app that doesn't say it's made for outside can't be shared, by a click or a command", /isn't made to be reached/.test(r.error) && /isn't made/.test(spawnSync(core, ["share", "silent"], { env: old, encoding: "utf8" }).stderr) && !existsSync(ran) && (await cell("outside")).apps.length === 0, JSON.stringify(r));
  // Not even by way of the file.
  c.kill("SIGTERM"); await c.code;
  writeFileSync(join(old.CELL_DATA, "outside.json"), JSON.stringify({ way: "tailscale", apps: { "dev.example.silent": { on: true, port: 443, passes: [] } } }));
  c = await serve({ ...old, ...programs });
  await until(() => way("tailscale-443"));
  await run();
  const made = await cell("make_pass", { id: "dev.example.silent", name: "x" });
  check("and with a pass, its door opens onto nothing", (await Promise.all(["/", "/echo", "/streams"].map((path) => call(path, { pass: made.pass })))).every((r) => r.status === 404));
  c.kill("SIGTERM"); await c.code;
  check("its tunnel ends with it", !way("tailscale-443"));
} catch (e) { check("a Cell from before ran to its end", false, e.stack); c?.kill("SIGTERM"); await c?.code; }

try {
  c = await serve(env, app(OUT, { outside: JSON.parse(readFileSync("test/outside/app.json")).outside }), app(OTHER));
  const home = +new URL(c.address).port, token = new URL(c.address).hash.slice(1);
  /** A command, as Cell's own page sends it. */
  const cell = async (name, args = {}) => {
    const r = await ask(plain, { port: home, path: `/api/${name}`, method: "POST", headers: { host: `cell.localhost:${home}`, authorization: `Bearer ${token}` } }, JSON.stringify(args));
    return r.status === 200 ? r.json : { error: r.json };
  };
  const state = async (id = OUT) => (await cell("outside")).apps.find((a) => a.id === id);
  const up = (id = OUT) => until(async () => (await state(id))?.tunnel?.state === "up" && state(id));
  await until(async () => (await cell("apps")).every((a) => a.status.state === "running"));

  // Nothing until someone shares.
  check("nothing is shared until someone says so", (await cell("outside")).apps.length === 0 && !tree(c.pid).some((t) => /tunnels/.test(t.args)) && readdirSync(fake).every((f) => f.endsWith(".pem")));
  await cell("share", { id: OUT });
  let s = await up();
  check("a shared app gets its address from Tailscale", s?.address === `https://${HOST}/` && s.port === 443, JSON.stringify(s));
  const door = way("tailscale-443").door;

  // Who gets in.
  let r = await call("/echo");
  check("a call without a pass is refused", r.status === 401 && r.headers["www-authenticate"] === "Bearer" && !/out|cell/i.test(r.text), `${r.status} ${r.text}`);
  const made = await cell("make_pass", { id: OUT, name: "Claude" }), pass = made.pass;
  check("a pass is shown once, with how long it's good for", /^cell_[0-9a-f]{64}$/.test(pass) && Math.abs(made.until - Date.now() - 90 * 864e5) < 60_000);
  r = await call("/echo?x=1", { pass, method: "POST", body: "hello" });
  check("with it, the call gets through", r.status === 200 && r.json.body === "hello" && r.json.method === "POST", r.text);
  check("the app sees its address on the internet", r.json.url === `https://${HOST}/echo?x=1`, r.json.url);
  check("a browser there is told that its pages get no microphone, as nobody allowed it, and no camera", r.headers["permissions-policy"] === "camera=(), microphone=()", r.headers["permissions-policy"]);
  check("and who calls", isDeepStrictEqual(JSON.parse(r.json.headers["cell-caller"]), { pass: made.id, name: "Claude", in: "program" }), r.json.headers["cell-caller"]);
  check("but not the pass, the session or what the tunnel says", !r.text.includes(pass) && !Object.keys(r.json.headers).some((h) => /authorization|session|forwarded|tailscale/.test(h)), Object.keys(r.json.headers).join());
  r = await call("/echo", { headers: { "cell-pass": pass, authorization: "Bearer the-app-s-own" } });
  check("an app's own pass goes through beside Cell's", r.status === 200 && r.json.headers.authorization === "Bearer the-app-s-own" && !r.json.headers["cell-pass"]);
  const wrong = [pass.slice(0, -1), pass + "0", "cell_" + "0".repeat(64), token, "", "null"];
  check("nothing but the whole pass does", (await Promise.all(wrong.map((w) => call("/echo", { pass: w })))).every((r) => r.status === 401));
  check("nor the pass in the address", (await call(`/echo?pass=${pass}&token=${token}`)).status === 401);
  const foreign = (await cell("make_pass", { id: OTHER, name: "Claude" })).pass;
  check("nor one for another app", (await call("/echo", { pass: foreign })).status === 401);

  // What's behind it.
  for (const path of ["/", "/streams", "/echox", "/page/../streams", "/echo/%2e%2e/streams", "/echo/..%2fstreams", "/echo\\..\\streams", "/ECHO"]) {
    r = await call(path.includes("\\") ? "/echo" : path, { pass });
    if (path.includes("\\")) r = { status: +(await raw(door, `GET ${path} HTTP/1.1\r\nHost: a\r\nAuthorization: Bearer ${pass}\r\n\r\n`)).split(" ")[1] };
    check(`${path} isn't one of the app's paths for others`, r.status === 404 || r.status === 400, r.status);
  }
  check("nor is anything of the host's", (await Promise.all(["/.host/session?token=", "/.host/open?session=x", "/.host/queues/state", "/.host/call/web/"].map((path) => call(path, { pass })))).every((r) => r.status === 404));
  const label = `test.cell.localhost:${home}`;
  for (const host of [`cell.localhost:${home}`, `localhost:${home}`, `127.0.0.1:${home}`, `${OTHER}.${label}`, `${OUT}.${label}`, "evil.example"]) {
    const [bare, api, given] = [await call("/api/apps", { host, method: "POST", headers: { authorization: `Bearer ${token}` } }), await call("/api/apps", { host, pass, method: "POST" }), await call("/echo", { host, pass })];
    check(`a call that says it's for ${host.replace(String(home), "<port>")} still goes to this app alone`, bare.status === 401 && api.status === 404 && given.json.url === `https://${HOST}/echo` && given.json.headers.host === HOST, `${bare.status} ${api.status} ${given.status}`);
  }
  const lies = { "host-session": "x", "x-called-by": "me", "cell-caller": '{"name":"Me"}', "cell-anything": "x", "x-forwarded-host": "cell.localhost", "x-forwarded-for": "127.0.0.1", forwarded: "for=127.0.0.1", "tailscale-user-login": "someone", "cf-connecting-ip": "127.0.0.1", "x-real-ip": "127.0.0.1" };
  check("what a caller says about themselves lets nobody in", (await call("/echo", { headers: lies })).status === 401);
  r = await call("/echo", { pass, headers: lies });
  check("and the app doesn't hear it", JSON.parse(r.json.headers["cell-caller"]).name === "Claude" && Object.keys(lies).filter((h) => h !== "cell-caller").every((h) => r.json.headers[h] === undefined), JSON.stringify(r.json.headers));

  // Requests that two programs could read in two ways.
  const bearer = `Authorization: Bearer ${pass}\r\n`, second = `GET /streams HTTP/1.1\r\nHost: a\r\n\r\n`;
  for (const [what, text] of [
    ["two lengths", `POST /echo HTTP/1.1\r\nHost: a\r\n${bearer}Content-Length: 0\r\nContent-Length: ${second.length}\r\n\r\n${second}`],
    ["a length and chunks", `POST /echo HTTP/1.1\r\nHost: a\r\n${bearer}Content-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n${second}`],
    ["a folded line", `GET /echo HTTP/1.1\r\nHost: a\r\n${bearer}X: a\r\n b: c\r\n\r\n`],
    ["a space before the colon", `GET /echo HTTP/1.1\r\nHost: a\r\n${bearer}Content-Length : 3\r\n\r\nabc`],
    ["another site's address", `GET http://cell.localhost/echo HTTP/1.1\r\nHost: a\r\n${bearer}\r\n`],
  ]) {
    const said = await raw(door, text);
    check(`a request with ${what} is refused`, said.startsWith("HTTP/1.1 400") && said.split("HTTP/1.1").length === 2);
  }
  let said = await raw(door, `POST /echo HTTP/1.1\r\nHost: a\r\n${bearer}Content-Length: 2\r\n\r\nhi${second}`);
  check("a second request behind a good one goes nowhere", said.includes('"body":"hi"') && said.split("HTTP/1.1").length === 2);
  said = await raw(door, `GET /echo HTTP/1.1\r\nHost: a\r\n${bearer}Upgrade: websocket\r\nConnection: upgrade\r\n\r\n${second}`);
  check("nor behind one that asks for a WebSocket and gets none", said.split("HTTP/1.1").length === 2);

  // From the inside, nobody can pass for someone outside.
  const inside = { host: `${OUT}.${label}` }, app1 = (await cell("way_in", { id: OUT, path: "/echo" })).path;
  const cookie = (await ask(plain, { port: home, path: app1, headers: inside })).headers["set-cookie"][0].split(";")[0];
  r = await ask(plain, { port: home, path: "/echo", headers: { ...inside, cookie, "cell-caller": '{"name":"Claude"}' } });
  check("the app's own window isn't someone outside, whatever it says", r.status === 200 && r.json.headers["cell-caller"] === undefined);
  r = await ask(plain, { port: home, path: "/echo/", headers: { ...inside, "host-session": "x", "cell-caller": '{"name":"Claude"}' } });
  check("nor is whoever reads a public folder on this computer", r.status === 200 && r.json.headers["cell-caller"] === undefined, r.text);
  check("and from outside that folder needs a pass as well", (await call("/echo/")).status === 401 && (await call("/echo/", { pass })).status === 200 && (await call("/hidden/", { pass })).status === 404);
  check("and a tunnel that leads to Cell's own port finds nothing", (await ask(plain, { port: home, path: "/api/apps", method: "POST", headers: { host: `cell.localhost:${home}`, authorization: `Bearer ${token}`, "tailscale-funnel-request": "?1" } })).status === 421);

  // Streams, WebSockets and a lot at once.
  let stream = await opened("/stream", pass);
  await sleep(500);
  const early = stream.said;
  await sleep(600);
  check("a stream comes in as it's made", early.includes("data: 0") && stream.said.length > early.length && stream.open, JSON.stringify(early));
  const streams = async () => (await ask(plain, { port: home, path: "/streams", headers: { ...inside, cookie } })).json;
  check("the app has it open", (await streams()) === 1);
  stream.close();
  check("and hears when the caller goes", await until(async () => (await streams()) === 0, 30));
  let ws = await opened("/ws", pass, WS);
  ws.socket?.write(frame("one"));
  check("a WebSocket works", ws.status === 101 && await until(() => ws.said.includes("echo one"), 30), `${ws.status} ${ws.said}`);
  check("not without a pass", (await opened("/ws", "x", WS)).status === 401);
  const big = "x".repeat(5_000_000);
  check("large bodies get through both ways", (await call("/size", { pass, method: "POST", body: big })).text === "5000000" && (await call("/size", { pass })).text.length === 3_000_000);
  check("also in chunks", (await call("/size", { pass, method: "POST", headers: { "transfer-encoding": "chunked" }, body: big })).text === "5000000");
  check("and many at once", (await Promise.all(Array.from({ length: 60 }, () => call("/echo", { pass })))).every((r) => r.status === 200));

  const cookies = (await call("/echo/cookie", { pass })).headers["set-cookie"];
  check("an app can set its own cookies and not the door's", isDeepStrictEqual(cookies, ["a=b"]), String(cookies));

  // Someone with no pass who takes their time.
  const slow = Array.from({ length: 200 }, () => { const s = connect(door, "127.0.0.1", () => s.write(`POST /.cell/in HTTP/1.1\r\nHost: a\r\nOrigin: https://${HOST}\r\nContent-Length: 200\r\n\r\nx`)); s.over = new Promise((done) => s.on("close", done)); s.on("error", () => {}).resume(); return s; });
  await sleep(300);
  let since = Date.now();
  check("many who never finish asking don't hold up Cell", (await cell("outside")).apps.length > 0 && Date.now() - since < 1000, `${Date.now() - since} ms`);
  check("and are sent away", await Promise.race([Promise.all(slow.map((s) => s.over)).then(() => true), sleep(20000)]) && (await call("/echo", { pass })).status === 200, `${Date.now() - since} ms`);

  // Ending a pass.
  const two = await cell("make_pass", { id: OUT, name: "Codex", days: 1 });
  check("two passes can't have one name", /already/.test((await cell("make_pass", { id: OUT, name: "Codex" })).error));
  stream = await opened("/stream", pass);
  const before = await streams();
  opened("/echo/slow", pass, WS);
  await until(async () => (await streams()) === before + 1);
  const other = await opened("/stream", two.pass);
  s = await state();
  check("Cell shows who is there", s.passes.find((p) => p.name === "Claude").open === 3 && s.passes.find((p) => p.name === "Claude").calls > 60 && s.refused > 10);
  await cell("end_pass", { id: OUT, pass: made.id });
  check("ending a pass closes what it had open", await until(() => !stream.open && !ws.open, 30) && other.open, `${stream.open} ${ws.open} ${other.open}`);
  check("also for one that the app hasn't answered yet", await until(async () => (await streams()) === 1, 30), await streams());
  check("and lets it in no more, while the other goes on", (await call("/echo", { pass })).status === 401 && (await call("/echo", { pass: two.pass })).status === 200);
  other.close();

  // What's kept.
  const file = join(temp, "out/outside.json"), log = readFileSync(join(temp, "out/logs/outside.log"), "utf8");
  check("the passes themselves are nowhere on disk", ![readFileSync(file, "utf8"), log].some((t) => t.includes(pass) || t.includes(two.pass)) && (statSync(file).mode & 0o777) === 0o600);
  check("the log says who called what, from where", log.includes("Claude: POST dev.example.out/echo from 203.0.113.7") && !log.includes("127.0.0.1") && log.includes("nobody: ") && !log.includes("?x=1"));

  // The app, the sharing and the tunnel come and go.
  await cell("stop", { id: OUT });
  check("an app that's stopped says so, to who has a pass", (await call("/echo", { pass: two.pass })).status === 503);
  check("and nothing to who hasn't", (await call("/echo")).status === 401);
  await cell("start", { id: OUT });
  check("it's back with the app", (await call("/echo", { pass: two.pass })).status === 200);
  let first = way("tailscale-443");
  process.kill(first.pid, "SIGKILL");
  check("a tunnel that falls over comes back", await until(() => way("tailscale-443")?.pid !== first.pid && way("tailscale-443"), 120) && (await up()) && (await call("/echo", { pass: two.pass })).status === 200);
  first = way("tailscale-443");
  const keeper = tree(c.pid).find((t) => t.args.includes("--cell-host-keeper"));
  process.kill(keeper.pid, "SIGKILL");
  check("one whose keeper is killed goes with it", await gone([keeper.pid, first.pid]));
  await until(() => way("tailscale-443"), 120);
  await up();
  stream = await opened("/stream", two.pass);
  first = way("tailscale-443");
  await cell("unshare", { id: OUT });
  check("when sharing ends, so do the tunnel, the door and what was open", await gone([first.pid]) && await until(() => !stream.open, 20) && (await raw(first.door, "GET / HTTP/1.1\r\n\r\n")) === "" && !existsSync(join(fake, "tailscale-443")));
  check("the app itself goes on", (await cell("apps")).find((a) => a.id === OUT).status.state === "running");
  await cell("share", { id: OUT });
  await up();
  check("its passes are good again once it's shared again", (await call("/echo", { pass: two.pass })).status === 200);

  // Three apps, and no more, at Tailscale.
  const more = ["a", "b"].map((n) => `dev.example.${n}`);
  for (const id of more) await cell("open", { dir: app(id) });
  await cell("share", { id: OTHER });
  s = await up(OTHER);
  check("a second app gets the next port", s.address === `https://${HOST}:8443/` && s.port === 8443);
  r = await call("/streams", { pass: foreign, port: 8443, host: `${HOST}:8443` });
  check("an app that lists / is open as a whole, with a pass for it", r.status === 200 && (await call("/echo", { pass: two.pass, port: 8443 })).status === 401);
  check("and knows its port", (await call("/echo", { pass: foreign, port: 8443 })).json.url === `https://${HOST}:8443/echo`);
  await cell("share", { id: more[0] });
  check("a fourth is refused", (await state(more[0])).port === 10000 && /room for three/.test((await cell("share", { id: more[1] })).error));
  await cell("open", { dir: app("dev.example.shy", { outside: [] }) });
  check("and so is one that says no", /isn't made/.test((await cell("share", { id: "dev.example.shy" })).error));

  // In a browser.
  const mine = await cell("make_pass", { id: OUT, name: "Me" });
  const map = [443, 8443].map((port) => `MAP ${HOST}:${port} 127.0.0.1:${way(`tailscale-${port}`).at}`).join(",");
  p = await browse("about:blank", ["--no-proxy-server", "--ignore-certificate-errors", `--host-resolver-rules=${map}`]);
  await p.go(`https://${HOST}/page`);
  check("a browser without a pass is asked for one", await p.sees("This needs a pass"));
  await p.type("input", "cell_nonsense\ue007");
  check("which has to be good", await p.sees("isn't good"));
  await p.go("about:blank");
  await p.go(mine.link);
  check("a link with a pass opens the app where its window does", await p.sees('"ws":"echo hi"') && (await p.url()) === `https://${HOST}/page`, `${await p.url()} ${await p.text()}`);
  const got = JSON.parse(await p.run(() => document.getElementById("said").textContent));
  check("its page can't read the pass", got.cookie === "" && JSON.parse(got.echo).in === "browser" && JSON.parse(got.echo).name === "Me", JSON.stringify(got));
  // The other app is on the same name, so the cookie goes along with what it asks for.
  await p.go((await cell("make_pass", { id: OTHER, name: "Me" })).link);
  await p.sees('"ws":"echo hi"');
  const tries = await p.run(async (host) => {
    const tries = {}, attempt = async (name, f) => { try { tries[name] = String(await f()); } catch (e) { tries[name] = `no: ${e.name}`; } };
    await attempt("read", async () => (await fetch(`https://${host}/echo`, { credentials: "include" })).status);
    await attempt("socket", () => new Promise((done) => { const ws = new WebSocket(`wss://${host}/ws`); ws.onopen = () => done("open"); ws.onerror = () => done("no"); }));
    await fetch(`https://${host}/echo`, { method: "POST", mode: "no-cors", credentials: "include", body: "from-another-app" }).catch(() => {});
    return tries;
  }, HOST);
  const calls = readFileSync(join(temp, "out/logs/outside.log"), "utf8").split("\n").filter((l) => l.includes("Me: POST dev.example.out/echo"));
  check("another shared app's page can't use it", tries.read.startsWith("no") && tries.socket === "no" && calls.length === 0, JSON.stringify(tries));
  const theirs = await cell("make_pass", { id: OUT, name: "Someone else" });
  await p.go("about:blank");
  await p.go(theirs.link);
  check("a link with someone else's pass doesn't take its place unasked", await p.sees("has another pass already"));
  await p.click("Keep the one I have");
  await p.go(`https://${HOST}/page`);
  check("and the browser can keep what it has", await p.sees('\\"name\\":\\"Me\\"'), await p.text());
  await p.go("about:blank");
  await p.go(theirs.link);
  await p.click("Use the new pass");
  check("or take the new one", await p.sees('\\"name\\":\\"Someone else\\"'));
  await cell("end_pass", { id: OUT, pass: "Someone else" });
  await p.go(`https://${HOST}/page`);
  check("once the pass ends, so does the browser's way in", await p.sees("This needs a pass"));

  // When Tailscale isn't ready.
  await cell("unshare", { id: OTHER });
  await cell("unshare", { id: more[0] });
  for (const [mode, expected] of [["off", /is off/], ["out", /signed out/], ["busy", /already exists for port 443/]]) {
    await cell("unshare", { id: OUT });
    set(mode);
    await cell("share", { id: OUT });
    s = await until(async () => { const s = await state(); return s.tunnel?.state === "failed" && s; });
    check(`when Tailscale is ${mode}, Cell says what's wrong`, expected.test(s?.tunnel.reason), s?.tunnel.reason);
  }
  await cell("unshare", { id: OUT });
  set("hangs");
  await cell("share", { id: OUT });
  const stuck = await until(() => tree(c.pid).find((t) => t.args === "sleep 300"));
  since = Date.now();
  check("one that never answers holds up nothing", (await cell("outside")).apps.length > 0 && Date.now() - since < 1000, `${Date.now() - since} ms`);
  await cell("unshare", { id: OUT });
  check("and ends with the sharing, with what it started", Date.now() - since < 6000 && await gone([stuck.pid]), `${Date.now() - since} ms`);
  set("asks");
  await cell("share", { id: OUT });
  s = await until(async () => { const s = await state(); return s.tunnel?.state === "asks" && s; });
  check("and when it has to be allowed first, where", s?.tunnel.link === "https://login.tailscale.com/f/funnel?node=abc" && s.tunnel.text === "Funnel is not enabled on your tailnet. To enable, visit:", JSON.stringify(s?.tunnel));
  set("");
  check("which then goes through by itself", await until(up, 30) && (await call("/echo", { pass: two.pass })).status === 200);

  // After a restart.
  let all = tree(c.pid).map((t) => t.pid);
  c.kill("SIGTERM");
  await c.code;
  check("nothing is left when Cell stops", await gone(all) && !existsSync(join(fake, "tailscale-443")), `${all.length} processes`);
  c = await serve(env);
  await up();
  await until(async () => (await cell("apps")).find((a) => a.id === OUT).status.state === "running");
  check("what was shared is again when Cell starts, with the same passes", (await call("/echo", { pass: two.pass })).status === 200);
  all = tree(c.pid).map((t) => t.pid);
  c.kill("SIGKILL");
  check("nor when Cell is killed", await gone(all) && all.length > 3);

  // From a terminal, with Cloudflare.
  c = await serve(env);
  await until(async () => (await cell("apps")).find((a) => a.id === OUT).status.state === "running");
  await up();
  check("the command says what's shared", say("status").out.includes(`${OUT}: https://${HOST}/`), say("status").out);
  check("Cloudflare needs the name of a tunnel", /say which tunnel/.test(say("tunnel", "cloudflare").err) && /isn't the name/.test(say("tunnel", "cloudflare", "--token").err));
  first = way("tailscale-443");
  r = say("tunnel", "cloudflare", "cell");
  check("choosing it ends what Tailscale had", r.code === 0 && await gone([first.pid]) && !(await state()).on, r.out + r.err);
  check("an app needs a name there", /say which name/.test(say("share", "out").err));
  r = say("share", "out", "out.example.com");
  const cf = { tunnel: "cloudflared", host: "out.example.com" };
  check("with one, it's up", r.code === 0 && /^.*\bhttps:\/\/out\.example\.com\/$/m.test(r.out) && r.out.includes("The tunnel is up"), r.out + r.err);
  r = say("pass", "out", "Zoë at work", "7");
  const zoe = r.out.trim();
  r = await call("/echo", { ...cf, pass: zoe });
  check("and a pass from the command works", r.status === 200 && JSON.parse(r.json.headers["cell-caller"]).name === "Zoë at work" && r.json.url === "https://out.example.com/echo" && !Object.keys(r.json.headers).some((h) => h.startsWith("cf-")), r.text);
  check("the tunnel leads to the doors of what's shared and nowhere else", (() => { const rules = way("cloudflared").config.ingress; return rules.length === 2 && rules[0].hostname === "out.example.com" && rules[1].service === "http_status:404"; })());
  check("the list of passes has no passes in it", say("pass", "out").out.includes("Zoë at work: until ") && !say("pass", "out").out.includes("cell_"), say("pass", "out").out);
  say("end-pass", "out", "Zoë at work");
  check("one can be ended there too", (await call("/echo", { ...cf, pass: zoe })).status === 401);
  say("unshare", "out");
  set("plain");
  say("share", "out");
  check("a call over http is refused, pass or not", (await call("/echo", { ...cf, pass: two.pass })).status === 403);
  set("");
  say("share", "other", "other.example.com");
  await cell("end_pass", { id: OTHER, pass: "Claude" });
  say("tunnel", "tailscale");
  await up(OTHER);
  const ports = (await cell("outside")).apps.filter((a) => a.on).map((a) => a.port).sort();
  check("back at Tailscale, no two apps have one port", isDeepStrictEqual(ports, [443, 8443]), ports.join());
  say("unshare", "other");
  say("tunnel", "cloudflare");
  say("unshare", "out");
  set("remote");
  say("share", "out");
  s = await until(async () => { const s = await state(); return s.tunnel?.state === "failed" && s; });
  await sleep(6000);
  check("when Cloudflare puts other settings in place of Cell's, the tunnel stops for good", /took the place/.test(s?.tunnel.reason) && !way("cloudflared"), s?.tunnel.reason);
  await cell("forget", { id: OUT });
  check("an app that's taken off the list leaves no passes behind", !readFileSync(file, "utf8").includes(OUT));
  all = tree(c.pid).map((t) => t.pid);
  check("`cell stop` leaves nothing", say("stop").code === 0 && await gone([c.pid, ...all]));
} catch (e) {
  await p?.picture("failure").catch(() => {});
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
}
await p?.leave();
c?.kill("SIGTERM");
await c?.code;
check("no tunnel is left", !["tailscale-443", "tailscale-8443", "tailscale-10000", "cloudflared"].some(way) && corePid(join(temp, "out")) === null);
finish();

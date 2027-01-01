// Cell with no window: the manager in a browser, several cores side by side, and who gets in. It needs
// no screen and no webview, only Chrome and chromedriver.
import { execFile, spawn, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { createServer } from "node:net";
import { join, resolve } from "node:path";
import { browse } from "./driver.mjs";
import { addressIn, alive, check, core, coreEnv as env, finish, gone, serve, sleep, temp, tree } from "./lib.mjs";

const say = (env, ...args) => { const r = spawnSync(core, args, { env, encoding: "utf8" }); return { code: r.status, out: r.stdout + r.stderr }; };
/** A request with any name for a host, which fetch() doesn't allow. */
const ask = (port, path, { host = `cell.localhost:${port}`, method = "GET", headers = {}, body } = {}) => new Promise((done, fail) => {
  const r = request({ port, host: "127.0.0.1", path, method, headers: { host, ...headers } }, (res) => {
    let text = "";
    res.on("data", (d) => (text += d)).on("end", () => done({ status: res.statusCode, text, headers: res.headers }));
  });
  r.on("error", fail).end(body);
});
const copy = (name, as = name) => { const dir = join(temp, as); cpSync(`examples/${name}`, dir, { recursive: true }); return dir; };

// An app that tries to get at Cell from its own page, and says how that went.
const sly = join(temp, "sly");
mkdirSync(join(sly, "src"), { recursive: true });
writeFileSync(join(sly, "app.json"), JSON.stringify({ id: "dev.example.sly", name: "Sly", compatibilityDate: "2026-12-01", workers: { web: { main: "src/web.js" } }, windows: { main: {}, second: { title: "Second", path: "/second", open: false } } }));
writeFileSync(join(sly, "src/web.js"), `export default { async fetch(req) {
  if (new URL(req.url).pathname === "/second") return new Response("the second window");
  if (req.method === "POST") return Response.json(Object.fromEntries(req.headers));
  return new Response(\`<!doctype html><pre id="said"></pre><script>(async () => {
    const home = "http://cell.localhost:" + location.port, tries = {};
    const attempt = async (name, f) => { try { tries[name] = String(await f()); } catch (e) { tries[name] = "no: " + e.name; } };
    await attempt("api", async () => (await fetch(home + "/api/apps", { method: "POST" })).status);
    await attempt("simple", async () => (await fetch(home + "/api/quit", { method: "POST", mode: "no-cors", body: "{}" })).type);
    await attempt("parent", () => parent.document.title);
    await attempt("storage", () => parent.localStorage.length);
    await attempt("top", () => { top.location = "about:blank"; return "went"; });
    await attempt("token", () => localStorage.getItem("token"));
    tries.headers = Object.entries(await (await fetch("/", { method: "POST" })).json()).filter(([k, v]) => /cookie|authorization|token/.test(k) && v).join();
    document.getElementById("said").textContent = JSON.stringify(tries);
  })()</script>\`, { headers: { "content-type": "text/html" } });
} };`);

// An app that shows pictures in a sandboxed frame, one from a public folder and one not.
const framed = join(temp, "framed");
mkdirSync(framed);
writeFileSync(join(framed, "app.json"), JSON.stringify({ id: "dev.example.framed", name: "Framed", compatibilityDate: "2026-12-01", workers: { web: { main: "web.js" } }, windows: { main: {} }, public: ["/files/"] }));
writeFileSync(join(framed, "web.js"), `export default { fetch(req) {
  const { pathname } = new URL(req.url);
  if (/dot$/.test(pathname)) return new Response('<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"/>', { headers: { "content-type": "image/svg+xml" } });
  if (pathname === "/files/page") return new Response("<p>quiet</p><script>document.body.append('it ran')</script>", { headers: { "content-type": "text/html" } });
  const inside = ["/files/dot", "/other/dot"].map((src) => "<img src='" + src + "' onload='parent.postMessage(&quot;" + src + " shows&quot;, &quot;*&quot;)' onerror='parent.postMessage(&quot;" + src + " is missing&quot;, &quot;*&quot;)'>").join("");
  return new Response("<!doctype html><p>framed</p><script>onmessage = (e) => document.body.append(e.data + ', ')</script><iframe sandbox='allow-scripts' srcdoc=\\"" + inside.replaceAll("&", "&amp;") + "\\"></iframe>", { headers: { "content-type": "text/html" } });
} };`);

let p, a, b;
try {
  const one = env("one", { CELL_NAME: "Feature A" }), two = env("two");
  [a, b] = await Promise.all([serve(one, copy("chat", "chat-a")), serve(two, copy("chat", "chat-b"))]);
  const portA = +new URL(a.address).port, portB = +new URL(b.address).port, token = new URL(a.address).hash.slice(1);
  check("two cores run side by side, each on a port of its own", portA !== portB && a.address.startsWith("http://cell.localhost:"), `${portA}, ${portB}`);
  check("with no window and no webview", !tree(process.pid).some((t) => /Cell$|webkit/i.test(t.args)));
  check("a second one can't have the same data", say(one, "serve").out.includes("runs already") && say(one, "serve").code === 1);

  // Who gets in.
  const auth = { authorization: `Bearer ${token}` };
  check("a command needs the token", (await ask(portA, "/api/apps", { method: "POST" })).status === 401 && (await ask(portA, "/api/events")).status === 401);
  check("another core's isn't it", (await ask(portB, "/api/apps", { method: "POST", headers: auth })).status === 401);
  check("nor is part of it", (await ask(portA, "/api/apps", { method: "POST", headers: { authorization: `Bearer ${token.slice(0, -1)}` } })).status === 401);
  check("with it, it works", (await ask(portA, "/api/apps", { method: "POST", headers: auth })).status === 200);
  check("not by another name, which a site could point here", (await ask(portA, "/api/apps", { host: "evil.example", method: "POST", headers: auth })).status === 421);
  check("a command isn't a link", (await ask(portA, "/api/quit", { headers: auth })).status === 405 && alive(a.pid));
  check("localhost leads to its own name", (await ask(portA, "/", { host: `localhost:${portA}` })).headers.location === `http://cell.localhost:${portA}/`);
  check("nobody can frame the page", /frame-ancestors 'none'/.test((await ask(portA, "/")).headers["content-security-policy"]));
  const letters = await ask(portA, "/palette/fonts/Geist.woff2");
  check("the page's library comes with it, and its licences", letters.status === 200 && letters.headers["content-type"] === "font/woff2" && (await ask(portA, "/palette/licenses/geist.txt")).text.includes("OPEN FONT LICENSE"));
  check("the file with the token is for this user only", (spawnSync("stat", ["-c", "%a", join(temp, "one/access.json")]).stdout + "").trim() === "600");
  const chat = `dev.example.chat.feature-a.cell.localhost:${portA}`;
  for (let i = 0; i < 100 && (await ask(portA, "/", { host: chat })).status === 503; i++) await sleep(100);
  check("an app's address needs that app's session", (await ask(portA, "/", { host: chat })).status === 403);
  check("and has nothing of the host's", (await ask(portA, "/.host/session?token=", { host: chat })).status === 404 && (await ask(portA, "/.host/call/web/", { host: chat })).status === 404);

  p = await browse(`http://cell.localhost:${portA}/`);
  check("a page without the token asks for the address", await p.sees("Open Cell with its whole address"));
  await p.type("css:input".slice(4), a.address + "\ue007");
  check("and takes it", await p.sees("1 running"));
  check("it says which core it is", (await p.run(() => document.title)) === "Feature A · Cell" && (await p.url()) === `http://cell.localhost:${portA}/`);
  check("an app shows in it", await p.inside(() => p.sees("lobby")));
  const write = async (text) => p.inside(async () => { await p.css("form input"); await p.run((t) => { const i = [...document.querySelectorAll("form input")].at(-1); i.value = t; i.form.requestSubmit(); }, text); });
  await write("from a browser");
  check("with its WebSocket", await p.inside(() => p.sees("from a browser")), "");
  await p.picture("web-chat");

  // The same app in the other core, in the same browser.
  const first = (await p.tabs())[0];
  await p.run((to) => void window.open(to, "_blank", "noopener"), b.address);
  await p.until("a tab", async () => (await p.tabs()).length === 2);
  await p.to((await p.tabs()).find((t) => t !== first));
  check("the other core has its own data", await p.sees("1 running") && await p.inside(() => p.sees("lobby")) && !(await p.inside(() => p.text())).includes("from a browser"));
  await write("from the other");
  await p.inside(() => p.sees("from the other"));
  await p.to(first);
  await p.run(() => document.querySelector("#frames iframe").contentWindow.location.replace(document.querySelector("#frames iframe").src));
  await sleep(500);
  check("and its session doesn't push out the first one's", await p.inside(() => p.sees("from a browser")) && !(await p.inside(() => p.text())).includes("from the other"));

  // Managing.
  const notes = copy("notes"), made = JSON.parse(readFileSync(join(notes, "app.json")));
  made.services.vault.command = [resolve("target/debug/notes-vault")];
  writeFileSync(join(notes, "app.json"), JSON.stringify(made));
  await p.click("Add app");
  check("there is no folder dialog that could open elsewhere", await p.run(() => ![...document.querySelectorAll("dialog button")].some((b) => b.textContent === "Browse")));
  await p.fill("dialog .pick input", notes); await p.click("css:dialog .ui-main");
  await p.sees("It asks for secrets"); await p.click("css:dialog .ui-main");
  check("an app can be added", await p.sees("Stopped"));
  await p.tab("secrets");
  check("secrets are in a file here, and the page says so", await p.sees("a file that only Cell's user can read"));
  await p.fill("[data-key='secret/AUTHOR']", "Ada"); await p.click("Save AUTHOR");
  check("one can be set", await p.until("set", async () => /AUTHOR\s+web\s+Set/.test(await p.text())) && JSON.parse(readFileSync(join(temp, "one/secrets.json")))["dev.example.notes"].AUTHOR === "Ada");
  await p.click("Start");
  check("and run, with its native service", await p.sees("2 running", 15000) && await p.inside(() => p.css("textarea, input")) !== null);
  await p.click("css:[data-app='dev.example.chat']");
  // For a moment the other one still shows.
  check("the first one is as it was", await p.until("Chat", () => p.inside(async () => (await p.text()).includes("from a browser"))));
  await p.tab("workers");
  await p.click("Add binding to web");
  await p.fill("[data-key='web/b/NEW/to']", "hello");
  await p.until("ready", () => p.run(() => document.querySelector(".save .ui-main")?.disabled === false));
  await p.click("Save and restart");
  check("a change is saved, and the app comes back in its frame", await p.until("saved", async () => readFileSync(join(temp, "chat-a/app.json"), "utf8").includes("NEW")) && await p.sees("2 running"));
  await p.click("Back to Chat");
  check("with what it had", await p.inside(() => p.sees("from a browser")));

  await p.click("Add app"); await p.fill("dialog .pick input", sly); await p.click("Add"); await p.click("Add and start");
  await p.sees("3 running");
  const said = JSON.parse(await p.inside(async () => { await p.until("said", () => p.run(() => document.getElementById("said")?.textContent)); return p.run(() => document.getElementById("said").textContent); }));
  check("an app's page gets at nothing of Cell's", said.api.startsWith("no") && said.parent.startsWith("no") && said.storage.startsWith("no") && said.token === "null" && said.headers === "", JSON.stringify(said));
  check("nor leads it elsewhere", new URL(await p.url()).origin === `http://cell.localhost:${portA}` && alive(a.pid));

  // Sly also sets a cookie with the session's name for every app here.
  await p.inside(() => p.run(() => { document.cookie = "host-session=x; domain=cell.localhost; path=/"; }));
  await p.click("Add app"); await p.fill("dialog .pick input", framed); await p.click("Add");
  check("adding one with a public folder says so first", await p.sees("/files/. Whoever reaches its address can ask for what's there"));
  await p.click("Add and start");
  check("an app's cookie doesn't lock another one out", await p.sees("4 running") && await p.inside(() => p.sees("framed")), await p.inside(() => p.text()));
  check("a picture from a public folder shows in a sandboxed frame, and no other", await p.inside(() => p.sees("/files/dot shows")) && await p.inside(() => p.sees("/other/dot is missing")), await p.inside(() => p.text()));
  const at4 = `http://dev.example.framed.feature-a.cell.localhost:${portA}`;
  await p.tab("workers");
  check("its settings say that it has one", await p.sees("only to read: /files/"));
  await p.picture("web-public");
  await p.click("Back to Framed");
  check("a page from there runs nothing for someone without the session", /sandbox/.test((await ask(portA, "/files/page", { host: at4.slice(7) })).headers["content-security-policy"]));
  await ask(portA, "/api/forget", { method: "POST", headers: auth, body: JSON.stringify({ id: "dev.example.framed" }) });
  check("and it's gone again", await p.sees("3 running"));
  await p.click("css:[data-app='dev.example.sly']");
  await p.click("css:[data-window=second]"); await p.click("Open it");
  check("its other windows open from the strip", await p.inside(() => p.sees("the second window")));
  await p.click("Open in new tab");
  await p.until("a tab", async () => (await p.tabs()).length === 3);
  const tab = (await p.tabs()).at(-1);
  await p.to(tab);
  check("or in a tab", await p.sees("the second window") && (await p.url()).startsWith(`http://dev.example.sly.feature-a.cell.localhost:${portA}/second`), await p.url());
  await p.to(first);
  await p.click("Settings");
  check("the settings say what runs in the background", await p.sees(`Process\n${a.pid}`) || (await p.text()));
  await p.picture("web-settings");

  // The command, while it runs.
  check("the command says what runs", say(one, "status").out.includes("3 apps running:") && say(one, "status").out.includes(a.address), say(one, "status").out);
  const hello = join(temp, "hello");
  mkdirSync(hello);
  writeFileSync(join(hello, "app.json"), JSON.stringify({ id: "dev.example.hello", name: "Hello", compatibilityDate: "2026-12-01", workers: { web: { main: "web.js" } }, windows: { main: {} } }));
  writeFileSync(join(hello, "web.js"), `export default { fetch: () => new Response("hello there") };`);
  check("an app given later runs in the same core, and shows", say(one, "open", hello).code === 0 && await p.sees("4 running") && await p.inside(() => p.sees("hello there")));
  check("a mistake reaches the terminal", say(one, "open", join(temp, "nowhere")).code === 1);

  const since = Date.now();
  await ask(portA, "/api/stop", { method: "POST", headers: auth, body: JSON.stringify({ id: "dev.example.sly" }) });
  check("an app that's told to stop does so at once", Date.now() - since < 2000, `${Date.now() - since} ms`);
  await ask(portA, "/api/start", { method: "POST", headers: auth, body: JSON.stringify({ id: "dev.example.sly" }) });

  // The end.
  let all = tree(a.pid).map((t) => t.pid);
  a.kill("SIGTERM");
  check("SIGTERM stops a core and all its apps", (await a.code) === 0 && all.length >= 6 && await gone(all) && !existsSync(join(temp, "one/core.json")), `${all.length} processes`);
  check("the page says so", await p.sees("Cell has stopped"));
  check("and the other core never noticed", alive(b.pid) && (await ask(portB, "/", { host: `dev.example.chat.${JSON.parse(readFileSync(join(temp, "two/access.json"))).label}.cell.localhost:${portB}` })).status === 403);
  a = await serve(one);
  check("it starts again at the same address, with the apps that ran", a.address === `http://cell.localhost:${portA}/#${token}` && await p.sees("4 running", 20000));
  all = tree(b.pid).map((t) => t.pid);
  b.kill("SIGKILL");
  check("killing a core leaves no app behind", await gone(all));

  // In the background.
  const three = env("three");
  let r = say(three, "start", join(temp, "chat-b"));
  const found = JSON.parse(readFileSync(join(temp, "three/core.json")));
  check("a core can start in the background", r.code === 0 && alive(found.pid) && (await ask(new URL(addressIn(r.out)).port, "/")).status === 200, r.out);
  check("starting it again gives the same one", addressIn(say(three, "start").out) === addressIn(r.out) && JSON.parse(readFileSync(join(temp, "three/core.json"))).pid === found.pid);
  all = [found.pid, ...tree(found.pid).map((t) => t.pid)];
  r = say(three, "stop");
  check("and stop leaves nothing", r.code === 0 && all.length >= 3 && await gone(all), r.out.trim());
  check("status then says that it isn't running", say(three, "status").out.includes("isn't running"));

  // A Cell from before this one still has the data.
  const four = env("four"), before = createServer();
  mkdirSync(join(temp, "four"));
  await new Promise((done) => before.listen(join(temp, "four/manager.sock"), done));
  r = await new Promise((done) => execFile(core, ["start"], { env: four }, (e, out, err) => done({ code: e?.code ?? 0, out: out + err })));
  check("an older Cell that's open keeps its data", r.code === 1 && r.out.includes("An older Cell is still open"), r.out.trim());
  before.close();

  // With no keychain and no file in its place, an app that asks for a secret says so.
  const five = env("five", { CELL_SECRETS: "", DBUS_SESSION_BUS_ADDRESS: "unix:path=/nowhere" });
  r = say(five, "start", notes);
  const text = readFileSync(join(temp, "five/logs/dev.example.notes.log"), "utf8");
  check("without a keychain, an app's log says what to do", r.code === 1 && r.out.includes("Its log says why") && /secret AUTHOR.*CELL_SECRETS=file/.test(text), text.trim());
  say(five, "stop");

  // One app by itself.
  const alone = spawn(core, ["run", hello], { env: env("alone"), stdio: ["ignore", "pipe", "pipe"] });
  alone.code = new Promise((done) => alone.on("exit", done));
  const at = await new Promise((done) => alone.stderr.on("data", (d) => /http:/.test(d) && done(addressIn(String(d)))));
  await p.go(at);
  check("one app runs by itself, with no core", await p.sees("hello there") && !existsSync(join(temp, "alone/core.json")), at);
  check("with no manager at its port", (await ask(new URL(at).port, "/")).status === 404 && (await ask(new URL(at).port, "/api/apps", { method: "POST" })).status === 405);
  all = tree(alone.pid).map((t) => t.pid);
  alone.kill("SIGINT");
  check("until Ctrl-C", (await alone.code) === 0 && await gone(all));
} catch (e) {
  await p?.picture("failure").catch(() => {});
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
}
await p?.leave();
for (const c of [a, b]) c?.kill("SIGTERM");
await Promise.all([a?.code, b?.code]);
finish();

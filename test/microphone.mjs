// The microphone for apps: who is asked, what is kept, and who gets it. In Cell's window, in a window of its own and in an app that
// runs by itself. Run it with test/ui.sh. The devices are WebKit's make-believe ones. test/microphone-page.mjs has Cell in a browser.
import { spawn } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { join, resolve } from "node:path";
import { launch, shot, windowNamed, x } from "./driver.mjs";
import { check, finish, sleep, temp, until } from "./lib.mjs";

const PORT = 9100 + Math.floor(Math.random() * 800), data = join(temp, "data"), env = { CELL_DATA: data, CELL_MOCK_MICROPHONE: "1" };

// Does what the test says, and says what came of it. `who` is the page itself or a frame in it.
const PAGE = `<!doctype html><title>x</title><body style="margin:0;background:COLOR;height:100vh"><h1 style="margin:0;padding:20px">NAME</h1><textarea autofocus></textarea><script>
  const born = Math.random(), frames = {}, tracks = [];
  const listen = (want) => navigator.mediaDevices.getUserMedia(want).then((s) => { tracks.push(...s.getTracks()); return s.getTracks().map((t) => t.kind).join(); }, (e) => e.name);
  const frame = (name, set) => { const f = document.createElement("iframe"); f.allow = "microphone; camera"; f.hidden = true; set(f); document.body.append(f); frames[name] = f; };
  const ASKS = "<script>onmessage = (e) => navigator.mediaDevices.getUserMedia(e.data).then(() => parent.postMessage('audio', '*'), (e) => parent.postMessage(e.name, '*'))</scr" + "ipt>";
  frame("srcdoc", (f) => { f.srcdoc = ASKS; });
  setInterval(async () => {
    const live = tracks.filter((t) => t.readyState === "live").length;
    const todo = await (await fetch("/state", { method: "POST", body: JSON.stringify({ born, live, hidden: document.hidden }) })).json();
    for (const { n, who, want } of todo) {
      const said = who === "page" ? listen(want) : new Promise((done) => { addEventListener("message", (e) => done(e.data), { once: true }); frames[who].contentWindow.postMessage(want, "*"); });
      said.then((came) => fetch("/came", { method: "POST", body: JSON.stringify({ n, came }) }));
    }
  }, 50);
</script>`;
const app = (name, color, port, more) => {
  const dir = join(temp, name), id = `dev.example.${name.toLowerCase()}`, at = `http://127.0.0.1:${port}`;
  mkdirSync(dir);
  writeFileSync(join(dir, "app.json"), JSON.stringify({ id, name, compatibilityDate: "2026-12-01", access: "local", port, workers: { web: { main: "web.js" } }, windows: { main: { width: 500, height: 400 } }, ...more }));
  writeFileSync(join(dir, "web.js"), `let state = {}, todo = [], came = {}, n = 0;
    export default { async fetch(req) {
      const { pathname } = new URL(req.url), body = req.method === "POST" && await req.json();
      if (pathname === "/state") { if (!body) return Response.json({ ...state, came }); state = { ...body, at: Date.now() }; const now = todo; todo = []; return Response.json(now); }
      if (pathname === "/came") { came[body.n] = body.came; return new Response(); }
      if (pathname === "/ask") { todo.push({ n: ++n, ...body }); return Response.json(n); }
      return new Response(${JSON.stringify(PAGE.replace("COLOR", color).replace("NAME", name))}, { headers: { "content-type": "text/html" } });
    } };`);
  const state = async () => { try { return await (await fetch(`${at}/state`)).json(); } catch { return { came: {} }; } };
  /** Has the page ask, and gives back how to hear what came of it. */
  const ask = async (want = { audio: true }, who = "page") => {
    const n = await (await fetch(`${at}/ask`, { method: "POST", body: JSON.stringify({ who, want }) })).json();
    return (tries = 60) => until(async () => (await state()).came[n], tries);
  };
  return { dir, id, name, state, ask, up: () => until(async () => (await state()).born) };
};
const voice = app("Voice", "#cde", PORT), other = app("Other", "#edc", PORT + 1), mixed = app("Mixed", "#dec", PORT + 2, { frames: ["www.example.com"] });
const kept = (a) => JSON.parse(readFileSync(join(data, "apps.json"))).find((e) => e.id === a.id).microphone;
const TITLE = (a) => `Let ${a.name} use the microphone?`, NO = "NotAllowedError";

let p;
const add = async (a) => { await p.click("Add app"); await p.fill("dialog .pick input", a.dir); await p.click("Add"); await p.click("Add and start"); await a.up(); };
const show = (a) => p.click(`css:#side [data-app="${a.id}"]`);
/** Whether the question shows, in Cell's page. */
const asks = (a, wait) => p.until("the question", () => p.run((t) => document.querySelector("dialog[open] h2")?.textContent === t, TITLE(a)), wait);
const quiet = async () => { await sleep(700); return p.run(() => !document.querySelector("dialog[open]")); };
const choose = async (what) => { await p.tab("reach"); await p.click(`css:#microphone [data-value=${what}]`); await sleep(400); };
/** Presses Allow in a question of the system's: the buttons are along the bottom, and that one is first. */
const press = async (w) => {
  x("windowactivate", "--sync", w);
  await sleep(300);
  const { WIDTH, HEIGHT } = Object.fromEntries(x("getwindowgeometry", "--shell", w).split("\n").map((l) => l.split("=")));
  x("mousemove", "--window", w, String(Math.round(WIDTH / 4)), String(HEIGHT - 18), "click", "1");
};
const back = (a) => p.click(`Back to ${a.name}`);

try {
  p = await launch(resolve("target/debug/Cell"), [], env);
  await add(voice);
  const camera = [await voice.ask({ video: true }), await voice.ask({ audio: true, video: true })];
  check("the camera is refused, also together with the microphone, and nobody is asked", (await camera[0]()) === NO && (await camera[1]()) === NO && await quiet());

  let came = await voice.ask();
  check("the first time an app wants to listen, Cell asks, by the app's name", await asks(voice));
  await sleep(600);
  shot("microphone-question");
  check("and it hears nothing until someone answers", (await came(1)) === null && (await voice.state()).live === 0 && kept(voice) === undefined);
  check("Enter isn't a yes", await p.run(() => document.activeElement.textContent === "Don't allow"));
  const second = await voice.ask();
  await p.click("Allow");
  check("with a yes it listens", (await came()) === "audio" && (await second()) === "audio", `${await came(1)}, ${await second(1)}`);
  check("the yes is kept", kept(voice) === true);
  came = await voice.ask({ audio: true }, "srcdoc");
  check("a frame that the app wrote itself counts as the app", (await came()) === "audio" && await quiet());
  came = await voice.ask();
  check("and it isn't asked about again", (await came()) === "audio" && await quiet());

  await add(other);
  check("another app's yes isn't its own", await (async () => { came = await other.ask(); return asks(other); })());
  await show(voice).catch(() => {});
  await p.click("Don't allow");
  check("with a no it gets nothing", (await came()) === NO && kept(other) === false);
  came = await other.ask();
  check("and it isn't asked about again either", (await came()) === NO && await quiet());

  // One that nobody looks at waits until somebody does.
  await choose("ask");
  check("someone can say that it has to ask again", kept(other) === undefined);
  await show(voice);
  came = await other.ask();
  check("an app that's out of sight doesn't put a question before another one", await quiet() && (await came(1)) === null);
  await show(other);
  check("its question is there when someone goes to it", await asks(other));
  x("windowactivate", "--sync", await windowNamed("Cell"));
  await sleep(300);
  x("key", "Escape");
  check("closing it is a no", (await came()) === NO && await until(() => kept(other) === false));

  // The settings.
  const { born } = await other.state();
  await choose("yes");
  await p.picture("microphone-settings");
  await back(other);
  check("a yes in the settings counts at once, for a page that loads again", await until(async () => { const now = (await other.state()).born; return now && now !== born; }) && (came = await other.ask()) && (await came()) === "audio" && kept(other) === true);
  check("the other one went on all the while", (await voice.state()).live === 3, JSON.stringify(await voice.state()));
  await show(voice);
  const before = (await voice.state()).born;
  await choose("no");
  check("a no there ends what listens", await until(async () => { const now = await voice.state(); return now.born !== before && now.live === 0; }), JSON.stringify(await voice.state()));
  await back(voice);
  came = await voice.ask();
  check("and it gets no more of it", (await came()) === NO && await quiet());
  await choose("ask");
  await back(voice);

  // A window of its own.
  await p.click("Open in new window");
  const w = await windowNamed("Voice");
  await sleep(500);
  came = await voice.ask();
  const dialog = await windowNamed(TITLE(voice).replace("?", "\\?"));
  check("in its own window the question is there", dialog !== null && await quiet());
  await sleep(300);
  shot("microphone-own-window");
  x("windowactivate", "--sync", dialog, "key", "Escape");
  check("closing that one is a no too", (await came()) === NO && await until(() => kept(voice) === false));
  await p.until("settings", () => p.run(() => document.querySelector("[data-setup]")));
  await choose("ask");
  came = await voice.ask();
  const again = await windowNamed(TITLE(voice).replace("?", "\\?"));
  await press(again);
  check("and a yes there is kept like any other", (await came()) === "audio" && kept(voice) === true, `${await came(1)}`);
  x("windowactivate", "--sync", w, "key", "alt+F4");
  await back(voice);
  await p.sees("Voice is in its own window", 300);
  await until(async () => !(await p.text()).includes("is in its own window"));
  came = await voice.ask();
  check("which is how it is inside as well", (await came()) === "audio" && await quiet(), `${await came(1)}`);

  // Changed elsewhere, such as in a browser, while the app shows.
  const { socket } = JSON.parse(readFileSync(join(data, "core.json"))), say = (args) => new Promise((done) => request({ socketPath: socket, method: "POST", path: "/api/set_microphone" }, (r) => r.resume().on("end", done)).end(JSON.stringify({ id: voice.id, ...args })));
  const shown = (await voice.state()).born;
  await say({});
  check("taken back elsewhere, the page that shows loads again", await until(async () => { const now = (await voice.state()).born; return now && now !== shown; }));
  came = await voice.ask();
  check("and has to ask again", await asks(voice));
  x("windowactivate", "--sync", await windowNamed("Cell"));
  await sleep(300);
  x("key", "Tab");
  await sleep(100);
  x("key", "Return");
  check("the keyboard is enough to say yes", (await came()) === "audio" && kept(voice) === true);

  await add(mixed);
  came = await mixed.ask();
  check("on Linux, one that can show other sites gets nothing, as nobody can tell who asks", (await came()) === NO && await quiet());

  // An app that stops while it waits.
  await show(other);
  await choose("ask");
  await back(other);
  await other.ask();
  await asks(other);
  await fetch(`http://127.0.0.1:${PORT + 1}/state`);
  await p.run((id) => void window.__TAURI__.core.invoke("stop", { id }), other.id);
  check("a question goes when its app does", await p.until("gone", () => p.run(() => !document.querySelector("dialog[open]"))) && kept(other) === undefined);
  check("nothing is left running", await p.quit("Cell"));
  p = null;

  // By itself, with no manager.
  const alone = async (test) => {
    const a = spawn("target/debug/shell", [voice.dir], { env: { ...process.env, ...env, CELL_DATA: join(temp, "alone") }, stdio: ["ignore", "ignore", "inherit"] }), gone = new Promise((r) => a.on("exit", r));
    await windowNamed("Voice");
    await voice.up();
    await sleep(500);
    await test();
    a.kill();
    await gone;
  };
  for (const run of ["first", "next"]) {
    await alone(async () => {
      came = await voice.ask();
      const d = await windowNamed(TITLE(voice).replace("?", "\\?"));
      check(`by itself, an app asks on its ${run} run`, d !== null && (await came(1)) === null);
      if (run === "next") return;
      await press(d);
      check("and then not again", (await came()) === "audio" && (came = await voice.ask()) && (await came()) === "audio");
    });
  }
} catch (e) {
  shot("microphone-failure");
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
  await p?.quit("Cell").catch(() => {});
}
finish();

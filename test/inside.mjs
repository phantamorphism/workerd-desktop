// Apps inside the manager's window, windows moved in and out, and the manager's settings.
// Run it with test/ui.sh.
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { launch, shot, windowNamed, x } from "./driver.mjs";
import { alive, check, coreTree, finish, sleep, temp } from "./lib.mjs";

const manager = resolve("target/debug/Cell"), data = join(temp, "data"), env = { CELL_DATA: data };

// A page that says what it is every so often: the same load of it, what was typed, its size, and
// what the manager answered when it called.
const PAGE = `<!doctype html><title>x</title><body style="margin:0;background:COLOR;height:100vh"><p id="t">NAME</p><script>
  const born = Math.random(), socket = new WebSocket(location.origin.replace("http", "ws") + "/socket");
  let typed = "", drops = 0, got = [];
  socket.onclose = () => drops++;
  addEventListener("keydown", (e) => { if (e.key.length === 1) document.getElementById("t").textContent = typed += e.key; });
  const t = window.__TAURI_INTERNALS__;
  if (t) for (const [cmd, args] of [["core", { command: "apps", args: {} }], ["core", { command: "quit", args: {} }], ["move_storage", { dir: null }], ["stop", { id: "dev.example.red" }], ["show_window", { which: null, margins: { left: 0, top: 0, right: 0, bottom: 0 }, focus: false }], ["plugin:event|listen", { event: "log", target: { kind: "Any" }, handler: 1 }], ["plugin:webview|reparent", { label: "main", window: "main" }]])
    t.invoke(cmd, args).then(() => got.push("GOT IN: " + cmd), () => got.push("refused"));
  setInterval(() => fetch("/state", { method: "POST", body: JSON.stringify({ born, typed, drops, got, w: innerWidth, h: innerHeight, path: location.pathname }) }), 100);
</script>`;
const PORT = 9000 + Math.floor(Math.random() * 900);
const app = (name, color, port) => {
  const dir = join(temp, name), id = `dev.example.${name}`;
  mkdirSync(join(dir, "src"), { recursive: true });
  writeFileSync(join(dir, "app.json"), JSON.stringify({
    id, name, compatibilityDate: "2026-12-01", access: "local", port,
    workers: { web: { main: "src/web.js", objects: { Kept: {} }, bindings: { KEPT: { object: "Kept" }, WINDOWS: { windows: true } } } },
    windows: { main: { title: `The ${name} app`, width: 500, height: 400 }, about: { title: `About ${name}`, path: "/about", open: false, width: 300, height: 200 } },
  }));
  writeFileSync(join(dir, "src/web.js"), `import { DurableObject } from "cloudflare:workers";
    const state = {};
    export class Kept extends DurableObject { async add() { const n = (await this.ctx.storage.get("n") ?? 0) + 1; await this.ctx.storage.put("n", n); return n; } }
    export default { async fetch(req, env) {
      const { pathname } = new URL(req.url);
      if (pathname === "/socket") { const [a, b] = Object.values(new WebSocketPair()); b.accept(); return new Response(null, { status: 101, webSocket: a }); }
      if (pathname === "/state" && req.method === "POST") { const s = await req.json(); state[s.path] = { ...s, at: Date.now() }; return new Response(); }
      if (pathname === "/state") return Response.json(state);
      if (pathname === "/kept") console.log("kept one more");
      if (pathname === "/kept") return Response.json(await env.KEPT.get(env.KEPT.idFromName("x")).add());
      if (pathname === "/call") { const [m, ...a] = await req.json(); return Response.json(await env.WINDOWS[m](...a)); }
      return new Response(${JSON.stringify(PAGE.replace("COLOR", color).replace("NAME", name))}, { headers: { "content-type": "text/html" } });
    } };`);
  const at = `http://127.0.0.1:${port}`, get = async (path, body) => (await fetch(at + path, body && { method: "POST", body: JSON.stringify(body) })).json();
  return { dir, id, kept: () => get("/kept"), call: (...a) => get("/call", a), state: async (path = "/") => (await sleep(250), (await get("/state"))[path]) };
};
const red = app("red", "#c33", PORT), blue = app("blue", "#36c", PORT + 1);
const pidOf = (id) => coreTree(join(temp, "data")).find((t) => t.args.includes("--control-fd") && t.args.includes(`/${id}/`))?.pid;

let p;
const add = async (dir) => { await p.click("Add app"); await p.fill("dialog .pick input", dir); await p.click("Add"); await p.click("Add and start"); };
const open = async () => { p = await launch(manager, [], env); return p; };
let last;
/** Where apps show, also while another tab has that room. */
const stage = async () => (last = (await p.run(() => { const r = document.querySelector("#stage")?.getBoundingClientRect(); return r && { x: r.x, y: r.y, w: r.width, h: r.height }; })) ?? last);
const geometry = (w) => Object.fromEntries(x("getwindowgeometry", "--shell", w).split("\n").map((l) => l.split("=")));
/** The color of the middle of the stage, as someone looking at the screen would see it. */
const seen = async () => {
  await sleep(500);
  const at = await stage(), g = geometry(await windowNamed("Cell"));
  return pixel(+g.X + at.x + at.w / 2, +g.Y + at.y + at.h / 2);
};
const { execFileSync } = await import("node:child_process");
const pixel = (px, py) => execFileSync("import", ["-window", "root", "-crop", `1x1+${Math.round(px)}+${Math.round(py)}`, "-depth", "8", "txt:-"]).toString().match(/#[0-9A-F]{6}/)[0];
const RED = "#CC3333", BLUE = "#3366CC";
const type = async (text) => { x("type", "--delay", "20", text); await sleep(200); };
const fits = async (s) => { const at = await stage(); return Math.abs(s.w - at.w) <= 1 && Math.abs(s.h - at.h) <= 1; };

try {
  await open();
  await add(red.dir);
  await p.sees("1 running");
  check("a started app shows inside the manager", (await seen()) === RED && (await windowNamed("The red app", 300)) === null, await seen());
  check("it fills the room there", await fits(await red.state()), JSON.stringify(await red.state()));
  await type("one");
  check("and has the keyboard", (await red.state()).typed === "one");
  shot("inside");

  await add(join(blue.dir, "app.json"));
  check("an app can be added by its app.json", await p.sees("2 running"));
  await p.tab(); await p.click("Stop"); await p.click("Back to blue"); await p.sees("blue isn't running");
  check("one that doesn't run has nothing over its page", (await seen()) !== RED);
  await p.click("Start blue");
  await p.sees("2 running");
  check("the second one shows in the first one's place", (await seen()) === BLUE);
  await type("two");
  const [r, b] = [await red.state(), await blue.state()];
  check("what's typed goes only to the one that shows", r.typed === "one" && b.typed === "two", `${r.typed}, ${b.typed}`);
  const pids = [pidOf(red.id), pidOf(blue.id)];
  await p.click(`css:[data-app="${red.id}"]`);
  check("the sidebar switches back", (await seen()) === RED);
  await type("three");
  const same = await red.state();
  check("to the page as it was", same.born === r.born && same.typed === "onethree" && same.drops === 0, JSON.stringify(same));

  check("its page can call nothing of the manager's", same.got.length === 7 && same.got.every((g) => g === "refused"), same.got.join());

  await p.tab("workers");
  check("its settings aren't covered", (await seen()) !== RED && await p.sees("Durable Object classes"));
  await p.click("Back to red");
  check("and the app comes back", (await seen()) === RED);
  await p.click("Add app");
  check("nor is a dialog", (await seen()) !== RED);
  const corner = async () => { const at = await stage(), g = geometry(await windowNamed("Cell")); return pixel(+g.X + at.x + 40, +g.Y + at.y + at.h - 40); };
  const dimmed = await corner();
  check("and the app stays in view behind it", /^#B[345](2F|3[01]){2}$/.test(dimmed), dimmed);
  shot("dialog");
  await p.click("Cancel");
  check("which leaves the app there", (await seen()) === RED && await p.run(() => document.querySelector("#stage").childElementCount === 0));
  check("nothing is called null", await p.run(() => [...document.querySelectorAll("*")].every((e) => [...e.attributes].every((a) => a.value !== "null"))));
  const main = await windowNamed("Cell");
  x("windowsize", main, "900", "600");
  await sleep(500);
  check("it follows the manager's size", (await seen()) === RED && await fits(await red.state()), JSON.stringify(await red.state()));
  x("windowsize", main, "1080", "720");
  await p.until("its size is back", () => p.run(() => innerWidth === 1080));

  // The sidebar as a strip of icons.
  const strip = () => p.run(() => ({ width: document.querySelector("#side").offsetWidth, names: [...document.querySelectorAll("#side nav button")].map((b) => b.title), text: [...document.querySelectorAll("#side .ui-item-text, #side h1")].some((t) => t.offsetWidth > 1) }));
  await p.click("Fold the sidebar");
  check("the sidebar folds, and the app takes the room", (await seen()) === RED && await fits(await red.state()) && (await stage()).x === (await strip()).width && last.x < 70, JSON.stringify(last));
  await type("five");
  const folded = await red.state();
  check("with the page as it was, and the keyboard", folded.born === r.born && folded.drops === 0 && folded.typed === "onethreefive", JSON.stringify(folded));
  check("names show at the icons", (await strip()).names.join() === "red · Running,blue · Running" && !(await strip()).text, JSON.stringify(await strip()));
  shot("folded");
  await p.click(`css:[data-app="${blue.id}"]`);
  check("an icon switches to its app", (await seen()) === BLUE);
  await p.click(`css:[data-app="${red.id}"]`);
  await p.click("Add app");
  check("the plus asks which app, with nothing over it", (await seen()) !== RED && await p.sees("Marketplace") && await p.sees("From a folder") && await p.sees("New app"));
  await p.click("css:.shopping");
  await p.sees("Add source");
  await p.click(`css:[data-app="${blue.id}"]`);
  check("no picture is left when it leads to another page", (await seen()) === BLUE && (await corner()) === BLUE && await p.run(() => document.querySelector("#stage").childElementCount === 0));
  await p.click(`css:[data-app="${red.id}"]`);
  check("folding is kept", JSON.parse(readFileSync(join(data, "settings.json"))).folded === true);
  await p.click("Open the sidebar");
  check("and it opens again", (await seen()) === RED && (await stage()).x > 200 && await fits(await red.state()));

  // Out into a window of its own, and back.
  await p.click("Open in new window");
  const own = await windowNamed("The red app");
  await sleep(500);
  const out = await red.state(), g = own && geometry(own);
  check("it moves to a window of its own", own !== null && +g.WIDTH === 500 && +g.HEIGHT === 400, JSON.stringify(g));
  check("filling it", out.w === 500 && out.h === 400, `${out.w}x${out.h}`);
  check("and goes on as it was", out.born === r.born && out.drops === 0 && pidOf(red.id) === pids[0] && (await p.sees("The red app is in its own window")));
  await type("four");
  check("with the keyboard", (await red.state()).typed === "onethreefivefour", (await red.state()).typed);
  x("windowsize", own, "640", "480");
  await sleep(500);
  const big = await red.state();
  check("its page follows its size", big.w === 640 && big.h === 480, `${big.w}x${big.h}`);
  shot("detached");
  await p.click(`css:[data-app="${blue.id}"]`);
  check("the manager shows another app meanwhile", (await blue.state()).born === b.born);
  x("windowactivate", own);
  await sleep(300);
  x("key", "alt+F4");
  check("closing that window doesn't stop the app", await p.until("closed", async () => (await windowNamed("The red app", 100)) === null) && alive(pids[0]));
  await p.click(`css:[data-app="${red.id}"]`);
  const back = await red.state();
  check("its page is back inside, as it was", (await seen()) === RED && back.born === r.born && await fits(back), JSON.stringify(back));
  for (let i = 0; i < 6; i++) { await p.click("Open in new window"); await p.click("Bring back inside"); }
  await sleep(500);
  await type("six");
  const often = await red.state();
  check("moving it over and over leaves one page, with the keyboard", often.born === r.born && often.typed.endsWith("foursix") && (await seen()) === RED && (await windowNamed("The red app", 300)) === null, often.typed);

  // Windows that the app itself asks for.
  check("a worker's window opens on its own", (await red.call("open", "about")) === true && (await windowNamed("About red")) !== null);
  check("one more from the strip is the same one", await p.until("listed", () => p.run(() => document.querySelectorAll(".strip button").length === 2)));
  shot("strip");
  await p.click(`css:[data-app="${blue.id}"]`);
  await sleep(300);
  check("a worker's focus() brings an app inside to the front", (await red.call("focus", "main")) === true && (await seen()) === RED);
  const list = await red.call("list");
  check("list() knows which has it", list.find((w) => w.name === "main").focused && !list.find((w) => w.name === "about").focused, JSON.stringify(list));
  await red.call("setTitle", "main", "Red, retitled");
  check("a window inside can be retitled", await p.until("title", () => p.run(() => document.querySelector(".strip")?.innerText.includes("Red, retitled"))));
  await red.call("close", "main");
  check("and closed", (await p.sees("isn't open")) && (await seen()) !== RED);
  await p.click("Open it");
  check("and opened again", (await seen()) === RED && (await red.state()).born !== r.born);

  // Settings.
  await p.click("Settings");
  check("the settings say where things are", await p.sees(join(data, "apps")) && await p.sees(join(data, "logs")) && /Version\s+\d{4}-/.test(await p.text()), "");
  check("with no app over them", (await p.run(() => document.querySelector("#stage"))) === null);
  await sleep(400);
  shot("settings");
  const log = join(data, "logs", `${red.id}.log`);
  await p.click("css:[data-key='set/saveLogs']");
  await p.until("off", () => p.run(() => !document.querySelector("[data-folder=logs]")));
  check("logs can be turned off", JSON.parse(readFileSync(join(data, "settings.json"))).saveLogs === false);
  await p.click("css:[data-key='set/saveLogs']");
  await p.until("on", () => p.run(() => document.querySelector("[data-folder=logs]")));

  await red.kept();
  const n = await red.kept(), disk = join(temp, "disk");
  mkdirSync(disk);
  writeFileSync(join(disk, "mine.txt"), "mine");
  await p.click("Move the storage");
  await p.fill("dialog .pick input", disk);
  await p.click("css:dialog .ui-main");
  check("the storage moves, into a folder of its own", await p.until("moved", () => p.run((d) => document.querySelector("[data-folder=storage]")?.textContent === d, join(disk, "cell")), 15000) && !existsSync(join(data, "apps")), await p.run(() => document.querySelector("#settings")?.innerText));
  check("the apps that ran run again", await p.sees("2 running"));
  check("with their data", (await red.kept()) === n + 1 && existsSync(join(disk, "cell", red.id, "objects")));
  await p.click(`css:[data-app="${red.id}"]`);
  check("inside, as before", (await seen()) === RED);

  await p.click("Open in new window");
  await windowNamed("The red app");
  check("closing the manager and stopping its core leaves nothing", await p.quit("Cell"));
  await open();
  check("a window opens where it last was", (await windowNamed("The red app", 10000)) !== null && await p.sees("2 running", 10000));
  check("from the storage that was chosen", (await red.kept()) === n + 2);
  await p.click("Fold the sidebar");
  await sleep(500); // it moves there
  await p.click("Settings");
  await p.css("[data-key='set/place']");
  await p.choose("[data-key='set/place']", "own");
  await p.click("css:[data-key='set/resume']");
  await p.click("Move back");
  await p.click("css:dialog .ui-main");
  check("the storage moves back", await p.until("back", async () => existsSync(join(data, "apps", red.id)), 15000) && !existsSync(join(disk, "cell")) && readdirSync(disk).join() === "mine.txt");
  check("apps can open in windows of their own instead", (await windowNamed("The blue app", 10000)) !== null);
  await p.until("both", () => p.run(() => document.querySelectorAll("#side [data-state=running]").length === 2), 10000);
  await p.quit("Cell");
  await open();
  await sleep(1500);
  check("and they needn't start with the manager", (await p.run(() => document.querySelectorAll("#side [data-state=running]").length)) === 0 && (await p.text()).includes("isn't running"));
  check("a folded sidebar is still folded next time", (await strip()).width < 70);
  check("what an app printed is in its log file, for this user only", /^\d{4}-.*Z \w+: kept one more$/m.test(readFileSync(log, "utf8")) && (statSync(log).mode & 0o077) === 0);
  await p.quit("Cell");
} catch (e) {
  shot("failure");
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
  await p?.quit("Cell").catch(() => {});
}
finish();

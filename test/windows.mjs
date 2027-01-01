// Milestone 4: workers open and control their own app's windows. Run it with test/ui.sh.
import { cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { launch, ownWindows, shot, typeInto, windowNamed, x } from "./driver.mjs";
import { check, finish, sleep, temp } from "./lib.mjs";

// An app that runs whatever window calls it's sent, on a port that this test can reach.
const app = (n, port) => {
  const dir = join(temp, `app${n}`);
  mkdirSync(join(dir, "src"), { recursive: true });
  writeFileSync(join(dir, "app.json"), JSON.stringify({
    id: `dev.example.app${n}`, name: `App ${n}`, compatibilityDate: "2026-12-01", access: "local", port,
    workers: { web: { main: "src/web.js", bindings: { WINDOWS: { windows: true } } } },
    windows: { main: { title: `App ${n}` }, settings: { title: `Settings ${n}`, path: "/settings", width: 420, height: 300, open: false } },
  }));
  writeFileSync(join(dir, "src/web.js"), `export default { async fetch(req, env) {
    const { pathname } = new URL(req.url);
    if (pathname !== "/call") return new Response("<!doctype html><p>${n}: " + pathname, { headers: { "content-type": "text/html" } });
    const [method, ...args] = await req.json();
    try { return Response.json({ is: await env.WINDOWS[method](...args) }); } catch (e) { return Response.json({ error: e.message }); }
  } };`);
  const call = async (...args) => (await fetch(`http://127.0.0.1:${port}/call`, { method: "POST", body: JSON.stringify(args) })).json();
  return { dir, call };
};
const add = async (p, dir) => { await p.click("Add app"); await p.fill("dialog .pick input", dir); await p.click("Add"); await p.sees("isn't running"); };
const shown = (name) => windowNamed(name, 300).then((w) => w !== null);

let p;
try {
  p = await launch(resolve("target/debug/Cell"), [], ownWindows(join(temp, "data")));
  const one = app(1, 8931), two = app(2, 8932);
  for (const { dir } of [one, two]) { await add(p, dir); await p.click("Start"); await p.sees("is in its own window"); }
  check("windows marked to open do, and the others don't", (await windowNamed("App 1")) && !(await shown("Settings 1")));
  check("a worker opens a window from app.json", (await one.call("open", "settings")).is === true && (await windowNamed("Settings 1")) !== null);
  const size = x("getwindowgeometry", await windowNamed("Settings 1"));
  check("at the size it says", size.includes("420x300"), size.split("\n").at(-1).trim());
  check("and one that isn't in it", (await one.call("open", "note-7", { path: "/notes/7", title: "Note 7" })).is === true && (await windowNamed("Note 7")) !== null);
  check("it retitles a window", (await one.call("setTitle", "note-7", "Note 7, edited")).is === true && (await windowNamed("Note 7, edited")) !== null);
  await one.call("focus", "settings");
  await sleep(400);
  const list = (await one.call("list")).is;
  check("it lists its own windows", JSON.stringify(list.map((w) => w.name)) === '["main","note-7","settings"]' && list.find((w) => w.focused)?.name === "settings", JSON.stringify(list));
  check("opening one twice leaves one", (await one.call("open", "settings")).is === true && (await one.call("list")).is.length === 3);

  check("another app sees only its own", (await two.call("list")).is.map((w) => w.name).join() === "main");
  check("and can't touch the first app's", (await two.call("close", "settings")).is === false && (await two.call("setTitle", "note-7", "x")).is === false && (await shown("Settings 1")));
  const tricks = ["../dev:example:app1/settings", "dev:example:app1/settings", "", "a b"];
  const answers = await Promise.all(tricks.map((n) => two.call("open", n)));
  check("nor by a clever name", answers.every((a) => /letters, digits/.test(a.error)));
  check("a window can't open on another site", /starts with one/.test((await one.call("open", "away", { path: "//example.com/" })).error));

  check("it closes a window", (await one.call("close", "note-7")).is === true && await p.until("closed", async () => (await one.call("list")).is.length === 2));
  check("closing it again says it wasn't open", (await one.call("close", "note-7")).is === false);
  for (let i = 0; i < 31; i++) await one.call("open", `many-${i}`);
  check("an app can't bury the screen", /32 windows/.test((await one.call("open", "one-more")).error ?? ""));
  await p.click("css:[data-app='dev.example.app1']");
  await p.tab();
  await p.click("Stop");
  check("stopping an app closes its windows, and only those", await p.until("closed", async () => !(await shown("Settings 1"))) && (await shown("App 2")));

  // The chat example: a room in a window of its own.
  const chat = join(temp, "chat");
  cpSync("examples/chat", chat, { recursive: true });
  await add(p, chat);
  await p.click("Start");
  const lobby = await windowNamed("Chat: lobby");
  await sleep(700);
  await typeInto(lobby, "hello from the lobby");
  x("windowmove", lobby, "40", "120");
  await sleep(200);
  const { X, WIDTH, Y } = Object.fromEntries(x("getwindowgeometry", "--shell", lobby).split("\n").map((l) => l.split("=")));
  x("mousemove", String(+X + +WIDTH - 160), String(+Y + 28)); x("click", "1");
  x("type", "--delay", "15", "design"); x("key", "Return");
  const room = await windowNamed("Chat: design");
  check("the chat example opens a room in its own window", room !== null);
  await sleep(700);
  await typeInto(room, "and hello from here");
  shot("windows");
  await p.quit("Cell");
} catch (e) {
  shot("failure");
  check("the test ran to its end", false, e.stack);
  await p?.quit("Cell").catch(() => {});
}
finish();

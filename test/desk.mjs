// What an app uses of the desktop, with the real parts of one: notifications that a service shows, the system's file
// dialogs, menus in windows, and an icon that a tray shows. Run it with test/ui.sh. It also needs dunst and
// libayatana-appindicator3.
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { launch, shot, stopCore, windowNamed, x } from "./driver.mjs";
import { alive, cell, check, corePid, coreTree, finish, sleep, temp, tree, until } from "./lib.mjs";

const D = "dev.example.desk", text = JSON.stringify, mine = join(temp, "mine");
mkdirSync(mine, { recursive: true });
writeFileSync(join(mine, "letter.txt"), "Dear all");

const dunst = spawn("dunst", [], { stdio: "ignore" });
const tray = spawn("target/debug/examples/tray", [], { stdio: ["pipe", "pipe", "inherit"] });
let icons = [];
createInterface({ input: tray.stdout }).on("line", (l) => { icons = JSON.parse(l); });
const inTray = (label) => icons.some((i) => i.items.some((x) => x.label === label));
const dunstctl = (...args) => execFileSync("dunstctl", args).toString();
const shows = () => JSON.parse(dunstctl("history")).data[0].length + Number(dunstctl("count", "displayed"));

const one = cell("data"), env = { CELL_DATA: one.data, CELL_NAME: "", CELL_SECRETS: "" }, manager = resolve("target/debug/Cell");
const managers = () => tree(process.pid).filter((t) => t.args.startsWith(manager) && !t.args.includes("supervise")).length;
const windows = (name) => { try { return x("search", "--onlyvisible", "--name", `^${name}$`).split("\n").filter(Boolean).length; } catch { return 0; } };
let p, app;
const ask = (binding, call, ...args) => app(`/${binding}/${call}`, { method: "POST", body: text(args), signal: AbortSignal.timeout(20000) });
const heard = () => app("/heard");
const hears = (test) => until(async () => (await heard()).some(test), 50);
/** Fills in the system's file dialog as a person would. */
async function pick(title, path) {
  const w = await windowNamed(title);
  if (!w) return null;
  x("windowactivate", w); await sleep(500);
  if (path) { x("key", "ctrl+l"); await sleep(400); x("key", "ctrl+a"); x("type", "--delay", "12", path); await sleep(400); }
  x("key", path ? "Return" : "Escape");
  return w;
}
try {
  p = await launch(manager, [resolve("test/desk")], env);
  check("Cell opens with the app", await p.sees("1 running", 15000));
  app = await one.app(D);

  // The icon.
  check("its icon is in the tray, with a way to open it on top", await until(() => inTray("Quick note")) && icons[0].items.map((i) => i.label).join("|") === "Open Desk|-|Quick note", text(icons));
  tray.stdin.write("Quick note\n");
  check("what someone chooses there reaches the app", await hears((h) => h.on === "tray" && h.id === "quick"));
  await ask("MENUS", "setTray", { title: "3 left", items: [{ id: "tick", label: "Ticked", checked: true }] });
  check("the app changes it while it runs", await until(() => inTray("Ticked")) && icons.length === 1 && icons[0].items.find((i) => i.label === "Ticked").checked === true, text(icons));
  tray.stdin.write("Ticked\n");
  await hears((h) => h.id === "tick"); await sleep(600);
  check("a tick stays until the app takes it away", icons[0].items.find((i) => i.label === "Ticked").checked === true, text(icons));

  // Menus. The window is 1080 wide in the middle of the screen, and its menus are right under its title.
  await sleep(500);
  const main = await windowNamed("Cell");
  x("windowactivate", main);
  await p.click(`css:[data-app="${D}"]`); await sleep(600);
  shot("desk-menus");
  x("key", "ctrl+shift+n");
  check("a menu's keys work in Cell's window, and say which of the app's windows was in front", await hears((h) => h.on === "menu" && h.id === "new" && h.window === "main"), text(await heard()));
  const click = async (dx, dy) => { x("mousemove", "--window", main, String(dx), String(dy)); await sleep(200); x("click", "1"); await sleep(500); };
  await click(60, 12);
  shot("desk-menu-open");
  await click(70, 38);
  check("so does a click, and the app changes its menus for it", await hears((h) => h.on === "menu" && h.id === "pin") && await until(async () => (await one.ask("menus"))[D]?.menu[0].items[0].label === "Pinned now"), text(await one.ask("menus")));
  await ask("MENUS", "setMenu", null);

  // Files.
  const opening = ask("FILES", "open", { title: "Choose a letter", types: [{ name: "Text", extensions: ["txt"] }] });
  check("the system's dialog opens, and says which app asks", await windowNamed("Desk: Choose a letter") !== null);
  await sleep(600);
  shot("desk-open");
  await pick("Desk: Choose a letter", join(mine, "letter.txt"));
  const [letter] = await opening;
  const body = letter && await (async () => { const u = await one.ask("window_url", { id: D, path: "/" }), r = await fetch(u, { redirect: "manual" }); return (await fetch(`${new URL(u).origin}/file/read?id=${letter.id}`, { headers: { cookie: r.headers.get("set-cookie").split(";")[0] } })).text(); })();
  check("the app reads the file that someone picked", letter?.name === "letter.txt" && body === "Dear all", text([letter, body]));
  const saving = ask("FILES", "save", { name: "New.txt" });
  await pick("Desk: Save a file", join(mine, "New.txt"));
  const saved = await saving;
  check("and writes the one that someone saves", saved?.name === "New.txt" && (await app(`/file/write?id=${saved.id}`, { method: "POST", body: "written" })).size === 7 && readFileSync(join(mine, "New.txt"), "utf8") === "written", text(saved));
  const no = ask("FILES", "open", {});
  await pick("Desk: Open a file");
  check("with no for an answer it gets nothing", text(await no) === "[]");
  const secret = ask("FILES", "open", {});
  await pick("Desk: Open a file", join(one.data, "apps.json"));
  const refused = await secret;
  check("Cell's own files are refused", /one of Cell's own files/.test(refused.threw), text(refused));
  // A page's own link to download.
  x("windowactivate", main); await sleep(300);
  await click(600, 230);
  const got = await windowNamed("Desk: Save a download");
  shot("desk-download");
  await pick("Desk: Save a download", join(mine, "Mine.csv"));
  check("a page's download asks where to save it", got !== null && await until(() => existsSync(join(mine, "Mine.csv")), 40) && readFileSync(join(mine, "Mine.csv"), "utf8") === "a,b\n1,2\n");

  // Notifications.
  await ask("NOTES", "show", { id: "tea", title: "Tea is ready", body: "Four minutes", buttons: [{ id: "more", label: "One more" }] });
  await sleep(400);
  shot("desk-notification");
  check("a notification shows on the desktop", shows() === 1);
  // dunst itself only offers the first action by a command, so this is what it sends for a click on a button.
  // It's for one of the first few numbers, and the others are nobody's.
  for (let id = 1; id < 6; id++) execFileSync("dbus-send", ["--session", "--type=signal", "/org/freedesktop/Notifications", "org.freedesktop.Notifications.ActionInvoked", `uint32:${id}`, "string:0"]);
  check("its button reaches the app", await hears((h) => h.on === "notification" && h.id === "tea" && h.button === "more"), text((await heard()).slice(-1)));

  // Off.
  await p.tab("reach");
  check("its settings say what it can show", await p.sees("What it can show") && await p.sees("An icon in the menu bar or tray"));
  shot("desk-reach");
  await p.click("css:[data-key='reach/allow/notifications']");
  await until(async () => (await one.ask("apps"))[0].off?.includes("notifications"));
  check("switched off, show() says that nobody could see it", (await ask("NOTES", "show", { title: "Hush" })) === false);
  await p.click("css:[data-key='reach/allow/notifications']");
  await until(async () => !(await one.ask("apps"))[0].off);
  await p.click("css:[data-key='reach/allow/tray']");
  check("the icon goes too", await until(() => icons.length === 0), text(icons));
  await p.click("css:[data-key='reach/allow/tray']");
  check("and comes back", await until(() => inTray("Ticked")), text(icons));

  // Cell's window closes. With an icon in the tray, the program stays.
  x("windowactivate", main); await sleep(300);
  x("key", "alt+F4");
  check("the window goes, and the icon stays", await until(() => windows("Cell") === 0) && managers() === 1 && inTray("Ticked"));
  tray.stdin.write("Open Desk\n");
  check("which brings the window back", await until(() => windows("Cell") === 1));
  await sleep(500);
  x("windowactivate", await windowNamed("Cell")); await sleep(300);
  x("key", "alt+F4");
  await until(() => windows("Cell") === 0);
  await ask("NOTES", "show", { id: "back", title: "Look here" });
  await sleep(300);
  dunstctl("action", "0");
  check("so does a notification that someone presses", await until(() => windows("Cell") === 1) && await hears((h) => h.id === "back" && !h.button));
  await sleep(500);
  x("windowactivate", await windowNamed("Cell")); await sleep(300);
  x("key", "alt+F4");
  await until(() => windows("Cell") === 0);
  await ask("MENUS", "setTray", null);
  check("with no icon left and no window, the program ends and the app runs on", await until(() => managers() === 0) && alive(corePid(one.data)) && (await one.status(D)) === "running");

  // No window at all now.
  check("without a window there are no dialogs, and the app can tell", text(await ask("FILES", "open", {})) === "[]" && (await ask("FILES", "available")) === false);
  check("a notification still shows", (await ask("NOTES", "show", { id: "alone", title: "Nobody home?" })) === true);
  await sleep(300);
  dunstctl("action", "0");
  check("and pressing it opens Cell on the app", await until(() => windows("Cell") === 1) && await hears((h) => h.id === "alone"));
  await sleep(1500);
  shot("desk-again");
} catch (e) { check("the test runs through", false, e.stack); } finally {
  const all = coreTree(one.data).map((t) => t.pid);
  try { stopCore(one.data); } catch (e) { console.error(String(e)); }
  await p?.leave();
  check("nothing is left running", await until(() => !all.some(alive) && managers() === 0, 80));
  dunst.kill(); tray.kill();
}
finish();

// A trial on a Mac in Actions. It goes before the merge.
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { cell, check, finish, sleep, temp, until } from "./lib.mjs";

const D = "dev.example.desk", text = JSON.stringify, one = cell("data");
const mine = join(temp, "mine"); mkdirSync(mine, { recursive: true }); writeFileSync(join(mine, "letter.txt"), "Dear all");
const osa = (script) => { try { return execFileSync("osascript", ["-e", script], { timeout: 15000 }).toString().trim(); } catch (e) { return `ERR ${String(e.stderr ?? e).trim().slice(0, 300)}`; } };
const se = (what, app = "Cell") => osa(`tell application "System Events" to tell process "${app}" to ${what}`);
writeFileSync(join(temp, "press.swift"), `import CoreGraphics
import Foundation
let a = CommandLine.arguments, at = CGPoint(x: Double(a[1])!, y: Double(a[2])!)
for type in [CGEventType.mouseMoved, .leftMouseDown, .leftMouseUp] { CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: at, mouseButton: .left)?.post(tap: .cghidEventTap); usleep(80000) }
`);
execFileSync("swiftc", [join(temp, "press.swift"), "-o", join(temp, "press")]);
const p = spawn(resolve("target/debug/Cell"), [resolve("test/desk")], { env: { ...process.env, CELL_DATA: one.data }, stdio: ["ignore", "inherit", "inherit"] });
let app;
const ask = (binding, call, ...args) => app(`/${binding}/${call}`, { method: "POST", body: text(args) });
const heard = () => app("/heard"), hears = (test) => until(async () => (await heard()).some(test), 50);
try {
  check("it runs", await until(async () => { try { return (await one.status(D)) === "running"; } catch { return false; } }, 300));
  app = await one.app(D); await sleep(3000);
  const bar = se("get name of every menu bar item of menu bar 1");
  console.log("menu bar:", bar);
  for (const m of ["File", "Note", "Edit", "Window"]) console.log(m, "|", se(`get name of every menu item of menu 1 of menu bar item "${m}" of menu bar 1`));
  check("the app's menus are in the menu bar", /Note/.test(bar), bar);
  console.log(se(`set frontmost to true`), se(`click menu item "Pin" of menu 1 of menu bar item "Note" of menu bar 1`));
  check("a choice reaches the app", await hears((h) => h.on === "menu" && h.id === "pin"), text(await heard()));
  await sleep(500);
  console.log("after:", se("get name of every menu bar item of menu bar 1"), "|", se(`get name of every menu item of menu 1 of menu bar item "Note" of menu bar 1`));
  await ask("MENUS", "setMenu", null); await sleep(500);
  osa('tell application "System Events" to keystroke "n" using {command down, shift down}');
  check("its keys work", await hears((h) => h.on === "menu" && h.id === "new"), text(await heard()));
  const icon = async (downs) => {
    const [x, y] = se("get position of menu bar item 1 of menu bar 2").split(", ").map(Number), [w, hh] = se("get size of menu bar item 1 of menu bar 2").split(", ").map(Number);
    try { execFileSync(join(temp, "press"), [String(x + w / 2), String(y + hh / 2)], { timeout: 10000 }); } catch (e) { console.log(String(e)); } await sleep(900);
    console.log("icon at", x, y, w, hh, "menus:", se("get name of every menu of menu bar item 1 of menu bar 2"), osa('tell application "System Events" to get name of every menu item of menu 1 of menu bar item 1 of menu bar 2 of process "Cell"'));
    for (let i = 0; i < downs; i++) { osa('tell application "System Events" to key code 125'); await sleep(200); }
    osa('tell application "System Events" to key code 36'); await sleep(600);
  };
  await icon(2);
  check("the icon's menu reaches the app", await hears((h) => h.on === "tray"), text(await heard()));
  const typeIn = async (path) => { osa('tell application "System Events" to keystroke "g" using {command down, shift down}'); await sleep(1200); osa(`tell application "System Events" to keystroke "${path}"`); await sleep(1200); osa('tell application "System Events" to key code 36'); await sleep(1500); osa('tell application "System Events" to key code 36'); };
  const soon = (w, n = 25000) => Promise.race([w, sleep(n).then(() => "no answer")]);
  const opening = ask("FILES", "open", { title: "Choose a letter" }); await sleep(2500);
  console.log("windows:", se("get name of every window"), "| sheets:", se("get name of every sheet of window 1"), "| text:", se("get value of every static text of sheet 1 of window 1"));
  await typeIn(join(mine, "letter.txt"));
  const got = await soon(opening);
  check("a file gets picked", got?.[0]?.name === "letter.txt", text(got));
  if (got === "no answer") { osa('tell application "System Events" to key code 53'); await sleep(500); osa('tell application "System Events" to key code 53'); await soon(opening, 5000); }
  const saving = ask("FILES", "save", { name: "New.txt" }); await sleep(2500);
  console.log("save:", se("get value of every text field of sheet 1 of window 1"), se("get value of every static text of sheet 1 of window 1"));
  osa('tell application "System Events" to key code 36');
  const saved = await soon(saving, 10000);
  check("and a place to save", saved?.name === "New.txt", text(saved));
  // The page's link.
  const pos = se("get position of window 1").split(", ").map(Number); console.log("at", pos);
  osa(`tell application "System Events" to click at {${pos[0] + 700}, ${pos[1] + 240}}`); await sleep(3000);
  console.log("download:", se("get value of every text field of sheet 1 of window 1"), se("get value of every static text of sheet 1 of window 1"));
  check("a download asks where to save it", /List/.test(se("get value of every text field of sheet 1 of window 1")));
  console.log("all windows:", osa('tell application "System Events" to get name of every window of every process whose visible is true'));
  osa('tell application "System Events" to key code 36'); await sleep(2000);
  console.log("saved:", execFileSync("bash", ["-c", `find "${mine}" ~/Documents ~/Downloads ~/Desktop -name "List*" 2>/dev/null; ls "${mine}"; ls -d /private/var/folders/*/*/T/cell-download* 2>/dev/null || true`]).toString());
  // Close, and back.
  osa('tell application "System Events" to keystroke "w" using {command down}'); await sleep(1500);
  console.log("closed:", se("get name of every window"), se("get visible"));
  await icon(1); await sleep(1500);
  check("its icon brings the window back", /Cell/.test(se("get name of every window")), se("get name of every window"));
  // Nobody answers the system's question here, so this takes the whole minute.
  const t = Date.now(), shown = await soon(ask("NOTES", "show", { title: "Hello" }), 75000);
  console.log("show() says", shown, "after", Date.now() - t, "ms", (await one.ask("logs", { id: D })).filter((l) => l.source === "host").at(-1)?.text);
  console.log(execFileSync("bash", ["-c", `log show --last 100s --info --predicate 'process == "usernoted" AND eventMessage CONTAINS "dev.example.cell"' --style compact 2>/dev/null | cut -c1-220 | tail -8; ps aux | grep -i "cell" | grep -v grep | cut -c1-180`]).toString());
} catch (e) { check("it runs through", false, e.stack); } finally {
  try { console.log(execFileSync("target/debug/cell-core", ["stop"], { env: { ...process.env, CELL_DATA: one.data } }).toString()); } catch (e) { console.log(String(e)); }
  await sleep(2500); console.log("left:", execFileSync("bash", ["-c", "ps aux | grep -E 'Cell|cell-core|workerd' | grep -v grep | cut -c1-160 || true"]).toString()); p.kill();
}
finish();

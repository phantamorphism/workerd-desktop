// The same for one app by itself: in its own windows, and with no window of Cell's at all. Run it with test/ui.sh. It
// also needs dunst and libayatana-appindicator3.
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { shot, windowNamed, x } from "./driver.mjs";
import { check, core, coreEnv, esbuild, finish, sleep, temp, tree, until, workerd } from "./lib.mjs";

const mine = join(temp, "mine");
mkdirSync(mine, { recursive: true });
const dunst = spawn("dunst", [], { stdio: "ignore" }), tray = spawn("target/debug/examples/tray", [], { stdio: ["pipe", "pipe", "inherit"] });
let icons = [], log = "";
createInterface({ input: tray.stdout }).on("line", (l) => { icons = JSON.parse(l); });
const windows = (name) => { try { return x("search", "--onlyvisible", "--name", `^${name}$`).split("\n").filter(Boolean).length; } catch { return 0; } };
const inTray = (label) => icons.some((i) => i.items.some((x) => x.label === label));
const ended = (p) => { const e = { code: undefined }; p.on("exit", (code) => { e.code = code; }); return e; };
const listen = (p) => { for (const s of [p.stdout, p.stderr]) s.on("data", (d) => { log += d; }); };
let one, alone;
try {
  // Its page can't be asked here, so the log has what it heard.
  one = spawn(resolve("target/debug/shell"), [resolve("test/desk")], { env: { ...process.env, CELL_WORKERD: workerd, CELL_ESBUILD: esbuild, CELL_DATA: join(temp, "alone") }, stdio: ["ignore", "pipe", "pipe"] });
  listen(one);
  const end = ended(one);
  const w = await windowNamed("Desk", 20000);
  check("the app opens in a window of its own, with its icon", w !== null && await until(() => inTray("Quit Desk")) && icons[0].items.map((i) => i.label).join("|") === "Open Desk|-|Quick note|-|Quit Desk", JSON.stringify(icons));
  x("windowactivate", w); await sleep(500);
  shot("desk-alone");
  x("key", "ctrl+shift+n");
  check("its menu's keys work", await until(() => /heard menu new main/.test(log), 50), log.slice(-300));
  x("mousemove", "--window", w, "400", "180"); await sleep(200); x("click", "1");
  const d = await windowNamed("Desk: Save a download");
  if (d) { x("windowactivate", d); await sleep(500); x("key", "ctrl+a"); x("type", "--delay", "12", join(mine, "Own.csv")); await sleep(300); x("key", "Return"); }
  check("a download asks where to save it", await until(() => existsSync(join(mine, "Own.csv")), 50));
  x("windowactivate", await windowNamed("Desk")); await sleep(300);
  x("key", "alt+F4");
  await until(() => windows("Desk") === 0); await sleep(500);
  check("with its last window closed it goes on, in the tray", end.code === undefined && inTray("Quick note"));
  tray.stdin.write("Open Desk\n");
  check("from where it opens again", await until(() => windows("Desk") === 1));
  tray.stdin.write("Quit Desk\n");
  check("and quits", await until(() => end.code !== undefined, 80) && !tree(process.pid).some((t) => t.args.includes("workerd")), String(end.code));

  // By itself in a terminal, with its page in a browser.
  log = "";
  alone = spawn(core, ["run", resolve("test/desk")], { env: { ...coreEnv("run"), BROWSER: "true" }, stdio: ["ignore", "pipe", "pipe"] });
  listen(alone);
  const over = ended(alone);
  const url = await until(() => /http:\S+/.exec(log)?.[0]);
  const at = new URL(url);
  const { request } = await import("node:http");
  const call = (path, body, cookie) => new Promise((done) => request({ host: "127.0.0.1", port: at.port, path, method: body === undefined ? "GET" : "POST", headers: { host: at.host, ...(cookie && { cookie }) } }, (r) => { let s = ""; r.on("data", (c) => { s += c; }).on("end", () => done({ cookie: r.headers["set-cookie"]?.[0].split(";")[0], text: s })); }).end(body));
  const { cookie } = await call(at.pathname + at.search);
  const ask = async (path, ...args) => JSON.parse((await call(path, JSON.stringify(args), cookie)).text);
  check("run from a terminal, it has notifications and no dialogs or icon", (await ask("/NOTES/show", { id: "x", title: "From a terminal" })) === true && (await ask("/FILES/available")) === false && icons.length === 0);
  await sleep(300);
  execFileSync("dunstctl", ["action", "0"]);
  check("and hears of a press", await until(() => /heard notification x/.test(log), 50), log.slice(-300));
  alone.kill("SIGINT");
  check("Ctrl-C ends it", await until(() => over.code !== undefined, 80));
} catch (e) { check("the test runs through", false, e.stack + log.slice(-500)); } finally { one?.kill(); alone?.kill(); dunst.kill(); tray.kill(); }
finish();

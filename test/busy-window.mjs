// What the windows do while an app that's in the middle of something is about to stop: Cell's, and the one of an app that
// runs by itself. Run it with test/ui.sh.
import { execFileSync, spawn } from "node:child_process";
import { cpSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { launch, shot, windowNamed, x } from "./driver.mjs";
import { cell, check, corePid, coreTree, esbuild, finish, gone, sleep, temp, tree, until, workerd } from "./lib.mjs";

const B = "dev.example.busy", manager = resolve("target/debug/Cell"), dir = join(temp, "busy"), ASKS = "Busy closes when this is done";
cpSync("test/busy", dir, { recursive: true });
const json = JSON.parse(readFileSync(join(dir, "app.json")));
// Its page begins something as soon as it opens.
writeFileSync(join(dir, "app.json"), JSON.stringify({ ...json, windows: { main: { path: "/?begin" } } }));
const press = async (name, key) => { x("windowactivate", await windowNamed(name)); await sleep(300); x("key", key); };
const away = (name) => until(() => { try { x("search", "--onlyvisible", "--name", `^${name}$`); return false; } catch { return true; } }, 60);

/** An app by itself. */
async function alone() {
  const p = spawn("target/debug/shell", [dir], { env: { ...process.env, CELL_DATA: join(temp, "alone") }, stdio: ["ignore", "ignore", "pipe"] });
  p.log = "";
  p.stderr.on("data", (d) => { p.log += d; });
  p.code = new Promise((r) => p.on("exit", r));
  await windowNamed("Busy");
  await sleep(1200);
  return p;
}
let p = await alone();
/** What runs the app, and not what draws its window. */
const runs = () => tree(p.pid).filter((t) => /supervise|control-fd/.test(t.args)).map((t) => t.pid).join();
const was = runs();
let all = tree(p.pid).map((t) => t.pid);
await press("Busy", "alt+F4");
check("an app that's busy asks when its last window closes", (await windowNamed(ASKS)) !== null, p.log);
shot("busy-alone");
await press(ASKS, "Escape");
check("it can stay, and its window is back", await away(ASKS) && (await windowNamed("Busy")) !== null && p.exitCode === null && was.includes(",") && runs() === was, [was, runs()].join(" "));
await sleep(1200);
await press("Busy", "alt+F4");
await windowNamed(ASKS);
await press(ASKS, "Return");
check("or close at once", (await Promise.race([p.code, sleep(6000)])) === 0 && await gone(all), p.log);

// Cell's window.
const c = cell("data"), env = { CELL_DATA: c.data, CELL_SECRETS: "file" }, get = (path) => c.app(B).then((app) => app(path));
p = await launch(manager, [dir], env);
const notice = () => p.run(() => document.querySelector(".waiting")?.innerText.replace(/\s+/g, " ") ?? null);
/** How much room the app has, as its own page knows it. */
const inside = async () => (await c.ask("apps")) && p.run(() => document.querySelector("#stage")?.childElementCount === 0);
try {
  check("the app shows in Cell's window", await p.sees("1 running", 15000) && await p.until("inside", inside, 15000));
  await sleep(1200);
  let stops = c.ask("stop", { id: B });
  check("Cell's window says what it waits for", await p.until("says", async () => (await notice())?.includes("Writing the report")), await notice());
  await sleep(500);
  shot("busy-cell");
  await p.click("Keep it running");
  check("and can let it go on, with its page as it was", (await stops).error !== undefined && await p.until("gone", async () => (await notice()) === null) && await inside());
  await p.tab();
  await p.click("Stop");
  check("a click on Stop leaves its window alone meanwhile", await p.until("says", async () => (await notice())?.includes("Writing the report")) && (await p.run(() => window.__TAURI__.core.invoke("windows").then((w) => w["dev.example.busy"]?.length))) === 1);
  await p.click("Stop now");
  check("and then it stops", await p.until("stopped", async () => (await c.status(B)) === "stopped"));

  // The whole of it, asked for elsewhere.
  await p.click("Start");
  await until(async () => (await c.status(B)) === "running");
  await sleep(1500);
  all = coreTree(c.data).map((t) => t.pid);
  const quits = c.ask("quit");
  check("before Cell stops, its window asks, over the app", await p.until("asks", async () => (await p.run(() => document.querySelector("dialog[open]")?.innerText ?? ""))?.startsWith("Cell stops when this is done")));
  await sleep(500);
  shot("busy-cell-quit");
  await p.click("css:dialog footer .ui-main");
  check("and it all goes", (await quits) === null && await gone(all) && await away("Cell"));
  await p.leave();

  // Another copy of Cell runs the app, and this one is to take its place.
  const bin = join(temp, "bin"), tools = { CELL_WORKERD: workerd, CELL_ESBUILD: esbuild };
  cpSync("target/debug/cell-core", join(bin, "cell-core"));
  execFileSync(join(bin, "cell-core"), ["start", dir], { env: { ...process.env, ...env, ...tools } });
  await until(async () => (await c.status(B)) === "running");
  await get("/begin");
  const old = coreTree(c.data).map((t) => t.pid), started = launch(manager, [], env);
  await windowNamed("Cell runs already", 15000);
  await press("Cell runs already", "Return");
  check("who has this copy take over is told what the other one waits for", (await windowNamed("Cell waits until this is done", 10_000)) !== null);
  shot("busy-takeover");
  await press("Cell waits until this is done", "Return");
  p = await started;
  check("and can have it now", await p.sees("1 running", 15000) && await gone(old) && corePid(c.data) !== old[0]);
} catch (e) { check("nothing else went wrong", false, e.stack); } finally {
  try { execFileSync("target/debug/cell-core", ["stop", "--now"], { env: { ...process.env, ...env } }); } catch { /* it has stopped */ }
  await p.leave?.();
  finish();
}

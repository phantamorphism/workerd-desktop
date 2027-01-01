// Milestone 5: extensions in the manager, by clicking only. Run it with test/ui.sh.
import { cpSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { launch, ownWindows, shot, typeInto, windowNamed, x } from "./driver.mjs";
import { alive, check, coreTree, finish, sleep, temp } from "./lib.mjs";

const manager = resolve("target/debug/Cell");
const copy = (name) => { const dir = join(temp, name); cpSync(`examples/${name}`, dir, { recursive: true }); return dir; };
const chat = copy("chat"), tools = copy("chat-tools");
const pidOf = (id) => coreTree(join(temp, "data")).find((t) => t.args.includes("--control-fd") && t.args.includes(`/${id}/`))?.pid;
const C = "dev.example.chat", T = "dev.example.chat-tools";

let p;
try {
  p = await launch(manager, [], ownWindows(join(temp, "data")));
  await p.click("Add app"); await p.fill("dialog .pick input", chat); await p.click("Add");
  await p.sees("isn't running");
  await p.click("Start");
  const w = await windowNamed("Chat: lobby"), pid = pidOf(C);
  await sleep(700);
  await typeInto(w, "/roll 3d1");
  const stored = join(temp, "data/apps", C, "objects/web.Room");
  await p.tab("extensions");
  check("an app shows that it has no extensions", await p.sees("None yet."));

  await p.click("Install extension"); await p.fill("dialog .pick input", tools); await p.click("Add");
  check("an extension says what it adds and can reach first", await p.sees("Install Chat tools in Chat?") && await p.sees("roll, count") && await p.sees("lines from Chat"));
  shot("install");
  await p.click("Cancel");
  check("saying no leaves it out", !(await p.text()).includes("Chat tools") && pidOf(T) === undefined);
  await p.click("Install extension"); await p.fill("dialog .pick input", tools); await p.click("Add");
  await p.sees("Install Chat tools in Chat?");
  await p.click("Install");
  check("saying yes starts it", await p.sees("2 running") && await p.sees("Adds roll, count · Calls lines"));
  check("the app never restarted", alive(pid) && pidOf(C) === pid);
  await sleep(400);
  await typeInto(w, "/roll 3d1");
  await typeInto(w, "/count");
  await sleep(500);
  shot("extension");

  const row = `[data-extension="${T}"] .ui-dot`;
  process.kill(pidOf(T), "SIGKILL");
  check("a crash shows in the list", await p.until("failed", async () => p.run((s) => document.querySelector(s)?.dataset.state === "failed", row)));
  await typeInto(w, "/roll 3d1");
  check("and the app runs on", alive(pid) && pidOf(C) === pid && (await windowNamed("Chat: lobby")) === w);
  await p.click("Start Chat tools");
  check("it can be started from there", await p.until("running", async () => p.run((s) => document.querySelector(s)?.dataset.state === "running", row)));

  // Editing the parts of app.json that extensions use.
  await p.click("Add point");
  await p.fill("[data-key='x/point/point']", "theme");
  await p.fill("[data-key='x/point/command']", "verb");
  await p.until("ready", async () => p.run(() => document.querySelector(".save .ui-main")?.disabled === false));
  await p.click("Save and restart");
  const json = () => JSON.parse(readFileSync(join(chat, "app.json")));
  check("points can be edited, and bindings follow", await p.until("saved", async () => json().accepts.join() === "verb,theme") && json().workers.web.bindings.COMMANDS.extensions === "verb");
  await p.sees("2 running");

  await p.click("Details of Chat tools");
  await p.sees("Adds to");
  shot("details");
  await p.click("Remove"); await p.click("css:dialog .ui-main");
  check("removing it leaves its folder and the app", await p.until("removed", async () => !(await p.text()).includes("Chat tools")) && existsSync(join(tools, "app.json")) && await p.sees("1 running"));
  check("closing works as before", await p.quit("Cell"));
  check("what was said is on disk", existsSync(stored));
} catch (e) {
  shot("failure");
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
  await p?.quit("Cell").catch(() => {});
}
finish();

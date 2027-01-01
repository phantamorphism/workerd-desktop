// What Cell's page shows while an app that's in the middle of something is about to stop, in Chrome with no screen.
import { readFileSync } from "node:fs";
import { browse } from "./driver.mjs";
import { cell, check, finish, until } from "./lib.mjs";
import { repos } from "./repos.mjs";

const B = "dev.example.busy", { env, repo } = repos(), c = cell("page", env), one = repo("busy");
const files = { "app.json": readFileSync("test/busy/app.json", "utf8"), "src/web.js": readFileSync("test/busy/src/web.js", "utf8") };
const get = (path) => c.app(B).then((app) => app(path)), state = async (want) => until(async () => (await c.status(B)) === want);
let p;
try {
  one.put(files, "v1.0.0");
  await c.start();
  await c.ask("git_look", { job: "a", address: one.bare });
  await c.ask("git_install", { job: "a", folder: "", with: [], agreed: true });
  await c.ask("start", { id: B });
  await state("running");
  p = await browse(c.p.address);
  const notice = () => p.run(() => document.querySelector(".waiting")?.innerText.replace(/\s+/g, " ") ?? null);
  const shows = (what) => p.until(what, async () => (await notice())?.includes(what));
  const covered = () => p.run(() => document.querySelector(".waiting").getBoundingClientRect().bottom > document.querySelector("#frames iframe:not(.away)").getBoundingClientRect().top + 1);
  await p.css("#frames iframe:not(.away)");

  // Someone else stops it, and this page shows the app.
  await get("/begin");
  let stops = c.ask("stop", { id: B });
  check("above an app that's waited for, the page says what for", await shows("It stops once this is done, or at ") && await shows("Writing the report"), await notice());
  check("and the app stays in sight below that", await p.until("below", async () => !(await covered())));
  await p.picture("busy-app");
  await get("/say?what=Almost%20done");
  check("what it says now shows too", await shows("Almost done"), await notice());
  await p.click("Keep it running");
  check("someone can let it go on", (await stops).error === "It goes on, as someone chose that." && await p.until("gone", async () => (await notice()) === null) && (await c.status(B)) === "running");

  // From its settings.
  await p.tab();
  await p.click("Stop");
  check("its settings say it as well", await shows("Almost done"), await notice());
  check("where nothing can be asked twice", await p.run(() => [...document.querySelectorAll("[data-key=stop], [data-key=restart]")].every((b) => b.disabled)));
  await p.picture("busy-settings");
  await p.click("Keep it running");
  check("going on is no problem that shows", await p.until("gone", async () => (await notice()) === null) && await p.run(() => document.querySelector("#head .problem") === null));
  await p.click("Restart");
  check("a restart says that it's one", await shows("It restarts once"), await notice());
  await p.click("Stop now");
  check("and someone can have it now", await p.until("gone", async () => (await notice()) === null) && await state("running") && (await get("/stopping")) === false);

  // In a dialog that waits itself.
  one.put({ ...files, "src/web.js": files["src/web.js"].replace("Nothing to do", "Something new") }, "v1.1.0");
  await get("/begin");
  await c.ask("git_check", { id: B });
  await p.click(`css:#head [data-update="${B}"]`);
  const inside = () => p.run(() => document.querySelector("dialog[open] #waits")?.innerText.replace(/\s+/g, " ") ?? null);
  check("a new version says in its dialog what it waits for", await p.until("waits", async () => /Busy gets its new version once this is done, or at .*: Writing the report/.test(await inside())), await inside());
  await p.picture("busy-update");
  await get("/end");
  check("and goes on by itself", await p.until("closed", () => p.run(() => document.querySelector("dialog[open]") === null), 15_000) && (await c.ask("apps"))[0].at === "1.1.0");
  await state("running");

  // Everything.
  await get("/begin");
  let quits = c.ask("quit");
  const dialog = () => p.run(() => document.querySelector("dialog[open]")?.innerText.replace(/\s+/g, " ") ?? null);
  check("when all of Cell is about to stop, that's a question", await p.until("asks", async () => /^Cell stops when this is done Busy stops with Cell once this is done, or at .*: Writing the report/.test(await dialog())), await dialog());
  await p.picture("busy-quit");
  await p.click("Keep running");
  check("everything can go on", (await quits).error === "It goes on, as someone chose that." && (await c.status(B)) === "running");
  quits = c.ask("quit");
  await p.until("asks", async () => (await dialog())?.startsWith("Cell stops"));
  await get("/end");
  check("or Cell stops once that's done", (await quits) === null && await p.sees("Cell has stopped") && (await c.p.code) === 0);
} catch (e) { check("nothing else went wrong", false, e.stack); } finally { await p?.leave(); c.p.kill("SIGTERM"); await c.p.code; finish(); }

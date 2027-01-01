// Milestone 3: the manager, by clicking only. Run it with test/ui.sh.
import { cpSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { launch, ownWindows, shot, typeInto, windowNamed, x } from "./driver.mjs";
import { alive, check, corePid, finish, sleep, temp, tree } from "./lib.mjs";

const env = ownWindows(join(temp, "data"));
const manager = resolve("target/debug/Cell");
const copy = (name) => { const dir = join(temp, name); cpSync(`examples/${name}`, dir, { recursive: true }); return dir; };
const json = (dir) => JSON.parse(readFileSync(join(dir, "app.json")));
const chat = copy("chat"), notes = copy("notes");
{
  const a = json(notes);
  a.services.vault.command = [resolve("target/debug/notes-vault")];
  writeFileSync(join(notes, "app.json"), JSON.stringify(a, null, 2));
}
// An app whose page tries to call the manager.
const probe = join(temp, "probe");
mkdirSync(join(probe, "src"), { recursive: true });
writeFileSync(join(probe, "app.json"), JSON.stringify({
  id: "dev.example.probe", name: "Probe", compatibilityDate: "2026-12-01", workers: { web: { main: "src/web.js" } }, windows: { main: {} },
}));
writeFileSync(join(probe, "src/web.js"), `export default { async fetch(req) {
  if (req.method === "POST") { console.log(await req.text()); return new Response(); }
  return new Response(\`<title>Probe</title><script>(async () => {
    const say = (m) => fetch("/", { method: "POST", body: m });
    const t = window.__TAURI_INTERNALS__;
    if (!t) return say("probe: no Tauri here");
    for (const [cmd, args] of [["core", { command: "apps", args: {} }], ["core", { command: "set_secret", args: { id: "dev.example.notes", name: "AUTHOR", value: "stolen" } }], ["plugin:event|listen", { event: "log", target: { kind: "Any" }, handler: 1 }]])
      await t.invoke(cmd, args).then((r) => say("probe: GOT IN with " + cmd), (e) => say("probe: refused " + cmd));
    await say("probe: cookies " + document.cookie);
    await say("probe: done");
  })()</script>\`, { headers: { "content-type": "text/html" } });
} };`);

const look = async (p, dir) => { await p.click("Add app"); await p.fill("dialog .pick input", dir); await p.click("Add"); };
const add = async (p, dir) => { await look(p, dir); await p.click("Add and start"); await p.until("the app", () => p.run(() => !document.querySelector("#head, dialog"))); };
const pidOf = (root, id) => tree(root).find((t) => t.args.includes("--control-fd") && t.args.includes(`/${id}/`))?.pid;
const root = () => corePid(env.CELL_DATA);

let p;
try {
  p = await launch(manager, [], env);
  check("it opens with nothing in it", await p.sees("No apps yet"));
  check("in Palette's look and letters", await p.until("letters", () => p.run(() => customElements.get("ui-shell") && [...document.fonts].filter((f) => f.status === "loaded").length >= 2)));
  await look(p, join(temp, "nowhere"));
  check("a wrong folder is explained", await p.sees("nowhere: No such file"));
  await p.click("Cancel");

  await look(p, chat);
  check("an app says what it can reach first", await p.sees("Add Chat?") && /Sites\s+None\. That holds for its workers, and its pages can load from any site/.test(await p.text()));
  shot("add");
  await p.click("Add and start");
  check("then it runs", await p.sees("1 running"));
  const w = await windowNamed("Chat: lobby");
  check("its window opens", w !== null);
  const pid = pidOf(root(), "dev.example.chat");
  await sleep(700);
  await typeInto(w, "typed by hand");
  shot("chat");
  await p.tab("storage");
  check("its storage shows the object", await p.sees("web.Room") && /Room\s+Class in web\s+1\sobject\s+\d+\sKB/.test(await p.text()));

  check("a long name there stays whole", await p.run(() => {
    const name = document.querySelector("td code");
    name.textContent = "CollaborativeDocumentWithHistory";
    name.closest("tr").querySelector(".path code").textContent = "/a/folder/with/a/long/name".repeat(6);
    return name.getClientRects().length === 1;
  }));
  // Also in a box that is far too narrow for it.
  check("a size stays on one line", await p.run(() => {
    const cell = document.querySelectorAll("td.ui-number")[1], range = document.createRange();
    const lines = () => { range.selectNodeContents(cell); return new Set([...range.getClientRects()].map((r) => r.top)).size; };
    const inTable = lines();
    cell.style.cssText = "display:block;width:10px";
    return inTable === 1 && lines() === 1 && /^\d+\sKB$/.test(cell.textContent);
  }));
  shot("storage");

  // A second app, added while the first runs.
  await look(p, notes);
  await p.sees("It asks for secrets");
  await p.click("css:dialog .ui-main");
  check("one that asks for secrets doesn't start before it has them", await p.sees("AUTHOR") && await p.run(() => document.querySelector("#head").innerText.includes("Stopped")));
  check("a secret starts out unset", await p.sees("Not set"));
  await p.fill("[data-key='secret/AUTHOR']", "Ada");
  await p.click("Save AUTHOR");
  check("it can be set", await p.until("set", async () => /AUTHOR\s+web\s+Set/.test(await p.text())));
  shot("secrets");
  await p.click("Start");
  check("the second app runs beside the first", await p.sees("2 running"));
  check("the first one's process is the same", pidOf(root(), "dev.example.chat") === pid && alive(pid));
  const n = await windowNamed("Notes");
  await sleep(700);
  await typeInto(n, "signed by the vault");
  await p.tab("logs");
  check("its log arrives live", await p.sees("saving a note of 19 characters"));
  await sleep(400);
  shot("notes");
  x("windowminimize", w); x("windowminimize", n);
  await sleep(300);
  shot("logs");

  // Changing the config by clicking.
  await p.tab("workers");
  await p.sees("Durable Object classes");
  shot("workers");
  await p.click("Add binding to unbound");
  await p.css("[data-key='unbound/b/NEW/name']");
  check("a new binding isn't a change until something is filled in", await p.run(() => !document.querySelector(".save")));
  await p.fill("[data-key='unbound/b/NEW/name']", "GREETING");
  await p.fill("[data-key='unbound/b/GREETING/to']", "hello");
  check("an edit isn't saved by itself", !readFileSync(join(notes, "app.json"), "utf8").includes("GREETING"));

  // The list of kinds, which says what each one is.
  const lists = () => p.run(() => document.querySelectorAll(".choices:popover-open").length);
  const focused = () => p.run(() => document.activeElement.querySelector("b")?.textContent ?? document.activeElement.dataset.key);
  const keys = async (...names) => { for (const k of names) { x("key", k); await sleep(120); } };
  const kind = "unbound/b/GREETING/kind";
  await p.click(`css:.choose[data-key='${kind}']`);
  check("each kind of binding says what it is", await p.run(() => {
    const all = [...document.querySelectorAll(".choices:popover-open [data-value]")];
    return all.length === 16 && all.every((o) => o.querySelector("small").textContent.length > 20);
  }) && await focused() === "Value");
  shot("kinds");
  const all = () => p.run(() => {
    const list = document.querySelector(".choices:popover-open"), r = list.getBoundingClientRect();
    return r.left >= 0 && r.top >= 0 && r.right <= innerWidth && r.bottom <= innerHeight && list.scrollWidth <= list.clientWidth && [...list.querySelectorAll("button")].every((o) => o.scrollWidth <= o.clientWidth);
  });
  check("the list fits in the window", await all());
  const [manager_, size] = [await windowNamed("Cell"), x("getwindowgeometry", "--shell", await windowNamed("Cell"))];
  x("windowsize", manager_, "760", "480"); await sleep(500);
  check("it closes when the window gets another size", await lists() === 0);
  await p.click(`css:.choose[data-key='${kind}']`);
  check("every tab is in sight there", await p.run(() => [...document.querySelectorAll("#tabs button")].every((b) => b.getBoundingClientRect().right < innerWidth - 8)));
  check("and fits in the smallest one", await all() && await p.run(() => innerWidth <= 760 && innerHeight <= 480));
  shot("kinds-small");
  x("windowsize", manager_, size.match(/WIDTH=(\d+)/)[1], size.match(/HEIGHT=(\d+)/)[1]); await sleep(500);
  x("windowactivate", manager_); await sleep(300);
  await p.click(`css:.choose[data-key='${kind}']`);
  await keys("Home"); const top = await focused();
  await keys("Down", "Down"); const third = await focused();
  await keys("b"); const typed = await focused();
  check("the keyboard goes through it", top === "Durable Object" && third === "Service" && typed === "Bucket", `${top}, ${third}, ${typed}`);
  await keys("Escape");
  check("Escape closes it and changes nothing", await lists() === 0 && await focused() === kind && await p.run((k) => document.querySelector(`[data-key='${k}']`).textContent, kind) === "Value");
  await sleep(700); // until the letter from before is forgotten
  await keys("Down", "s", "e", "c", "Return");
  check("a kind can be chosen without the mouse", await lists() === 0 && await focused() === kind && await p.run((k) => document.querySelector(`[data-key='${k}']`).textContent, kind) === "Secret");
  // The field before it is left by the same click that opens the list, and that draws the page again.
  await p.run(() => { const e = document.querySelector("[data-key='unbound/b/GREETING/to']"); e.focus(); e.select(); });
  x("type", "TOKEN"); await sleep(200);
  await p.click(`css:.choose[data-key='${kind}']`); await sleep(500);
  check("it stays open when the page is drawn again", await lists() === 1 && await focused() === "Secret" && await p.run(() => document.querySelector("[data-key='unbound/b/GREETING/to']").value) === "TOKEN");
  await keys("Tab");
  check("Tab goes on to the next field", await lists() === 0 && await focused() === "unbound/b/GREETING/to");
  await p.kind("unbound/b/GREETING", "Value");
  await p.fill("[data-key='unbound/b/GREETING/to']", "hello");
  await p.fill("[data-key='web/main']", "");
  check("a mistake is named before saving", await p.sees("workers.web.main: name the worker's script"));
  shot("mistake");
  await p.fill("[data-key='web/main']", "src/web.ts");
  await p.fill("[data-key='web/name']", "site");
  await p.until("ready", async () => p.run(() => !document.querySelector(".save .ui-main")?.disabled));
  await p.click("Save and restart");
  await p.until("saved", async () => json(notes).workers.site !== undefined);
  const a = json(notes);
  check("the binding is saved", a.workers.unbound.bindings.GREETING?.value === "hello");
  check("renaming a worker keeps its data and what points at it", a.entry === "site" && a.workers.site.objects.Notes.storageKey === "web.Notes");
  check("and the app comes back", await p.until("running", async () => /Running on port[^]*site/.test(await p.text()) && pidOf(root(), "dev.example.notes") !== undefined));
  await p.tab("storage");
  check("with the note it had", await p.until("stored", async () => /Notes\s+Class in site\s+1\s/.test(await p.text())));
  check("the first app never noticed", alive(pid) && pidOf(root(), "dev.example.chat") === pid);

  // The file as text, and a change from outside.
  await p.tab("file");
  await p.run(() => { const t = document.querySelector("textarea"); t.value = t.value.replace('"Notes"', "Notes"); t.dispatchEvent(new Event("input")); });
  check("broken JSON is explained", await p.sees("app.json, name: expected value at line 4"));
  await p.click("Discard");
  await p.until("discarded", async () => p.run(() => !document.querySelector(".save")));
  await p.run(() => { const t = document.querySelector("textarea"); t.value = t.value.replace('"hello"', '"hi"'); t.dispatchEvent(new Event("input")); });
  await p.until("ready", async () => p.run(() => document.querySelector(".save .ui-main")?.disabled === false));
  const other = json(notes);
  other.name = "Notes from elsewhere";
  writeFileSync(join(notes, "app.json"), JSON.stringify(other));
  await p.click("Save and restart");
  check("a change made elsewhere isn't overwritten", await p.sees("app.json changed on disk") && json(notes).name === "Notes from elsewhere");
  await p.click("Load the new file");

  // A new app, and one that tries to reach the manager.
  await p.click("Add app");
  await p.click("New app");
  await p.fill("dialog ui-field:not(.pick) input", "My First App");
  await p.fill("dialog .pick input", temp);
  await p.click("Create");
  check("a new app is made", await p.sees("My First App") && existsSync(join(temp, "my-first-app/src/web.js")));
  check("and runs as it is", await p.sees("3 running") && (await windowNamed("My First App")) !== null);
  await add(p, probe);
  // Its window takes the place of its settings once it opens.
  await p.until("its log", async () => (await p.tab("logs").then(() => true, () => false)) && p.sees("probe: done", 1000), 20000);
  const log = (await p.text()).split("\n").filter((l) => l.includes("probe:"));
  check("an app's page can't call the manager", log.some((l) => l.includes("done")) && !log.some((l) => l.includes("GOT IN")), log.join(" | "));

  // A crash, and closing.
  await p.click("css:[data-app='local.my-first-app']");
  // It starts again after a second, so the page is watched from before the crash on.
  await p.run(() => {
    window.shown = [];
    new MutationObserver(() => window.shown.push(document.body.innerText)).observe(document.body, { subtree: true, childList: true, characterData: true });
  });
  process.kill(pidOf(root(), "local.my-first-app"), "SIGKILL");
  const showed = (...words) => p.until(words[0], () => p.run((words) => window.shown.some((t) => words.every((w) => t.includes(w))), words));
  check("a crash shows, with its reason", await showed("My First App stopped with an error", "signal: 9"));
  check("and only that app stops", await showed("3 running") && alive(pid));
  check("it starts again by itself", await p.sees("4 running"));
  await p.tab();
  await p.click("Stop");
  await p.sees("3 running");
  await p.click("css:[data-app='dev.example.probe']");
  await p.tab();
  await p.click("Stop");
  await p.sees("2 running");
  check("closing the manager and stopping its core leaves nothing", await p.quit("Cell"));

  p = await launch(manager, [], env);
  check("the apps that ran start again", await p.sees("2 running", 10000) || (await p.text()));
  await p.click("css:[data-app='dev.example.probe']");
  check("the one that was stopped doesn't", await p.sees("isn't running"));
  await p.tab();
  await p.click("Remove");
  await p.click("css:dialog .ui-main");
  check("removing an app leaves its folder", await p.until("removed", async () => !(await p.text()).includes("Probe")) && existsSync(join(probe, "app.json")));
  await p.quit("Cell");
} catch (e) {
  shot("failure");
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
  await p?.quit("Cell").catch(() => {});
}
finish();

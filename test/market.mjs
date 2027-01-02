// The marketplace: the examples and other sources, and installing from them, by clicking only. Run
// it with test/ui.sh.
import { copyFileSync, cpSync, existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { launch, shot, x, windowNamed } from "./driver.mjs";
import { check, coreTree, finish, sleep, temp } from "./lib.mjs";

const manager = resolve("target/debug/Cell"), data = join(temp, "data"), env = { CELL_DATA: data };
const B = "dev.example.boxes", C = "dev.example.chat", T = "dev.example.chat-tools", N = "dev.example.notes", F = "dev.example.files", S = "dev.example.shared-bucket", V = "dev.example.versitygw", P = "dev.example.plain-text", I = "dev.example.timer";
const running = (id) => coreTree(join(temp, "data")).some((t) => t.args.includes("--control-fd") && t.args.includes(`/${id}/`));

// A second source: an app without a picture, one that can't be read, and a copy of an example.
const mine = join(temp, "my-apps"), app = (dir, json) => { mkdirSync(join(dir, "src"), { recursive: true }); writeFileSync(join(dir, "app.json"), JSON.stringify(json)); };
app(join(mine, "clock"), { id: "local.clock", name: "Clock", description: "Says <b>what time</b> it is.", version: "1.2.0", compatibilityDate: "2026-12-01", workers: { web: { main: "src/web.js", bindings: { LOADER: { loader: true } } } }, windows: { main: {} }, public: ["/faces/"] });
writeFileSync(join(mine, "clock/src/web.js"), `export default { fetch: () => new Response("<title>Clock</title>now", { headers: { "content-type": "text/html" } }) };`);
app(join(mine, "broken"), { expo: {} });
cpSync("examples/chat", join(mine, "chat"), { recursive: true });
mkdirSync(join(temp, "empty"));

let p;
const cards = () => p.run(() => [...document.querySelectorAll("#market .ui-card")].map((c) => c.dataset.item));
const listed = () => p.run(() => [...document.querySelectorAll("#side nav button")].map((b) => b.dataset.app));
const addSource = async (dir) => { await p.click("Add source"); await p.fill("dialog .pick input", dir); await p.click("Add"); };
const has = (name) => p.until(name, () => p.run((n) => [...document.querySelectorAll("#market button")].some((b) => b.getAttribute("aria-label") === n), name));
try {
  p = await launch(manager, [], env);
  await p.click("Browse the marketplace");
  check("the examples are there from the start", await p.until("nine", async () => (await cards()).join() === [C, T, B, F, N, P, S, I, V].join()) && await p.sees("Comes with Cell"), await cards());
  check("each with its own picture", await p.until("drawn", () => p.run(() => [...document.querySelectorAll(".ui-card ui-avatar")].filter((a) => a.shadowRoot.querySelector("img")?.naturalWidth === 1024).length === 9)));
  await p.click("Extensions");
  check("extensions can be shown alone", await p.until("extensions", async () => (await cards()).join() === [T, S, V].join()));
  await p.click("Apps");
  check("and apps", await p.until("apps", async () => (await cards()).join() === [C, B, F, N, P, I].join()));
  await p.click("All");
  await p.type("[type=search]", "vault rust");
  check("search looks at what they do", (await cards()).join() === N && await p.run(() => document.activeElement.type === "search"));
  await p.type("[type=search]", " zzz");
  check("and says when there's nothing", await p.sees("Nothing matches"));
  await p.click("Marketplace");
  check("coming back starts over", await p.until("nine", async () => (await cards()).length === 9));

  // An app, from its card.
  await p.click("Install Notes");
  check("installing says what an app can reach first", await p.sees("Install Notes?") && await p.sees("notes-vault. A native program can do anything") && await p.sees("AUTHOR: its code can read it"));
  shot("market-ask");
  await p.click("Cancel");
  check("saying no leaves it out", (await listed()).length === 0);
  await p.click("Install Notes"); await p.click("css:dialog .ui-main");
  check("saying yes puts it in the list", await has("Open Notes") && (await listed()).join() === N && !running(N));
  await p.click("Open Notes");
  check("Open runs it, inside", await p.sees("1 running", 15000) && running(N) && await p.until("inside", () => p.run(() => document.querySelector("#stage")?.childElementCount === 0)), await p.run(() => document.querySelector("main").innerText));

  // An extension, from its own page, when the app that it extends isn't here yet.
  await p.click("css:[data-page=market]");
  await p.click("css:[data-item='dev.example.chat-tools'] .ui-cover");
  check("one has a page of its own", await p.sees("What it adds and can reach") && await p.sees("roll, count") && await p.sees("lines from Chat") && await p.sees("Extension for Chat"));
  check("which says that Chat comes along", await p.sees("Chat isn't installed yet, so you get both."));
  shot("market-extension");
  await p.click("Install Chat tools");
  check("installing it installs both, and starts it", await has("Manage Chat tools") && (await listed()).join() === [N, C, T].join() && await p.until("runs", async () => running(T)), await listed());
  await p.click("css:.crumb");
  await p.click("css:[data-item='dev.example.chat'] .ui-cover");
  check("an app's page lists its extensions", await p.sees("Extensions for Chat") && (await cards()).join() === T);
  shot("market-app");
  await p.click("Open Chat");
  await p.sees("3 running", 15000);
  await sleep(1200);
  x("type", "--delay", "15", "/count"); x("key", "Return");
  await sleep(900);
  shot("market-works");
  await p.tab("extensions");
  await p.click("Find one in the marketplace");
  check("an app's own page leads there", (await p.until("listed", async () => (await cards()).join() === [T, S, V].join())));
  await p.click("All");

  // Another source.
  await addSource(join(temp, "empty"));
  check("a folder without apps is refused", await p.sees("there's no app there: no app.json in it"));
  await p.click("Cancel");
  await addSource(resolve("examples"));
  check("so is one that's there already", await p.sees("that folder is a source already"));
  await p.click("Cancel");
  await addSource(mine);
  check("a source can be added", await p.until("eleven", async () => (await cards()).join() === [C, T, B, F, N, P, S, I, V, C, "local.clock"].join()) && await p.sees(mine), await cards());
  check("what can't be read there is set apart", await p.sees("1 app can't be read"));
  check("what an app says is only text", await p.sees("Says <b>what time</b> it is."));
  check("one without a picture gets a letter", await p.run(() => document.querySelector("[data-item='local.clock'] ui-avatar").shadowRoot.textContent) === "C");
  shot("market");
  await p.click("css:[data-source=my-apps] [data-item='dev.example.chat'] .ui-cover");
  check("a copy says that another one is installed", await p.sees(`The one you have installed is in ${resolve("examples/chat")}`));
  await p.click("css:.crumb");
  await p.click("Install Clock");
  check("one with a public folder says so first", await p.sees("/faces/. Whoever reaches its address can ask for what's there"));
  check("and so does one that loads code", await p.sees("It can run code that isn't in its repository"));
  shot("market-loads");
  await p.click("css:dialog .ui-main");
  check("its apps can be installed", await has("Open Clock"));

  check("closing works as before", await p.quit("Cell"));
  p = await launch(manager, [], env);
  await p.click("css:[data-page=market]");
  check("the source is still there next time", await p.until("eleven", async () => (await cards()).length === 11) && JSON.parse(readFileSync(join(data, "settings.json"))).sources[0].folder === mine);
  renameSync(mine, mine + "-gone");
  await p.click("css:[data-page=market]");
  check("a source that's gone says so, and the others work", await p.sees("This source can't be read.") && (await cards()).length === 9);
  renameSync(mine + "-gone", mine);
  await p.click("css:[data-page=market]");
  await p.click("Remove the source my-apps"); await p.click("css:dialog .ui-main");
  check("removing a source leaves its folder and what came from it", await p.until("nine", async () => (await cards()).length === 9) && existsSync(join(mine, "clock/app.json")) && (await listed()).includes("local.clock"));
  await p.click("css:[data-item='dev.example.notes'] .ui-cover");
  await p.click("Remove"); await p.click("css:dialog .ui-main");
  check("an app can be removed from its page there", await has("Install Notes") && !(await listed()).includes(N) && await p.until("stopped", async () => !running(N)));
  await p.quit("Cell");

  // Away from the repo, as npm installs it.
  mkdirSync(join(temp, "bin"));
  for (const f of ["Cell", "cell-core", "workerd", "esbuild"]) copyFileSync(resolve("target/debug", f), join(temp, "bin", f));
  p = await launch(join(temp, "bin/Cell"), [], { CELL_DATA: join(temp, "fresh") });
  await p.click("Browse the marketplace");
  check("with no source at all, it asks for one", await p.sees("No sources yet"));
  await p.click("css:#main .ui-empty button"); await p.fill("dialog .pick input", mine); await p.click("css:dialog .ui-main");
  check("and then shows it", await p.until("two", async () => (await cards()).length === 2));
  await p.quit("Cell");
} catch (e) {
  shot("failure");
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
  await p?.quit("Cell").catch(() => {});
}
finish();

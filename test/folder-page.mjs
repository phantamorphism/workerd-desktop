// Choosing a folder for an app by clicking, in Chrome: what shows before an install, the app with and without one, its
// settings, what can't be chosen, and an update that asks for more.
import { cpSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { browse } from "./driver.mjs";
import { cell, check, finish, temp, until } from "./lib.mjs";
import { app, page, repos } from "./repos.mjs";

const { env: more, repo } = repos(), P = "dev.example.plain-text", J = "dev.test.jotter";
const mine = join(temp, "mine"), notes = join(mine, "Notes"), other = join(mine, "Other"), dir = join(temp, "apps/plain-text");
for (const at of [join(notes, "2026"), other, join(temp, "backups")]) mkdirSync(at, { recursive: true });
writeFileSync(join(notes, "garden.md"), "Plant the lemon tree.\n");
writeFileSync(join(notes, "2026/january.txt"), "First of the year.\n");
writeFileSync(join(other, "list.txt"), "Milk\n");
cpSync("examples/plain-text", dir, { recursive: true });
const one = cell("one", more), jotter = repo("jotter");
const asks = (folders, extra = {}) => ({ "app.json": app(J, { name: "Jotter", folders, ...extra, workers: { web: { main: "web.js", objects: { Notes: {} }, bindings: { NOTES: { object: "Notes" }, ...Object.fromEntries(Object.keys(folders).map((f) => [f.toUpperCase(), { folder: f }])) } } } }), "web.js": page("x").replace("return Response.json(", `if (path === "/") return new Response("jotter");\n  if (path === "/info") return Response.json(await env.PAPERS?.info() ?? null);\n  return Response.json(`) });
const picked = (id) => JSON.parse(readFileSync(join(temp, "one/apps.json"))).find((a) => a.id === id)?.picked;
let p;
try {
  await one.start();
  p = await browse(one.p.address);
  const text = (q) => p.run((q) => document.querySelector(q)?.innerText.replace(/\s+/g, " ") ?? null, q);
  const has = (q, re, wait) => p.until(q, async () => re.test(await text(q) ?? ""), wait);
  const closed = () => p.until("closed", () => p.run(() => !document.querySelector("dialog")), 20000);
  const yes = () => p.click("css:dialog footer .ui-main");
  const give = async (at) => { await p.fill("dialog .pick input", at); await yes(); };
  const inApp = (t) => p.until(t, () => p.inside(() => p.text()).then((s) => s.includes(t)).catch(() => false));

  // Before it's here.
  await p.click("css:[aria-label='Add app']");
  await give(dir);
  check("adding an app from a folder says that it asks for one", await has("dialog", /Asks for a folder "The text files to open and change"\. You choose which folder, and it gets no other\. It asks to change and delete files in it too\./), await text("dialog"));
  await p.picture("folder-add");
  await yes();
  check("it runs without one, and says so itself", await closed() && await inApp("No folder yet"));
  await p.click("css:[data-page=market]");
  await p.click("css:[data-item='dev.example.plain-text'] .ui-cover");
  check("the marketplace says it too", await has("#market", /Asks for a folder/));
  await p.click(`css:[data-app="${P}"]`);
  await p.picture("folder-none");

  // Choosing.
  await p.click("Choose a folder for Plain text");
  check("the app's bar leads to a choice, which says what comes of it", await has("dialog", /It asks for one with "The text files to open and change"\. It gets all that's in the folder, and nothing outside of it\. It can reach the internet, so it could send files there\./) && await p.run(() => document.querySelector("dialog [type=checkbox]").checked), await text("dialog"));
  for (const [at, why] of [[homedir(), /your whole home folder/], ["/", /your whole home folder/], [join(temp, "one"), /Cell's own data would be/], [join(temp, "one/apps"), /Cell's own data would be|data of all apps/], [temp, /Cell's own data would be/], ["Notes", /whole path/], [join(mine, "nowhere"), /No such file/], [join(notes, "garden.md"), /isn't a folder/]]) {
    await give(at);
    check(`it can't be ${at.replace(temp, "").replace(homedir(), "~") || "what has Cell's data in it"}`, await has("dialog [role=alert]", why), await text("dialog [role=alert]"));
  }
  await p.picture("folder-refused");
  await p.fill("dialog .pick input", notes);
  await p.picture("folder-choose");
  await yes();
  check("the app has it at once, with no restart", await closed() && await inApp("garden.md") && await p.run(() => !document.querySelector("[data-key=choose-folder]")));
  await p.inside(async () => { await p.click("garden.md"); await p.until("text", () => p.run(() => document.querySelector("#text").value === "Plant the lemon tree.\n")); await p.type("#text", "And water it.\n"); await p.click("Save"); await p.sees("Saved"); });
  check("what it writes is in the file", readFileSync(join(notes, "garden.md"), "utf8").includes("And water it."));
  await p.picture("folder-app");
  check("it's kept with the app, and not in app.json", JSON.stringify(picked(P)) === JSON.stringify({ texts: { folder: notes, write: true } }) && !readFileSync(join(dir, "app.json"), "utf8").includes(temp), JSON.stringify(picked(P)));

  // Its settings.
  await p.tab("folders");
  check("the settings show it", await has("[data-chosen=texts]", new RegExp(`${notes} It can read, change and delete what's in there`)), await text("[data-chosen=texts]"));
  await p.picture("folder-settings");
  const get = await one.app(P), folder = async () => (await get("/folder")).folder;
  await p.click("css:[data-key='f/texts/allow']");
  check("it can be only to read", await has("[data-chosen=texts]", /can only read/) && (await folder()).write === false && picked(P).texts.write === undefined);
  await p.click("css:[data-key='f/texts/allow']");
  check("and changed back", await has("[data-chosen=texts]", /change and delete what's/) && (await folder()).write === true);
  await p.click("Change the folder for texts");
  await give(other);
  check("another can take its place", await has("[data-chosen=texts]", /mine\/Other/) && (await get("/folder")).entries.map((e) => e.name).join() === "list.txt");
  await one.ask("set_backup", { backup: { to: { folder: join(other) }, every: 60, days: 30 }, keys: null });
  await p.click("css:[data-tab=storage]"); await p.tab("folders");
  check("one that Cell's backups went into since is refused", await has("[data-chosen=texts] [role=alert]", /Backups of all apps/) && (await folder()).available === false, await text("[data-chosen=texts]"));
  await one.ask("set_backup", { backup: { every: 60, days: 30 }, keys: null });
  await p.click("Take away the folder for texts");
  check("it can be taken away", await has("[data-chosen=texts]", /No folder yet/) && (await folder()) === null && !picked(P) && existsSync(join(other, "list.txt")));
  await p.click("Choose the folder for texts");
  await give(join(temp, "apps"));
  check("one that apps run from asks once more", await has("dialog", /Plain text runs from in there\. Plain text could change what it does, and so run anything on this computer/), await text("dialog"));
  await p.picture("folder-programs");
  await p.click("Cancel");
  await closed();
  check("and no leaves it at none", (await folder()) === null);
  await p.click("Choose the folder for texts");
  await p.fill("dialog .pick input", join(temp, "apps")); await p.click("css:dialog [type=checkbox]"); await yes();
  check("to read only it needs no second yes", await closed() && await until(async () => (await folder())?.write === false));
  await p.click("css:[data-key='f/texts/allow']");
  check("but letting it write there later does", await has("dialog", /could change what it does/));
  await p.click("Cancel"); await closed();
  check("and no leaves it at reading", (await folder()).write === false && await p.until("box", () => p.run(() => document.querySelector("[data-key='f/texts/allow']").checked === false)));
  await p.click("Change the folder for texts");
  check("another folder is held to reading as well, unless someone says otherwise", await p.run(() => document.querySelector("dialog [type=checkbox]").checked === false));
  await p.click("Cancel"); await closed();
  await p.click("Take away the folder for texts"); await has("[data-chosen=texts]", /No folder yet/);

  // What app.json asks for.
  await p.click("Add folder");
  check("another needs to say what it's for", await p.sees("folders.folder.about: say what the app wants it for"));
  await p.fill("[data-key='f/folder/about']", "The pictures to show");
  check("and is chosen once that's saved", await has("[data-chosen=folder]", /Save first/) && await p.sees("Not saved yet"));
  await p.fill("[data-key='f/folder/name']", "pictures");
  await p.click("Save and restart");
  check("then it can be", await has("[data-chosen=pictures]", /No folder yet/, 15000) && JSON.parse(readFileSync(join(dir, "app.json"))).folders.pictures.about === "The pictures to show");
  await p.tab("workers");
  await p.click("Add binding to web");
  await p.kind("web/b/NEW", "Folder");
  check("a binding can point to it", await p.run(() => [...document.querySelector("[data-key='web/b/NEW/to']").options].map((o) => o.value).sort().join()) === "pictures,texts");
  await p.picture("folder-binding");
  await p.click("Discard");

  // From Git, and a new version that asks for more.
  jotter.put(asks({}), "v1.0.0");
  await p.click("css:[data-page=market]"); await p.click("Install from Git"); await p.fill("dialog input", jotter.bare); await p.click("Continue");
  await p.sees("Install Jotter?"); await yes();
  check("an app from Git is here", await closed() && await until(async () => (await one.status(J)) === "running"));
  const update = async (folders, tag) => { jotter.put(asks(folders), tag); await p.click("css:[data-page=market]"); await p.click("Check for updates"); await p.sees(`Update to ${tag.slice(1)}`); await p.click("css:#market .update"); };
  await update({ papers: { about: "Papers to sort" } }, "v1.1.0");
  check("a new version that asks for a folder says so", await p.sees("It asks for a folder of yours, to read: papers, \"Papers to sort\". It has none until you choose one"));
  await p.picture("folder-update");
  await p.click("Update");
  await closed();
  const info = async () => (await one.app(J))("/info");
  check("and has none until someone chooses", await until(async () => (await one.ask("apps")).find((a) => a.id === J).at === "1.1.0") && (await info()) === null);
  await one.ask("pick_folder", { id: J, name: "papers", dir: notes, write: true });
  check("what it doesn't ask for it doesn't get", (await info()).write === false && picked(J).papers.write === undefined);
  await update({ papers: { about: "Papers to sort", write: true } }, "v1.2.0");
  check("one that asks to change files says so", await p.sees("It asks to change and delete what's in the folder for papers. It still only reads there, until you allow that in its settings"));
  await p.picture("folder-update-write");
  await p.click("Update"); await closed();
  check("and only reads until someone allows it", await until(async () => (await one.ask("apps")).find((a) => a.id === J).at === "1.2.0") && (await info()).write === false);
  await p.click(`css:[data-app="${J}"]`); await p.tab("folders"); await p.click("css:[data-key='f/papers/allow']");
  check("in its settings", await until(async () => (await info()).write === true));
  await update({ papers: { about: "Papers to sort" } }, "v1.2.1");
  check("one that only reads again needs no yes", await closed() && await until(async () => (await one.ask("apps")).find((a) => a.id === J).at === "1.2.1") && await until(() => picked(J).papers.write === undefined));
  await update({ papers: { about: "Papers to sort", write: true } }, "v1.2.2");
  await p.click("Update"); await closed();
  check("and the old yes to writing doesn't come back with the next one", await until(async () => (await one.ask("apps")).find((a) => a.id === J).at === "1.2.2") && (await info()).write === false);
  await update({}, "v1.3.0");
  check("one that asks for less doesn't ask", await closed() && await until(async () => !picked(J), 100), JSON.stringify(picked(J)));
  await update({ papers: { about: "Papers to sort", write: true } }, "v1.4.0");
  await p.click("Update"); await closed();
  check("if it asks again later, someone chooses again", await until(async () => (await one.ask("apps")).find((a) => a.id === J).at === "1.4.0") && (await info()) === null);

  // It goes with the app.
  await one.ask("pick_folder", { id: P, name: "texts", dir: notes, write: true });
  await one.ask("forget", { id: P });
  await one.ask("open", { dir });
  check("an app that's removed and added again has no folder", (await (await one.app(P))("/folder")).folder === null);
  await one.ask("pick_folder", { id: P, name: "texts", dir: notes, write: false });
  await one.stop();
  await one.start();
  check("one that stays has it after a restart", await until(async () => (await one.status(P)) === "running") && (await (await one.app(P))("/folder")).folder?.name === "Notes");
} catch (e) {
  await p?.picture("failure").catch(() => {});
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
}
await p?.leave();
await one.stop();
finish();

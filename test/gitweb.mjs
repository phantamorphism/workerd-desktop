// Apps from Git by clicking, in Chrome: looking at an address, installing, and a new version.
import { existsSync } from "node:fs";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { check, coreEnv, finish, serve, temp } from "./lib.mjs";
import { app, page, repos } from "./repos.mjs";

const { env: more, repo } = repos();
const windows = (text, extra = "") => page(text, extra).replace("return Response.json(", `if (path === "/") return new Response("<h1>${text}</h1>", { headers: { "content-type": "text/html" } });\n  return Response.json(`);
const one = repo("notes-app"), many = repo("collection"), ran = join(temp, "ran");
one.put({ "app.json": app("dev.test.one", { name: "Jotter", description: "Keeps what you jot down." }), "web.js": windows("This is 1.0.0") }, "v1.0.0");
many.put({ "apps/a/app.json": app("dev.test.a", { name: "Abacus" }), "apps/a/web.js": windows("abacus"), "apps/b/app.json": app("dev.test.b", { name: "Builder", build: [`echo making; touch '${ran}'; sleep 1`, "echo made"] }), "apps/b/web.js": windows("builder") });

const c = await serve(coreEnv("data", more));
let p;
const ask = async (address) => { await p.click("Install from Git"); await p.fill("dialog input", address); await p.click("Continue"); };
const closed = () => p.until("closed", () => p.run(() => !document.querySelector("dialog")), 20000);
try {
  p = await browse(c.address);
  await p.click("Browse the marketplace");
  await ask(join(temp, "nowhere.git"));
  check("an address that leads nowhere says so, and can be put right", await p.sees("There's no such repository") && await p.run(() => document.querySelector("dialog input").value.endsWith("nowhere.git")));
  await p.picture("git-address");
  await p.fill("dialog input", one.bare); await p.click("Continue");
  check("a look shows what the app is and can reach", await p.sees("Install Jotter?") && await p.sees("Keeps what you jot down.") && await p.sees("1.0.0 ·") && await p.sees("Any site on the internet"));
  await p.picture("git-install");
  await p.click("css:dialog .ui-main");
  check("installing runs it", await closed() && await p.sees("1 running", 15000) && await p.inside(() => p.sees("This is 1.0.0")));

  await p.click("css:[aria-label='Add app']");
  await p.click("From Git");
  await p.fill("dialog .pick input", "ext::sh -c true"); await p.click("Continue");
  check("the dialog that adds an app takes an address too", await p.until("refused", () => p.run(() => !!document.querySelector("dialog [role=alert]"))));
  await p.picture("git-add");
  await p.click("Cancel");

  await p.click("css:[data-page=market]");
  check("the marketplace lists it with its version", await p.sees("From Git") && await p.sees("Up to date"));
  await ask(many.bare);
  check("a repository with several apps lets someone choose", await p.sees("Install from collection") && await p.sees("apps/b"));
  await p.click("css:[data-folder='apps/b']");
  check("what runs on this computer is shown first", await p.sees("this runs on your computer") && await p.sees("touch") && !existsSync(ran));
  await p.picture("git-build");
  await p.click("Run this and install");
  check("then what it prints", await p.sees("making") && existsSync(ran));
  await p.picture("git-building");
  check("until it's done", await closed() && await p.sees("2 running", 15000) && await p.inside(() => p.sees("builder")));

  const ahead = repo("ahead"), needs = (cell, version) => ahead.put({ "app.json": app("dev.test.ahead", { name: "Ahead", access: "local", ...(cell && { cell }) }), "web.js": windows("ahead") }, version);
  needs("99.0.0", "v2.0.0");
  await p.click("css:[data-page=market]"); await ask(ahead.bare);
  check("an app for a newer Cell says so", await p.sees("Ahead needs Cell 99.0.0 or later"));
  await p.picture("git-ahead");
  await p.click("Cancel");
  needs(null, "v1.0.0");
  await ask(ahead.bare);
  check("the newest version that runs here is offered in its place", await p.sees("This is the newest version that runs here. 2.0.0 is out, and needs Cell 99.0.0 or later."));
  await p.picture("git-older");
  await p.click("css:dialog .ui-main"); await closed();
  await p.click("css:[data-page=market]"); await p.click("Check for updates");
  check("and no update that wouldn't run", await p.sees("Newest that runs here") && await p.sees("2.0.0 is out, and needs Cell 99.0.0") && await p.run(() => !document.querySelector("[data-mine='dev.test.ahead'] .update")));
  await p.picture("git-waits");

  one.put({ "web.js": windows("This is 1.1.0") }, "v1.1.0");
  await p.click("css:[data-page=market]");
  await p.click("Check for updates");
  check("a new version shows, here and in the sidebar", await p.sees("Update to 1.1.0") && !(await p.text()).includes("May need attention") && await p.run(() => document.querySelector(".count")?.textContent === "1"));
  await p.picture("git-updates");
  await p.click("css:[data-app='dev.test.one']");
  check("and with the app", await p.until("button", () => p.run(() => !!document.querySelector("#bar .update"))));
  await p.picture("git-newer");
  await p.click("css:#bar .update");
  check("a click updates it", await closed() && await p.until("new", () => p.inside(() => p.text()).then((t) => t.includes("This is 1.1.0")).catch(() => false), 15000) && await p.run(() => !document.querySelector(".update, .count")));

  one.put({ "app.json": app("dev.test.one", { name: "Jotter", access: "local", build: ["echo ready"], workers: { web: { main: "web.js", network: "all", objects: { Papers: {} }, bindings: { NOTES: { object: "Papers" } } } } }), "web.js": windows("This is 1.2.0").replace("class Notes", "class Papers") }, "v1.2.0");
  await p.inside(() => p.run(() => fetch("/add")));
  await p.click("css:[data-page=market]"); await p.click("Check for updates"); await p.sees("Update to 1.2.0");
  await p.click("css:#market .update");
  check("one that does more asks first", await p.sees("This version does more than the one you have") && await p.sees("your local network") && await p.sees("web.Notes"));
  await p.picture("git-grown");
  await p.click("Cancel");
  check("no leaves it as it was", await p.sees("Update to 1.2.0"));

  one.put({ "app.json": app("dev.test.one", { name: "Jotter" }), "web.js": `throw new Error("not today"); ${windows("This is 2.0.0")}` }, "v2.0.0");
  await p.click("Check for updates"); await p.sees("Update to 2.0.0");
  check("one that its maker calls a large step says so", await p.sees("May need attention"));
  await p.picture("git-large");
  await p.click("css:#market .update");
  check("one that doesn't start gives way to the one before", await p.sees("2.0.0 didn't start, so 1.1.0 is back", 20000) && await p.sees("not today"));
  await p.picture("git-failed");
  await p.click("Close");
  await p.click("css:[data-app='dev.test.one']");
  check("which runs", await p.until("old", () => p.inside(() => p.text()).then((t) => t.includes("This is 1.1.0")).catch(() => false), 15000));
  await p.tab("workers");
  await p.click("Remove");
  check("removing says what goes", await p.sees("Cell deletes its copy of the repository. Its data stays."));
  await p.click("css:dialog .ui-main");
  check("and it's gone", await p.until("gone", () => p.run(() => !document.querySelector("[data-app='dev.test.one']"))) && !existsSync(join(temp, "data/git/dev.test.one")));
} catch (e) {
  await p?.picture("failure").catch(() => {});
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
}
await p?.leave();
c.kill("SIGTERM");
await c.code;
finish();

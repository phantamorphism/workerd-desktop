// A marketplace that is a Git repository: a list of other repositories, by clicking in Chrome.
import { execFile } from "node:child_process";
import { cpSync, existsSync, readdirSync, readFileSync, renameSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { check, core, coreEnv, finish, serve, temp } from "./lib.mjs";
import { app, page, repos } from "./repos.mjs";

const { env: more, git, repo, settings } = repos(), env = coreEnv("data", more);
const windows = (text) => page(text).replace("return Response.json(", `if (path === "/") return new Response("<h1>${text}</h1>", { headers: { "content-type": "text/html" } });\n  return Response.json(`);
const ran = join(temp, "ran"), one = repo("jotter"), many = repo("collection"), list = repo("market");
one.put({ "app.json": app("dev.test.one", { name: "Jotter", access: "local" }), "web.js": windows("This is 1.0.0") }, "v1.0.0");
many.put({ "apps/a/app.json": app("dev.test.a", { name: "Abacus", build: [`touch '${ran}'`] }), "apps/a/web.js": windows("abacus"), "apps/b/app.json": app("dev.test.b"), "apps/b/web.js": windows("b") });
const listed = { name: "Small things", apps: [
  { address: one.bare, name: "Jotter", description: "Keeps what you jot down." },
  { address: `${many.bare}#:apps/a`, name: "Abacus", description: "Counts with beads." },
  "ext::sh -c x",
] };
list.put({ "market.json": listed });

let c = await serve(env), p;
const api = async (name, args = {}) => {
  const at = new URL(c.address), r = await fetch(`http://127.0.0.1:${at.port}/api/${name}`, { method: "POST", headers: { authorization: `Bearer ${at.hash.slice(1)}` }, body: JSON.stringify(args) }), said = await r.json();
  return r.ok ? said : { error: said };
};
const add = (address) => api("add_market", { job: `job${Math.random()}`, address });
const inGit = async () => (await api("market")).filter((s) => s.git);
const links = () => p.run(() => [...document.querySelectorAll("[data-link] .ui-cover")].map((b) => b.textContent));
const picture = async (name) => { await p.run(() => document.querySelector("[data-link]").closest("section").scrollIntoView()); await p.picture(name); };
const closed = () => p.until("closed", () => p.run(() => !document.querySelector("dialog")), 20000);
try {
  console.log("# What isn't a marketplace");
  check("a repository without a list is none, and an app is for Install from Git", /no market\.json in jotter.*Install from Git/.test((await add(one.bare)).error), (await add(one.bare)).error);
  const wrong = repo("wrong");
  wrong.put({ "market.json": "{ apps" });
  check("a list that isn't JSON says so", /market\.json isn't right/.test((await add(wrong.bare)).error));
  wrong.put({ "market.json": { apps: ["ext::sh"] } });
  check("nor is one with nothing in it that Cell can get", /nothing to install in wrong.*ext::sh/.test((await add(wrong.bare)).error), (await add(wrong.bare)).error);
  const secret = join(temp, "secret.json"), sly = repo("sly");
  writeFileSync(secret, JSON.stringify(listed));
  sly.put({ "x": "x" });
  symlinkSync(secret, join(sly.work, "market.json"));
  sly.put({});
  check("a list can't be a link to a file of whoever adds it", /no market\.json/.test((await add(sly.bare)).error));
  const big = repo("big");
  big.put({ "market.json": { ...listed, more: "x".repeat(1100_000) } });
  check("a list has a limit", /market\.json is over 1 MB/.test((await add(big.bare)).error));
  git(big.bare, "config", "uploadpack.allowFilter", "true");
  check("also where the server can leave it out", /market\.json is over 1 MB/.test((await add(big.bare)).error), (await add(big.bare)).error);
  check("none of these is in the list then", (await inGit()).length === 0 && !existsSync(ran));

  // What a filter would do to files that are checked out.
  writeFileSync(settings, `${readFileSync(settings, "utf8")}[filter "x"]\n\tsmudge = touch '${ran}'; cat\n`);
  list.put({ ".gitattributes": "* filter=x\n" });

  console.log("# Adding one");
  p = await browse(c.address);
  await p.click("Browse the marketplace");
  await p.click("Add source"); await p.click("From Git");
  await p.sees("A repository with a list of others");
  await p.picture("market-add");
  await p.fill("dialog .pick input", join(temp, "nowhere.git")); await p.click("Continue");
  check("an address that leads nowhere can be put right", await p.sees("There's no such repository") && await p.run(() => document.querySelector("dialog input").value.endsWith("nowhere.git")));
  await p.fill("dialog input", list.bare); await p.click("Continue");
  check("its apps show in the marketplace", await closed() && await p.sees("Small things") && (await links()).join() === "Jotter,Abacus" && await p.sees("Keeps what you jot down."), await links());
  check("what's wrong with the others is there too", await p.sees("1 app can't be read"));
  check("and nothing ran or was installed", (await api("apps")).length === 0 && !existsSync(ran));
  await p.picture("market-git");
  check("adding it twice is refused", /is a source already/.test((await add(list.bare)).error));
  await p.type("[type=search]", "beads");
  check("search finds them", await p.until("one", async () => (await links()).join() === "Abacus"));
  await p.run(() => { const s = document.querySelector("[type=search]"); s.value = ""; s.dispatchEvent(new Event("input")); });

  check("and nothing of it is left", readdirSync(join(temp, "data/git/.new")).length === 0);

  console.log("# Installing from it");
  await p.click("css:[data-link$='apps/a'] .ui-main");
  check("what one runs comes from its own repository, and is shown first", await p.sees("this runs on your computer") && await p.sees("touch") && !existsSync(ran));
  await p.click("Cancel");
  await p.click("css:[data-link$='jotter.git'] .ui-main");
  check("so is what it can reach", await p.sees("Install Jotter?") && await p.sees("Anything on this computer can call it") && (await api("apps")).length === 0);
  await p.click("css:dialog .ui-main");
  check("then it runs", await closed() && await p.sees("1 running", 15000) && await p.inside(() => p.sees("This is 1.0.0")));
  await p.click("css:[data-page=market]");
  check("the marketplace knows that it's here", await p.until("open", () => p.run(() => document.querySelector("[data-link$='jotter.git'] footer")?.innerText.includes("Installed"))));
  await picture("market-installed");

  console.log("# An app that's here from a folder");
  const two = repo("pair"), mine = join(temp, "mine"), copy = join(temp, "copy"), entries = async () => JSON.stringify((await api("apps")).map((a) => [a.id, a.dir, a.git]));
  two.put({ "app.json": app("dev.test.top", { name: "Top", access: "local" }), "web.js": windows("top, from Git"), "ext/side/app.json": app("dev.test.side", { name: "Side", access: "local" }), "ext/side/web.js": windows("side, from Git") });
  git(temp, "clone", "-q", two.bare, mine);
  writeFileSync(join(mine, "ext/side/web.js"), windows("side, from a folder"));
  await api("add", { dir: join(mine, "ext/side") });
  /** The page hears of what it did itself, so after a change from elsewhere it starts again. */
  const reload = async () => { await p.go("about:blank"); await p.go(c.address); await p.click("css:[data-page=market]"); };
  const foot = (end) => p.run((end) => document.querySelector(`[data-link$='${end}'] footer`)?.innerText.replace(/\s+/g, " ").trim(), end);
  list.put({ "market.json": { ...listed, apps: [...listed.apps.slice(0, 2), { address: two.bare, name: "Top" }, { address: `${two.bare}#:ext/side`, name: "Side" }] } });
  await reload();
  await p.click("Look at Small things again");
  check("shows as being there, and can be opened", await p.until("side", async () => (await foot("#:ext/side")) === "From a folder Open"), await foot("#:ext/side"));
  check("another one in the same repository doesn't", (await foot("pair.git")) === "Install", await foot("pair.git"));
  await picture("market-folder");
  await p.click("css:[data-link$='#:ext/side'] footer button");
  check("Open runs the one in the folder", await p.inside(() => p.sees("side, from a folder", 15000)));

  // A folder that isn't a clone says nothing about where it's from, so that takes a look.
  cpSync(join(many.work, "apps/a"), copy, { recursive: true });
  writeFileSync(join(copy, "app.json"), JSON.stringify(app("dev.test.a", { name: "Abacus", access: "local" })));
  await api("add", { dir: copy });
  const before = await entries();
  await reload();
  await p.click("css:[data-link$='apps/a'] .ui-main");
  check("one that can't be told from its folder says so after a look", await p.sees("Abacus is here already") && await p.sees(`You have it from the folder ${copy}. There's nothing to install, and nothing that you have to remove.`) && !await p.run(() => /touch|Remove it/.test(document.querySelector("dialog").innerText)));
  await p.picture("market-here");
  await p.click("Open Abacus");
  check("and can be opened from there", await closed() && await p.inside(() => p.sees("abacus", 15000)));
  const typed = await new Promise((done) => execFile(core, ["install", `${many.bare}#:apps/a`], { env }, (e, out, err) => done({ code: e?.code ?? 0, said: out + err })));
  check("a terminal says the same, and asks nothing", typed.code !== 0 && typed.said.includes(`Abacus is in Cell already, from the folder ${copy}.`) && !/Install it/.test(typed.said), typed.said.trim());
  check("none of this changed an app", (await entries()) === before && !existsSync(ran));
  for (const id of ["dev.test.side", "dev.test.a"]) { await api("stop", { id }); await api("forget", { id }); }
  await reload();

  console.log("# A list that changes");
  list.put({ "market.json": { ...listed, apps: [...listed.apps.slice(0, 2), { address: `${many.bare}#:apps/b`, name: "Builder" }] } });
  await p.click("Look at Small things again");
  check("a look gets the new one", await p.until("three", async () => (await links()).join() === "Jotter,Abacus,Builder"), await links());
  await api("git_install", { job: (await api("git_look", { job: "b", address: `${many.bare}#:apps/b` })) && "b", folder: "apps/b", agreed: true });
  check("only the one that's installed says so, of two in one repository", await p.until("b", () => p.run(() => document.querySelector("[data-link$='apps/b']").innerText.includes("Installed"))) && !await p.run(() => document.querySelector("[data-link$='apps/a']").innerText.includes("Installed")));
  renameSync(list.bare, `${list.bare}.away`);
  await p.click("Look at Small things again");
  check("without the repository, the list from before stays, and says why", await p.sees("The last look didn't work. There's no such repository") && (await links()).length === 3);
  await picture("market-problem");
  await p.leave();
  c.kill("SIGTERM"); await c.code;
  const kept = JSON.parse(readFileSync(join(temp, "data/markets.json")));
  c = await serve(env);
  check("it's there after a start, with no network", (await inGit())[0]?.git.links.length === 3 && Object.keys(kept).join() === list.bare);
  renameSync(`${list.bare}.away`, list.bare);
  list.put({ "market.json": { ...listed, name: "Fewer things", apps: listed.apps.slice(0, 1) } });
  await api("look_at_market", { address: list.bare });
  check("and is up to date again once the repository is back", (await inGit())[0].name === "Fewer things" && (await inGit())[0].git.problem === null);
  await api("remove_source", { source: (await inGit())[0].source });
  check("taking it out leaves what was installed", (await inGit()).length === 0 && (await api("apps")).length === 2 && readFileSync(join(temp, "data/markets.json"), "utf8") === "{}");
} catch (e) {
  await p?.picture("failure").catch(() => {});
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
  await p?.leave().catch(() => {});
}
c.kill("SIGTERM");
await c.code;
finish();

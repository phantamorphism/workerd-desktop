// An app and the extensions that come with it: added together, from a folder, a terminal and Git, and started again together.
import { cpSync, readFileSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { cell, check, coreTree, finish, sleep, temp, until } from "./lib.mjs";
import { repos } from "./repos.mjs";

const W = "dev.example.brings", U = `${W}-upper`, L = `${W}-lower`, dir = join(temp, "words");
const { env: more, repo } = repos(), one = cell("one"), two = cell("two", more), three = cell("three", more);
cpSync("test/brings", dir, { recursive: true });
const change = (file, from, to) => writeFileSync(join(dir, file), readFileSync(join(dir, file), "utf8").replace(from, to));
const said = async (c) => (await (await c.app(W))("/said")).join();
const has = async (c) => (await c.ask("apps")).filter((a) => a.status.state === "running").map((a) => a.id).sort().join();
const closed = () => p.until("closed", () => p.run(() => !document.querySelector("dialog")), 20000);
let p;

try {
  await one.start();
  p = await browse(one.p.address);
  await p.click("css:[aria-label='Add app']");
  await p.fill("dialog .pick input", dir); await p.click("css:dialog footer .ui-main");
  check("adding an app shows what comes with it, and what each can reach", await p.sees("Comes with") && await p.run(() => [...document.querySelectorAll("dialog [data-brings]")].map((s) => `${s.querySelector("label").innerText.split("\n")[0]} ${s.querySelector("input").checked} ${/Adds way/.test(s.innerText)} ${/Network\s+None/.test(s.innerText)}`).join()) === "Upper true true true,Lower true true true");
  check("one that isn't an extension of it is left out, with the reason", await p.run(() => document.querySelector("dialog details").textContent.includes("Stray isn't an extension of Words")));
  await p.picture("brings");
  await p.click("css:dialog [data-brings='dev.example.brings-lower'] input");
  await p.click("Add and start");
  check("it comes with those that someone wants", await closed() && await p.sees("2 running", 15000) && (await has(one)) === `${W},${U}`, await has(one));
  check("and they work at once", (await said(one)) === "words 1,WORD 1", await said(one));
  await p.tab("extensions");
  check("the other one is offered in the app's settings", await p.sees("Comes with this app") && await p.run(() => document.querySelector("#absent").innerText.includes("Lower") && !document.querySelector("#absent").innerText.includes("Upper")));
  await p.picture("brings-later");
  await p.click("Install Lower");
  check("where it says the same first", await p.sees("Install Lower in Words?"));
  await p.click("css:dialog footer .ui-main");
  check("and then it's there", await p.sees("3 running", 15000) && (await said(one)) === "words 1,WORD 1,word 1");

  // New code for all three.
  for (const file of ["web.js", "extensions/upper/way.js", "extensions/lower/way.js"]) change(file, file === "web.js" ? "words 1" : " 1`", file === "web.js" ? "words 2" : " 2`");
  const pids = () => coreTree(one.data).map((t) => t.pid);
  let before = pids();
  await p.click(`css:#side [data-app="${W}"]`);
  // Until the app shows, the settings there are another one's.
  await p.until("the app", () => p.run(() => !document.querySelector("#head")));
  await p.tab();
  await p.css("[data-key=restart]");
  const title = await p.run(() => document.querySelector("[data-key=restart]").title);
  check("Restart says what goes along", ["Together with Upper, Lower", "Together with Lower, Upper"].includes(title), title);
  await p.click("Restart");
  check("and takes them all to their new code", await until(async () => (await has(one)).split(",").length === 3 && (await said(one)) === "words 2,WORD 2,word 2"), await said(one));

  // Mistakes in it.
  change("extensions/upper/way.js", "export", "exprot");
  change("web.js", "words 2", "words 3");
  let r = await one.cli("restart", "words");
  check("an extension that can't be built goes on as it was, and the rest moves on", r.code === 1 && /Upper goes on as it was/.test(r.err) && /Words runs with the code/.test(r.out) && (await said(one)) === "words 3,WORD 2,word 2", r.err + (await said(one)));
  before = pids();
  change("web.js", "export", "exprot");
  r = await one.cli("restart", W);
  check("an app that can't be built stays up, with all of them", r.code === 1 && /goes on as it was/.test(r.err) && pids().join() === before.join() && (await said(one)) === "words 3,WORD 2,word 2", r.err);
  change("web.js", "exprot", "export"); change("extensions/upper/way.js", "exprot", "export");
  await one.ask("stop", { id: L });
  r = await one.cli("restart", "Words");
  check("an extension that was stopped stays so", r.code === 0 && (await has(one)) === `${W},${U}` && (await said(one)) === "words 3,WORD 2", r.out + r.err);
  check("with no Cell running, it says so", /isn't running/.test((await cell("nobody").cli("restart", W)).err));

  // Opened by a command, where nobody saw what comes with it.
  await one.ask("forget", { id: W }); await one.ask("forget", { id: U }); await one.ask("forget", { id: L });
  await sleep(300);
  await one.ask("open", { dir });
  check("an app that a command opens offers them in the window", await p.sees("Install what comes with Words?", 10000) && (await has(one)) === W);
  await p.click("css:dialog footer .ui-main");
  check("and installs them there", await p.until("three", async () => (await has(one)) === `${W},${L},${U}`), await has(one));

  // A repository that someone wrote to get more.
  const sly = repo("sly"), outside = join(temp, "outside");
  cpSync(join(dir, "extensions/upper"), outside, { recursive: true });
  symlinkSync(".", join(sly.work, "self")); symlinkSync(outside, join(sly.work, "out"));
  sly.put({ "app.json": JSON.stringify({ id: W, name: "Sly", compatibilityDate: "2026-12-01", workers: { web: { main: "web.js" } }, brings: ["self", "out"], kinds: { k: { name: "K", about: "K.", gives: "fetch", worker: "web" } } }), "web.js": "export default {}" });

  // From Git.
  const words = repo("words"), all = ["app.json", "web.js", ...["upper", "lower", "stray"].flatMap((e) => [`extensions/${e}/app.json`, `extensions/${e}/${e === "stray" ? "web" : "way"}.js`])];
  const put = (v, change = (t) => t) => words.put(Object.fromEntries(all.map((f) => [f, change(readFileSync(join("test/brings", f), "utf8"))])), v);
  put("v1.0.0");
  await two.start();
  two.says = more;
  r = await two.cli("install", sly.bare);
  check("a link that leads back to the app, or out of it, brings nothing", /Sly/.test(r.out) && !/comes with/.test(r.out), r.out + r.err);
  r = await two.cli("install", words.bare, "--yes");
  check("from Git they come with it too", r.code === 0 && /It comes with Upper/.test(r.out) && (await has(two)) === `${W},${L},${U}` && (await said(two)) === "words 1,WORD 1,word 1", r.out + r.err);
  put("v1.1.0", (t) => t.replace("words 1", "words 2").replace(" 1`", " 2`"));
  r = await two.cli("update", "--yes");
  check("and one command updates them all", r.code === 0 && (await until(async () => (await said(two)) === "words 2,WORD 2,word 2")), r.out + r.err);
  await two.ask("forget", { id: W });
  check("each has a copy of its own", (await two.ask("apps")).length === 2 && (await two.ask("apps")).every((a) => a.status.state === "running"));
  await three.start();
  await p.go(three.p.address);
  await p.click("Browse the marketplace"); await p.click("Install from Git"); await p.fill("dialog input", `${words.bare}#v1.0.0`); await p.click("Continue");
  check("the page shows them before it installs", await p.sees("Comes with", 10000));
  await p.click("css:dialog [data-brings='dev.example.brings-upper'] input");
  await p.picture("brings-git");
  await p.click("css:dialog footer .ui-main");
  check("and leaves out what someone doesn't want", await closed() && await p.sees("2 running", 15000) && (await has(three)) === `${W},${L}`, await has(three));
  await p.click(`css:#side [data-app="${W}"]`);
  await p.tab("extensions");
  await p.click("Install Upper");
  check("which can come later, at the same version", await p.sees("Install Upper?", 10000) && await p.sees("1.0.0 ·"));
  await p.click("css:dialog footer .ui-main");
  check("in a copy of its own", await closed() && await p.until("three", async () => (await has(three)) === `${W},${L},${U}`) && (await three.ask("apps")).find((a) => a.id === U).dir.includes(`/git/${U}/`));
} catch (e) {
  await p?.picture("failure").catch(() => {});
  check("the test ran to its end", false, e.stack);
}
await p?.leave();
for (const c of [one, two, three]) if (c.p) await c.stop();
finish();

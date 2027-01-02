// Renaming a Durable Object class and deleting what an old one stored, by clicking, in Chrome.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { cell, check, finish, temp, until } from "./lib.mjs";
import { app, page } from "./repos.mjs";

const ID = "dev.test.visits", dir = join(temp, "apps/visits"), one = cell("one"), json = () => JSON.parse(readFileSync(join(dir, "app.json")));
const code = (...names) => page("x").replace(/export class Notes/, "class Base").replace("export default", `${names.map((n) => `export class ${n} extends Base {}`).join("\n")}\nexport default`);
mkdirSync(dir, { recursive: true });
writeFileSync(join(dir, "app.json"), JSON.stringify(app(ID, { name: "Visits" })));
writeFileSync(join(dir, "web.js"), code("Notes", "Book"));
let p;
try {
  await one.start(dir);
  await one.ask("start", { id: ID });
  const pid = async () => (await one.ask("apps"))[0].status.pid, add = async () => (await one.app(ID))("/add").then((r) => r.n), running = () => until(async () => (await one.status(ID)) === "running");
  await add(); await add();
  p = await browse(one.p.address);
  const text = (q) => p.run((q) => document.querySelector(q)?.innerText.replace(/\s+/g, " ") ?? null, q), has = (q, re) => p.until(q, async () => re.test(await text(q) ?? ""));
  await p.click(`css:[data-app="${ID}"]`);
  await p.tab("workers");
  await p.fill("[data-key='web/o/Notes']", "Book");
  check("the form says what a class was called", await has(".row.object:not(.head)", /Notes/));
  const before = await pid();
  await p.click("Save and restart");
  await until(() => json().workers.web.objects.Book);
  check("renaming a class that has data says so in app.json, as on Cloudflare", JSON.stringify(json().workers.web.objects.Notes) === '{"state":"renamed","renamedTo":"Book"}' && json().workers.web.bindings.NOTES.object === "Book", JSON.stringify(json().workers.web.objects));
  await until(async () => ![undefined, before].includes(await pid()));
  check("and it has its data", (await add()) === 3);
  await p.picture("classes-renamed");

  const gone = json();
  gone.workers.web.objects = { Page: {}, Book: { state: "deleted" }, Notes: undefined };
  gone.workers.web.bindings.NOTES.object = "Page";
  writeFileSync(join(dir, "app.json"), JSON.stringify(gone)); writeFileSync(join(dir, "web.js"), code("Page"));
  await one.ask("restart", { id: ID }); await running();
  await p.tab("storage");
  check("Storage shows what a deleted class stored", await has("#old-classes", /web\.Book 1 object, .* app\.json says that this class is deleted\. It's here until you delete it\./), await text("#old-classes"));
  await p.picture("classes-deleted");
  await p.click("Delete what web.Book stored");
  check("and asks before it goes", await has("dialog", /Delete what web\.Book stored\? 1 object, .* Visits can't get it back, unless there's a backup\./), await text("dialog"));
  await p.click("css:dialog footer .ui-main, dialog footer .ui-danger");
  check("then it's gone, and the app goes on", await p.until("gone", () => p.run(() => !document.querySelector("dialog") && !document.querySelector("#old-classes"))) && (await one.status(ID)) === "running");
} catch (e) { check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`); }
await p?.leave();
await one.stop();
finish();

// Milestone 10: an app that keeps files in a bucket, by clicking only. Run it with test/ui.sh.
import { copyFileSync, cpSync, existsSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { launch, shot, windowNamed, x } from "./driver.mjs";
import { check, finish, sleep, temp } from "./lib.mjs";

const manager = resolve("target/debug/Cell"), data = join(temp, "data"), env = { CELL_DATA: data };
const files = join(temp, "files"), F = "dev.example.files", picture = join(temp, "A picture.png");
cpSync("examples/files", files, { recursive: true });
copyFileSync("examples/notes/icon.png", picture);
const json = () => JSON.parse(readFileSync(join(files, "app.json")));
const stored = (what) => p.until(what, async () => { await p.tab("storage"); return new RegExp(what).test((await p.text()).replaceAll("\u00a0", " ")); });
const launched = async () => { p = await launch(manager, [], env); };

let p;
try {
  await launched();
  await p.click("Add app"); await p.fill("dialog input", files); await p.click("Add");
  await p.click("Start Files");
  check("an app with a bucket runs", await p.sees("1 running"));
  await sleep(1200);
  check("its settings show the bucket, empty", await stored("Bucket\\s+0 files\\s+0 B"));
  await p.click("Back to Files");
  await sleep(500);

  // The app's page has the keyboard. The first thing on it is the button for adding files.
  x("key", "Tab"); await sleep(200); x("key", "space");
  await sleep(1500);
  shot("files-choose");
  // The first letter opens the field for a path.
  x("key", "slash"); await sleep(500); x("type", "--delay", "15", picture.slice(1)); await sleep(300); x("key", "Return");
  await sleep(1500);
  shot("files");
  check("a file goes in", await stored("Bucket\\s+1 file\\s+8 KB"), await p.text());
  shot("files-storage");
  await p.click("Back to Files");
  await sleep(500);
  x("key", "Tab"); await sleep(200); x("key", "Return");
  check("it opens in a window of its own", (await windowNamed("A picture.png")) !== null);
  await sleep(800);
  shot("files-open");

  // The binding, in the app's settings.
  await p.tab("workers");
  check("the binding is in the form", await p.run(() => document.querySelector("[data-key='web/b/FILES/kind']").selectedOptions[0].textContent) === "Bucket");
  shot("files-binding");
  await p.fill("[data-key='web/b/FILES/to']", "My Files");
  check("a name that a bucket can't have is explained", await p.sees("workers.web.bindings.FILES: use lower-case letters"));
  await p.fill("[data-key='web/b/FILES/to']", "files");
  await p.click("Add binding to web");
  await p.choose("[data-key='web/b/NEW/kind']", "Bucket");
  await p.fill("[data-key='web/b/NEW/to']", "drafts");
  await p.until("ready", async () => p.run(() => document.querySelector(".save .main")?.disabled === false));
  await p.click("Save and restart");
  check("a second bucket can be added there", await p.until("saved", async () => json().workers.web.bindings.NEW?.bucket === "drafts") && await stored("drafts\\s+Bucket\\s+0 files") && await stored("files\\s+Bucket\\s+1 file"));

  check("closing works as before", await p.quit("Cell"));
  await launched();
  await p.sees("1 running", 15000);
  check("the file is there the next time", await stored("files\\s+Bucket\\s+1 file\\s+8 KB"));
  await p.click("Remove"); await p.click("css:dialog button.main");
  check("removing the app leaves its files", await p.sees("No apps yet") && existsSync(join(data, "apps", F, "buckets/files/objects")));
  await p.quit("Cell");
} catch (e) {
  shot("failure");
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
  await p?.quit("Cell").catch(() => {});
}
finish();

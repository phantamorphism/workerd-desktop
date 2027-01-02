// The sandbox in Cell's settings and under an app's Reach, by clicking, in Chrome.
import { chmodSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { cell, check, finish, temp, until, workerd } from "./lib.mjs";
import { app, page } from "./repos.mjs";

const ID = "dev.test.visits", dir = join(temp, "apps/visits"), script = join(temp, "workerd");
mkdirSync(dir, { recursive: true });
writeFileSync(join(dir, "app.json"), JSON.stringify(app(ID, { name: "Visits" })));
writeFileSync(join(dir, "web.js"), page("x"));
// Nothing else may start in the sandbox, so this is a system that can't do it.
writeFileSync(script, `#!/bin/sh\nexec "${workerd}" "$@"\n`);
chmodSync(script, 0o755);
const all = [cell("one"), cell("two", { CELL_WORKERD: script })];
let p;
const has = (q, re) => p.until(q, async () => re.test((await p.run((q) => document.querySelector(q)?.innerText.replace(/\s+/g, " ") ?? "", q)) ?? ""));
const state = async (c) => (await c.ask("sandbox")).state;
try {
  const [one, two] = all;
  await one.start(dir);
  p = await browse(one.p.address);
  await p.click(`css:[data-page="settings"]`);
  check("Settings says what this computer holds", await has("#sandbox-says", process.platform === "linux" ? /unless Reach shows it, from your home network/ : /keeps each app from your files/));
  await p.run(() => document.querySelector("#sandbox-says").closest("section").scrollIntoView({ block: "center" }));
  await p.picture("sandbox-settings");
  const box = `css:[data-key="set/sandbox"]`, on = () => p.run(() => document.querySelector("[data-key='set/sandbox']").checked);
  await p.click(box);
  await p.click("Cancel");
  check("switching it off asks first, and no means no", (await until(on)) === true && (await state(one)) === "on");
  await p.click(box);
  await p.picture("sandbox-asks");
  await p.click("Switch off");
  check("yes switches it off", await has("#sandbox-says", /The sandbox is switched off/) && (await state(one)) === "off");
  await p.run(() => document.querySelector("#sandbox-says").closest("section").scrollIntoView({ block: "center" }));
  await p.picture("sandbox-off");
  await p.click(box);
  check("and on takes one click", await has("#sandbox-says", /This computer/) && (await state(one)) === "on");
  await p.click(`css:[data-app="${ID}"]`);
  await p.tab("reach");
  check("Reach has it for each app", await has("#held", /If its code broke out This computer/));
  await p.picture("sandbox-reach");
  await p.leave();

  await two.start(dir);
  p = await browse(two.p.address);
  await p.click(`css:[data-app="${ID}"]`);
  await p.tab("reach");
  check("where it can't be done, Reach says so and why", await has("#held", /This computer can't hold apps in a sandbox.*workerd doesn't work in its sandbox/));
  await p.picture("sandbox-unable");
} catch (e) {
  check("the test ran to its end", false, e.stack);
}
await p?.leave();
for (const c of all) if (c.p) await c.stop();
finish();

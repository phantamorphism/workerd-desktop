// What Cell's page shows of an app's npm packages, and of code that was saved and doesn't run yet. In Chrome with no
// screen, against a registry on this computer.
import { existsSync } from "node:fs";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { cell, check, finish, temp, until } from "./lib.mjs";
import { put, registry } from "./registry.mjs";

const npm = await registry(), c = cell("page", npm.env), dir = join(temp, "greeter"), id = "dev.test.greeter";
npm.publish("inner", "1.0.0", { "index.js": `export const inner = 1;` });
npm.publish("greet", "1.0.0", { "index.js": `import "inner"; export const greet = "Hello from npm";` }, { dependencies: { inner: "1" } });
npm.publish("loud", "1.0.0", { "index.js": `export const loud = "Loud";` }, { scripts: { postinstall: `echo ran > '${join(temp, "ran")}'` } });
const web = (what, more = "") => `import { greet } from "greet";\n${more}\nexport default { fetch: () => new Response("<h1>" + ${what} + "</h1>", { headers: { "content-type": "text/html" } }) };`;
const json = (more) => ({ id, name: "Greeter", compatibilityDate: "2026-12-01", workers: { web: { main: "web.js", network: "none" } }, windows: { main: {} }, ...more });
put(dir, { "app.json": json(), "web.js": web("greet"), "package.json": { private: true, dependencies: { greet: "1" } } });

let p;
const words = (q) => p.run((q) => document.querySelector(q)?.innerText.replace(/\s+/g, " ") ?? null, q);
const shows = (q, what) => p.until(what, async () => (await words(q))?.includes(what));
const heading = () => p.inside(() => p.run(() => document.querySelector("h1")?.innerText)).catch(() => null);
try {
  await c.start();
  p = await browse(c.p.address);
  await p.click("Add app");
  await p.fill("dialog .pick input", dir);
  await p.click("Add");
  check("the dialog that adds an app says which packages it gets, and where from", await shows("dialog[open]", "greet, from registry.npmjs.org. npm puts them in"), await words("dialog[open]"));
  await p.picture("packages-add");
  check("nothing is got before that", npm.asked.length === 0);
  await p.click("Add and start");
  check("a yes gets them, and the app runs", await p.until("runs", async () => (await heading()) === "Hello from npm", 20_000) && existsSync(join(dir, "node_modules/inner")));

  // Saving.
  put(dir, { "web.js": web("'Saved'") });
  check("what's saved shows by itself", await p.until("new", async () => (await heading()) === "Saved", 15_000), await heading());
  put(dir, { "web.js": web("'Saved' +* 2") });
  check("a mistake shows above the app, which goes on", await shows("[data-stays=build]", "can't be built, so Greeter goes on as it was") && (await heading()) === "Saved", await words("#problem"));
  await p.picture("saves-mistake");
  put(dir, { "web.js": web("loud", `import { loud } from "loud";`), "package.json": { private: true, dependencies: { greet: "1", loud: "1" } } });
  check("so do packages that it needs now", await shows("[data-stays=packages]", "needs other npm packages than are here: loud"), await words("#problem"));
  await p.picture("saves-packages");
  await p.click("css:[data-key='stays/get']");
  check("a click asks", await shows("dialog[open]", "It starts again with them when they're here."), await words("dialog[open]"));
  await p.click("css:dialog[open] footer .ui-main");
  check("and then it runs with them, and the word is gone", await p.until("new", async () => (await heading()) === "Loud", 20_000) && await p.until("gone", async () => (await words("[data-stays]")) === null), await heading());
  put(dir, { "app.json": json({ access: "local" }) });
  check("more than before waits for a click", await shows("[data-stays=more]", "Anything on this computer can call it"));
  await p.click("css:[data-key='stays/restart']");
  check("which is a yes", await p.until("gone", async () => (await words("[data-stays]")) === null) && !!(await until(async () => (await c.status(id)) === "running")));

  // In its settings.
  await p.tab("workers");
  put(dir, { "app.json": json({ access: "windows" }) });
  check("its settings follow what's saved", await p.until("windows", () => p.run(() => document.querySelector("[data-key='app/access']").value === "windows"), 15_000));
  put(dir, { "web.js": web("loud +*", `import { loud } from "loud";`) });
  check("and say it too when it can't run", await shows("#head [data-stays=build]", "can't be built"));
  await p.picture("saves-settings");
  await p.click("css:[data-key='app/saves']");
  check("where someone can have it start only when they say so", await p.until("off", async () => (await c.ask("apps"))[0].by_hand === true) && await p.until("gone", async () => (await words("[data-stays]")) === null));
  await p.run(() => location.reload());
  await p.tab("workers");
  check("and that stays so", await p.run(() => document.querySelector("[data-key='app/saves']").checked === false));

  // One whose packages have scripts, with a lock file that says so.
  const noisy = join(temp, "noisy");
  put(noisy, { "app.json": { ...json(), id: "dev.test.noisy", name: "Noisy" }, "web.js": web("loud", `import { loud } from "loud";`), "package.json": { private: true, dependencies: { greet: "1", loud: "1" } } });
  const { execFile } = await import("node:child_process");
  await new Promise((r) => execFile("npm", ["install", "--package-lock-only", "--ignore-scripts"], { cwd: noisy, env: { ...process.env, ...npm.env } }, r));
  await p.click("Add app");
  await p.fill("dialog .pick input", noisy);
  await p.click("Add");
  check("install scripts are a choice of their own, and off", await shows("dialog[open]", "Also run the install scripts of loud") && await p.run(() => !document.querySelector("[data-key^='scripts/']").checked), await words("dialog[open]"));
  await p.picture("packages-scripts");
  await p.click("css:[data-key^='scripts/']");
  await p.click("Add and start");
  check("chosen, they run", await p.until("runs", async () => (await c.status("dev.test.noisy")) === "running", 20_000) && existsSync(join(temp, "ran")));
} finally {
  await p?.leave();
  await c.stop();
  npm.close();
}
finish();

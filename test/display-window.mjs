// A name and an icon that someone chose, in the desktop window. Run it with test/ui.sh. The rest is in test/display.mjs.
import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { launch, ownWindows, shot, windowNamed } from "./driver.mjs";
import { check, finish, sleep, temp } from "./lib.mjs";

const dir = join(temp, "bare"), port = 9000 + Math.floor(Math.random() * 900), env = ownWindows(join(temp, "data"));
mkdirSync(dir);
writeFileSync(join(dir, "app.json"), JSON.stringify({
  id: "dev.example.bare", name: "Bare", compatibilityDate: "2026-12-01", access: "local", port,
  workers: { web: { main: "web.js", bindings: { WINDOWS: { windows: true } } } }, windows: { main: {}, titled: { title: "Its own title" } },
}));
writeFileSync(join(dir, "web.js"), `export default { async fetch(req, env) {
  if (req.method !== "POST") return new Response("bare");
  const [method, ...args] = await req.json();
  return Response.json(await env.WINDOWS[method](...args));
} };`);
const call = async (...args) => (await fetch(`http://127.0.0.1:${port}`, { method: "POST", body: JSON.stringify(args) })).json();
const picture = join(temp, "red.svg");
writeFileSync(picture, '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#c00"/></svg>');

let p;
try {
  p = await launch(resolve("target/debug/Cell"), [], env);
  await p.click("Add app"); await p.fill("dialog .pick input", dir); await p.click("Add"); await p.click("Add and start");
  check("a window without a title has the app's name", (await windowNamed("Bare")) !== null && (await windowNamed("Its own title")) !== null);
  await p.tab("display");
  await p.fill("[data-key='display/name']", "My tool");
  check("which changes while it's open", (await windowNamed("My tool")) !== null && (await windowNamed("Bare", 300)) === null);
  check("and a window's own title stays", (await windowNamed("Its own title", 300)) !== null);
  await call("open", "another", { path: "/" });
  check("one that a worker opens has the name too", await p.until("two", async () => (await call("list")).filter((w) => w.title === "My tool").length === 2), JSON.stringify(await call("list")));
  await p.type("#display input[type=file]", picture);
  check("a picture can be chosen here", await p.sees("The picture that you chose") && await p.until("icon", () => p.run(() => document.querySelector("#display ui-avatar").shadowRoot.querySelector("img")?.naturalWidth === 512)));
  shot("display-window");
  await p.click("Use its first letter");
  await p.click("Use that");
  check("and it all goes back", (await windowNamed("Bare")) !== null && await p.until("letter", () => p.run(() => document.querySelector("#display ui-avatar").shadowRoot.textContent === "B")));
} catch (e) {
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
}
// A key that xdotool sends while the titles still change can get lost.
await sleep(1500);
check("nothing is left running", await p?.quit("Cell"));
finish();

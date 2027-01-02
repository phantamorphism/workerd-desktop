// What someone fills in for an app on this computer, and that isn't secret: from a terminal, on its page in Chrome, and for
// an app that runs by itself.
import { cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { byItself, cell, check, coreEnv, finish, temp, until } from "./lib.mjs";

const F = "dev.example.filled", dir = join(temp, "filled"), one = cell("one"), at = join(temp, "one/apps", F, "settings.json");
cpSync("test/filled", dir, { recursive: true });
const own = { LOUD: false, MOST: 20, SERVER: "https://demo.example.com" };
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
const saved = () => JSON.parse(readFileSync(at));
let p;
try {
  // By itself, with a file that someone wrote.
  const data = join(temp, "alone"), file = join(data, F, "settings.json");
  const alone = () => byItself(coreEnv("alone", { CELL_NAME: "alone" }), dir);
  check("an app has its own defaults, and no name for what has none", same(await alone(), own), JSON.stringify(await alone()));
  mkdirSync(join(data, F), { recursive: true });
  writeFileSync(file, JSON.stringify({ server: 'x", fromEnvironment = "HOST_TOKEN"),\n(name = "Y', most: "many", team: 7, other: 1 }));
  check("one that runs by itself reads the file, and what isn't of its kind doesn't count", same(await alone(), { ...own, SERVER: 'x", fromEnvironment = "HOST_TOKEN"),\n(name = "Y', TEAM: 7 }));
  writeFileSync(file, "{");
  check("a file that can't be read is said", /settings\.json: EOF/.test(await alone()));

  // In Cell, from a terminal.
  await one.start(dir);
  const now = async () => (await one.app(F))("/"), again = () => one.ask("restart", { id: F });
  let r = await one.cli("set", "songs");
  check("a terminal lists them", r.out.includes("server: https://demo.example.com (the app's own)\n    The address of your music server") && r.out.includes("team: not set") && r.out.includes("loud: off (the app's own)"), r.out + r.err);
  check("one can be filled in", (await one.cli("set", "songs", "most", "50")).code === 0 && (await one.cli("set", "songs", "loud", "on")).code === 0 && (await one.cli("set", F, "server", "http://studio.local:4533")).code === 0 && same(saved(), { loud: true, most: 50, server: "http://studio.local:4533" }));
  check("the app that runs has what it had", same(await now(), own));
  await again();
  check("and the new ones from its next start", same(await now(), { LOUD: true, MOST: 50, SERVER: "http://studio.local:4533" }), JSON.stringify(await now()));
  for (const [args, why] of [[["most", "many"], /most: many isn't a number/], [["loud", "7"], /on or off, and not 7/], [["sever", "x"], /has no setting sever. It has: loud, most, server, team/]]) {
    r = await one.cli("set", "songs", ...args);
    check(`${args.join(" ")} is refused`, r.code === 1 && why.test(r.err), r.err);
  }
  check("nor does Cell take one from elsewhere that isn't of its kind", /isn't of that kind/.test((await one.ask("fill_in", { id: F, name: "most", value: { a: 1 } })).error));
  r = await one.cli("set", "songs", "server", "--default");
  check("one can be the app's own again", r.code === 0 && same(saved(), { loud: true, most: 50 }), r.err);

  // On its page.
  p = await browse(one.p.address);
  const text = () => p.run(() => document.querySelector("#scroll").innerText.replace(/\s+/g, " "));
  const has = (re) => p.until(String(re), async () => re.test(await text()));
  await p.click(`css:[data-app="${F}"]`);
  await p.tab("filled");
  check("an app's settings have a page for them", await has(/The address of your music server/) && await p.run(() => document.querySelector("[data-key='v/most']").value === "50" && document.querySelector("[data-key='v/loud']").checked), await text());
  check("which says what's the app's own, and what isn't there", await has(/The app's own is 20\./) && await has(/Not filled in, so the app doesn't have it\./));
  await p.picture("filled");
  await p.fill("[data-key='v/team']", "12");
  await p.click("Save team");
  check("one is filled in there", await until(() => saved().team === 12, 30));
  await p.click("css:[data-key='v/loud']");
  check("a switch counts at once", await until(() => saved().loud === false, 30));
  await p.click("Take away what most has here");
  check("and one goes back", await until(() => !("most" in saved()), 30) && await p.until("20", () => p.run(() => document.querySelector("[data-key='v/most']").value === "20")));
  await again();
  check("the app has all of that", same(await now(), { LOUD: false, MOST: 20, SERVER: own.SERVER, TEAM: 12 }), JSON.stringify(await now()));
  // What app.json says.
  await p.click("Add setting");
  await p.fill("[data-key='st/setting/about']", "How long to wait");
  await p.choose("[data-key='st/setting/kind']", "number");
  await p.fill("[data-key='st/setting/default']", "1.5");
  await p.fill("[data-key='st/setting/name']", "wait");
  check("before it's saved there's nothing to fill in", await has(/Save first, and then fill it in\./));
  await p.click("Save and restart");
  check("one can be added to app.json", await until(() => same(JSON.parse(readFileSync(join(dir, "app.json"))).settings.wait, { about: "How long to wait", default: 1.5 }), 50), readFileSync(join(dir, "app.json"), "utf8"));
  check("and filled in then", await p.until("wait", () => p.run(() => document.querySelector("[data-key='v/wait']")?.value === "1.5")));
} catch (e) {
  check("the test ran to its end", false, e.stack);
}
await p?.leave();
if (one.p) await one.stop();
finish();

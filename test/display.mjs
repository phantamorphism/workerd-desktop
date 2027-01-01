// How apps show in Cell: names, icons and groups that someone chose, kept apart from app.json. In Chrome, with no
// screen. test/display-window.mjs has what only the desktop window does.
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { check, core, coreEnv, finish, serve, temp } from "./lib.mjs";

const env = coreEnv("data"), ids = { chat: "dev.example.chat", tools: "dev.example.chat-tools", files: "dev.example.files", bare: "dev.example.bare" };
const say = (...args) => { const r = spawnSync(core, args, { env, encoding: "utf8" }); return r.stdout + r.stderr; };
const copy = (name) => { const dir = join(temp, name); cpSync(`examples/${name}`, dir, { recursive: true }); return dir; };
const git = (dir, ...args) => execFileSync("git", ["-C", dir, "-c", "user.name=a", "-c", "user.email=a@example.com", ...args]).toString();

// One with neither an icon nor a title for its window.
const bare = join(temp, "bare");
mkdirSync(bare);
writeFileSync(join(bare, "app.json"), JSON.stringify({ id: ids.bare, name: "Bare", compatibilityDate: "2026-12-01", workers: { web: { main: "web.js" } }, windows: { main: {}, more: { path: "/more", open: false } } }));
writeFileSync(join(bare, "web.js"), "export default { fetch: () => new Response('bare') };");

const files = copy("files");
git(files, "init", "-q"); git(files, "add", "."); git(files, "commit", "-qm", "as it came");
const picture = join(temp, "wide.svg"), text = join(temp, "no-picture.png");
writeFileSync(picture, '<svg xmlns="http://www.w3.org/2000/svg" width="400" height="200"><rect width="400" height="200" fill="#c00"/></svg>');
writeFileSync(text, "not a picture");

let p, s;
const side = () => p.run(() => [...document.querySelectorAll("#side nav li")].map((li) => li.className === "group" ? `[${li.textContent}]` : li.querySelector(".ui-item-text").textContent));
const sides = async (...want) => { let got; const ok = await p.until("side", async () => JSON.stringify(got = await side()) === JSON.stringify(want)); return [ok, got.join(" ")]; };
const show = async (id) => {
  await p.click(`css:#side [data-app="${id}"]`);
  await p.until("the app", () => p.run((id) => !document.querySelector("#head") && document.querySelector("[data-setup]")?.dataset.setup === id, id));
  await p.tab("display");
};
/** The picture that an app has in the sidebar, as the page draws it: its source, its size and a few of its colors. */
const icon = (id) => p.run((id) => {
  const face = document.querySelector(`#side [data-app="${id}"] ui-avatar`).shadowRoot, img = face.querySelector("img");
  if (!img) return { letter: face.textContent };
  const c = Object.assign(document.createElement("canvas"), { width: img.naturalWidth, height: img.naturalHeight }), on = c.getContext("2d");
  on.drawImage(img, 0, 0);
  const at = (x, y) => [...on.getImageData(c.width * x, c.height * y, 1, 1).data].join();
  return { size: `${c.width}x${c.height}`, middle: at(.5, .5), top: at(.5, .1) };
}, id);
const listed = () => JSON.parse(readFileSync(join(temp, "data/apps.json")));
const give = async (file) => p.type("#display input[type=file]", file);

try {
  s = await serve(env, bare, copy("chat"), copy("chat-tools"), files);
  p = await browse(s.address);
  check("apps show as app.json says", ...await sides("Bare", "Chat", "Chat tools", "Files"));
  const before = { files: await icon(ids.files), bare: await icon(ids.bare) };
  check("with the icon it names, or a first letter", before.files.size && before.bare.letter === "B", JSON.stringify(before));

  // A name.
  await show(ids.files);
  check("the tab says where the icon is from", await p.sees("From app.json: icon.png"));
  // The group is typed right after it, while the name is being saved.
  await p.run(() => document.querySelector("[data-key='display/name']").select());
  await p.type("[data-key='display/name']", "  Holiday   photos \ue004Pic");
  check("a name shows at once", ...await sides("Bare", "Chat", "Chat tools", "Holiday photos"));
  check("at the top too, and the tab says what it's instead of", (await p.run(() => document.querySelector("#head h1").textContent)) === "Holiday photos" && await p.sees("app.json says Files."));
  await p.type("[data-key='display/group']", "tures");
  check("what's typed meanwhile in the next field stays", (await p.run(() => document.querySelector("[data-key='display/group']").value)) === "Pictures");
  await p.fill("[data-key='display/group']", "");
  check("nothing waits to be saved", await p.run(() => !document.querySelector(".save")));
  check("a terminal knows it by that name", say("status").includes(`Holiday photos (${ids.files})`));
  await p.picture("display-tab");

  // An icon.
  await give(text);
  check("a file that's no picture is refused, by name", await p.sees("Cell can't read no-picture.png as a picture"));
  check("and changes nothing", JSON.stringify(await icon(ids.files)) === JSON.stringify(before.files));
  await give(picture);
  await p.sees("The picture that you chose");
  const mine = await icon(ids.files);
  check("a picture becomes a square icon, whole and not stretched", mine.size === "512x512" && mine.middle === "204,0,0,255" && mine.top === "0,0,0,0", JSON.stringify(mine));
  check("the problem from before is gone", await p.run(() => !document.querySelector("#head .problem")));
  check("none of it is in the app's folder", git(files, "status", "--porcelain") === "", git(files, "status", "--porcelain"));

  // Groups.
  await p.fill("[data-key='display/group']", "Pictures");
  check("a group has its name over its apps, after those without one", ...await sides("Bare", "Chat", "Chat tools", "[Pictures]", "Holiday photos"));
  await show(ids.chat);
  check("a group that's there can be chosen", (await p.run(() => [...document.querySelectorAll("#groups option")].map((o) => o.value).join())) === "Pictures");
  await p.fill("[data-key='display/group']", "Friends");
  check("groups go by name, and an extension goes with its app", ...await sides("Bare", "[Friends]", "Chat", "Chat tools", "[Pictures]", "Holiday photos"));
  // The field is the last thing on the page, so leaving it with Tab left the page too.
  await p.click("css:#head h1");
  await p.fill("[data-key='display/group']", "Pictures");
  check("apps of one group are together", ...await sides("Bare", "[Pictures]", "Chat", "Chat tools", "Holiday photos"));
  await show(ids.tools);
  check("an extension says why it has no group of its own", await p.run(() => document.querySelector("[data-key='display/group']").disabled) && await p.sees("It shows under Chat"));
  await p.picture("groups");
  await p.click("Fold the sidebar");
  await p.until("folded", () => p.run(() => document.querySelector("#side").offsetWidth < 80));
  const line = await p.run(() => { const g = document.querySelector("#side .group"), b = g.getBoundingClientRect(), t = g.querySelector("h2").getBoundingClientRect(); return { title: g.title, high: b.height, text: t.width, wide: document.querySelector("#side nav").scrollWidth <= document.querySelector("#side nav").clientWidth }; });
  check("folded, a line stands for the name, which shows on it", line.title === "Pictures" && line.high > 8 && line.text <= 1 && line.wide, JSON.stringify(line));
  await p.picture("groups-folded");
  await p.click("Open the sidebar");

  // What a window without a title is called.
  await show(ids.bare);
  await p.fill("[data-key='display/name']", "Plain");
  await sides("Plain", "[Pictures]", "Chat", "Chat tools", "Holiday photos");
  await p.click("css:#side [data-app='dev.example.bare']");
  check("its windows go by the name too", await p.until("Plain", async () => (await p.run(() => [...document.querySelectorAll(".strip button")].map((b) => b.textContent.trim()).join())) === "Plain,Plain"));
  check("and its letter is the new one", (await icon(ids.bare)).letter === "P");

  // Kept, and apart from app.json.
  await show(ids.files);
  await p.tab("workers");
  await p.fill("[data-key='app/name']", "Albums");
  await p.click("css:.save .ui-main");
  await p.until("saved", () => p.run(() => !document.querySelector(".save")));
  await p.tab("display");
  check("a new name in app.json doesn't take the place of the chosen one", (await side()).includes("Holiday photos") && await p.sees("app.json says Albums."));
  const entry = listed().find((e) => e.id === ids.files);
  check("Cell's list has it all", entry.name === "Holiday photos" && entry.display.insteadOf === "Albums" && entry.display.group === "Pictures" && existsSync(join(temp, `data/icons/${ids.files}.png`)), JSON.stringify(entry.display));
  say("stop");
  await s.code;
  s = await serve(env);
  await p.go("about:blank");
  await p.go(s.address);
  check("it's as it was after Cell starts again", ...await sides("Plain", "[Pictures]", "Chat", "Chat tools", "Holiday photos"));
  check("with the icon", JSON.stringify(await icon(ids.files)) === JSON.stringify(mine));

  // Back to what the app says.
  await show(ids.files);
  await p.click("Use the app's own icon");
  check("the app's own icon comes back", await p.sees("From app.json: icon.png") && JSON.stringify(await icon(ids.files)) === JSON.stringify(before.files) && !existsSync(join(temp, `data/icons/${ids.files}.png`)));
  await p.click("Use that");
  check("and its name", ...await sides("Plain", "[Pictures]", "Chat", "Chat tools", "Albums"));
  await p.fill("[data-key='display/group']", "");
  await show(ids.bare);
  await p.fill("[data-key='display/name']", "");
  check("an empty field does that too", ...await sides("Bare", "Albums", "[Pictures]", "Chat", "Chat tools"));
  check("then the list says nothing more about it", listed().filter((e) => e.display).map((e) => e.id).join() === ids.chat, JSON.stringify(listed().map((e) => e.display)));

  // A name edited by hand, and an app that leaves.
  writeFileSync(join(bare, "app.json"), readFileSync(join(bare, "app.json"), "utf8").replace('"Bare"', '"By hand"'));
  await give(picture);
  await p.sees("The picture that you chose");
  check("a name that someone edits in the file shows", ...await sides("By hand", "Albums", "[Pictures]", "Chat", "Chat tools"));
  const kept = join(temp, `data/icons/${ids.bare}.png`), had = existsSync(kept);
  await p.click("Remove");
  await p.click("css:dialog .ui-main");
  await p.until("gone", () => p.run((id) => !document.querySelector(`[data-app="${id}"]`), ids.bare));
  check("an app that leaves takes its chosen icon along", had && !existsSync(kept));
} catch (e) {
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
} finally {
  await p?.leave();
  say("stop");
  await s?.code;
}
finish();

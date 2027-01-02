// What an app uses of the desktop, as its workers see it: notifications, file dialogs, menus and an icon in the tray.
// The desktop here only notes what it's asked. test/desk.mjs has the real one.
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, finish, host, sleep, temp } from "./lib.mjs";

const D = "dev.example.desk", mine = join(temp, "mine");
mkdirSync(mine, { recursive: true });
const h = await host(join(temp, "native"));
let w;
const ask = (binding, call, ...args) => w.json(`/${binding}/${call}`, args);
const heard = () => h.ask("heard");
const press = (what) => h.ask(`press ${D} ${JSON.stringify(what)}`);
/** What pressed() got, once it's as many as this. */
const pressed = async (n) => { for (let i = 0; ; i++) { const all = await w.json("/heard", []); if (all.length >= n || i > 40) return all; await sleep(50); } };
const text = JSON.stringify;

try {
  const started = await h.start("test/desk");
  check("an app with menus, a tray and the three bindings starts", started.status?.state === "running", started.error);
  w = await h.window(D);

  // Notifications.
  check("a notification shows", (await ask("NOTES", "show", { id: "tea", title: "Tea is ready", body: "4 minutes", buttons: [{ id: "more", label: "1 more minute" }], path: "/side", window: "side", data: { cup: 2 } })) === true);
  let [it] = await heard();
  check("whoever shows it gets all of it, with the app's icon", it.app === D && it.icon.endsWith("test/desk/icon.png") && it.show.title === "Tea is ready" && it.show.buttons[0].label === "1 more minute" && it.show.data.cup === 2, text(it));
  check("a button reaches pressed(), with what the app put in", !(await press({ on: "notification", id: "tea", button: "more" })).error && text(await pressed(1)) === text([{ on: "notification", id: "tea", button: "more", data: { cup: 2 }, waits: "function" }]), text(await pressed(1)));
  check("and brings no window", !(await heard()).some((x) => "come" in x));
  check("one that's pressed is over", /is over/.test((await press({ on: "notification", id: "tea" })).error));
  await ask("NOTES", "show", { id: "two", title: "Two", window: "side" });
  await press({ on: "notification", id: "two" });
  await pressed(2);
  const did = await heard();
  check("pressing the thing itself brings the window that it names", did.some((x) => x.come === "side"), text(did));
  await ask("NOTES", "show", { id: "three", title: "Three" });
  await press({ on: "notification", id: "three", button: "nope" }).then((r) => check("a button that it doesn't have is refused", /no such button/.test(r.error), text(r)));
  await press({ on: "notification", id: "three" });
  await pressed(3);
  check("without a name it's the window that opens with the app", (await heard()).some((x) => x.come === "main"));
  check("an app takes one back", (await ask("NOTES", "show", { id: "x", title: "X" })) && (await ask("NOTES", "remove", "x")) === true && (await ask("NOTES", "remove", "x")) === false && (await heard()).some((x) => x.remove === "x"));
  check("one with a mistake says what it is", /title/.test((await ask("NOTES", "show", { body: "x" })).threw) && /title in one line/.test((await ask("NOTES", "show", { title: "a\nb" })).threw) && /unknown field/.test((await ask("NOTES", "show", { title: "a", colour: "red" })).threw));
  await h.ask("deaf on");
  check("where nobody could see it, show() says so and the log says why", (await ask("NOTES", "show", { title: "Anyone?" })) === false && (await h.ask(`logs ${D}`)).some((l) => l.text.includes("didn't show: nobody is there")));
  await h.ask("deaf off");
  let last;
  for (let i = 0; i < 20; i++) last = await ask("NOTES", "show", { title: `${i}` });
  check("an app in a loop is held back", /20 notifications in a minute/.test(last.threw), text(last));
  await heard();

  // Menus and the tray.
  await w.json("/clear", []);
  let menus = (await h.ask("menus"))[D];
  check("its menus and its icon are as app.json says", menus.menu.length === 2 && menus.menu[0].items[1] === "-" && menus.tray.items[0].id === "quick" && menus.tray.icon.endsWith("test/desk/icon.png") && menus.tray.opens === true, text(menus));
  await press({ on: "menu", id: "new", window: "main" });
  await press({ on: "tray", id: "quick" });
  const all = await pressed(2);
  check("a choice in either reaches pressed()", all.some((p) => p.on === "menu" && p.id === "new" && p.window === "main") && all.some((p) => p.on === "tray" && p.id === "quick"), text(all));
  check("one that can't be chosen doesn't", /any more/.test((await press({ on: "menu", id: "off" })).error) && /any more/.test((await press({ on: "tray", id: "new" })).error) && /any more/.test((await press({ on: "menu", id: "gone" })).error));
  await press({ on: "menu", id: "deep" });
  await pressed(3); await sleep(100);
  check("what goes wrong in pressed() is in the log", (await h.ask(`logs ${D}`)).some((l) => /pressed a menu, and web didn't take it: Error: too deep/.test(l.text)), text((await h.ask(`logs ${D}`)).slice(-2)));
  check("the app changes them while it runs", (await ask("MENUS", "setMenu", [{ label: "Only", items: [{ id: "one", label: "One", checked: true }] }])) === true && (await ask("MENUS", "setTray", { title: "3:12", items: [] })) === true);
  menus = (await h.ask("menus"))[D];
  check("and then they are like that", menus.menu[0].label === "Only" && menus.menu[0].items[0].checked === true && menus.tray.title === "3:12" && !(await press({ on: "menu", id: "one" })).error && /any more/.test((await press({ on: "menu", id: "new" })).error), text(menus));
  check("a mistake says where", /menu\[0\]\.items\[0\]\.key/.test((await ask("MENUS", "setMenu", [{ label: "A", items: [{ id: "a", label: "A", key: "E" }] }])).threw));
  await ask("MENUS", "setMenu", null); await ask("MENUS", "setTray", null);
  menus = (await h.ask("menus"))[D];
  check("nothing in their place brings back app.json's menus, and takes the icon away", menus.menu.length === 2 && menus.tray === null, text(menus));

  // File dialogs.
  check("a worker can tell that there are no dialogs here", (await ask("FILES", "available")) === false && text(await ask("FILES", "open", {})) === "[]" && (await ask("FILES", "save", { name: "a.txt" })) === null);
  writeFileSync(join(mine, "a.txt"), "inside"); writeFileSync(join(mine, "secret.txt"), "outside");
  await h.ask(`picks ${text([join(mine, "a.txt")])}`); await heard();
  const [a] = await ask("FILES", "open", { title: "Pick one", types: [{ name: "Text", extensions: ["txt"] }], multiple: true });
  check("it gets the one that someone picked, by name, and not where it is", a.name === "a.txt" && /^[0-9a-f]{32}$/.test(a.id) && !text(a).includes(temp) && (await ask("FILES", "available")) === true, text(a));
  check("the dialog gets what it asked for", (await heard()).some((x) => x.ask?.title === "Pick one" && x.ask.types[0].extensions[0] === "txt" && x.ask.multiple && !x.ask.save));
  const file = (id, call, more = {}) => w.get(`/file/${call}?id=${id}`, more);
  check("it reads that", (await (await file(a.id, "read")).text()) === "inside" && (await (await file(a.id, "stat")).json()).size === 6);
  const part = await file(a.id, "read", { headers: { range: "bytes=2-3" } });
  check("and a part of it", part.status === 206 && (await part.text()) === "si");
  check("one that was opened can't be written", /was opened to read/.test((await (await file(a.id, "write", { method: "POST", body: "x" })).json()).threw) && readFileSync(join(mine, "a.txt"), "utf8") === "inside");
  // The host looks at the file by itself, whatever a call to it says.
  check("an id that nobody picked leads nowhere", /nobody picked/.test((await (await file("../secret.txt", "stat")).json()).threw) && /nobody picked/.test((await (await file("0".repeat(32), "stat")).json()).threw));
  await h.ask(`picks ${text([join(mine, "b.txt")])}`);
  const b = await ask("FILES", "save", { name: "b.txt" });
  check("it saves where someone says", (await (await file(b.id, "write", { method: "POST", body: "saved" })).json()).size === 5 && readFileSync(join(mine, "b.txt"), "utf8") === "saved", text(b));
  check("and again, with no new dialog", (await (await file(b.id, "write", { method: "POST", body: "once more" })).json()).size === 9 && readFileSync(join(mine, "b.txt"), "utf8") === "once more" && readdirSync(mine).sort().join() === "a.txt,b.txt,secret.txt");
  unlinkSync(join(mine, "b.txt"));
  check("a file that's gone is null", (await (await file(b.id, "stat")).json()) === null && (await (await file(b.id, "read")).json()) === null);
  symlinkSync(join(mine, "secret.txt"), join(mine, "b.txt"));
  const through = [await (await file(b.id, "read")).text(), await (await file(b.id, "write", { method: "POST", body: "x" })).text()];
  check("a link that takes its place isn't followed", through.every((t) => /is a link/.test(t)) && readFileSync(join(mine, "secret.txt"), "utf8") === "outside", through.join("|"));
  const two = await Promise.all([ask("FILES", "open", {}), ask("FILES", "open", {})]);
  check("an app shows one dialog at a time", two.filter((r) => /shows a dialog already/.test(r.threw)).length === 1 && Array.isArray(await ask("FILES", "open", {})), text(two));
  check("a name with a way in it is refused", /not a path/.test((await ask("FILES", "save", { name: "../x" })).threw) && /without a dot/.test((await ask("FILES", "open", { types: [{ name: "T", extensions: ["*"] }] })).threw));

  // Afterwards.
  await ask("MENUS", "setTray", { title: "x" });
  await h.ask(`stop ${D}`);
  check("what it had goes when it stops", !(await h.ask("menus"))[D] && (await heard()).some((x) => "remove" in x) && /isn't running/.test((await press({ on: "tray", id: "quick" })).error));
  await h.start("test/desk");
  w = await h.window(D);
  check("a file from before isn't there after a new start", /nobody picked/.test((await (await file(a.id, "stat")).json()).threw) && (await h.ask("menus"))[D].tray.title === null);

  // An app that asks for none of it.
  const bare = join(temp, "bare");
  cpSync("test/desk", bare, { recursive: true });
  const config = JSON.parse(readFileSync(join(bare, "app.json"), "utf8"));
  delete config.menu; delete config.tray; config.id = "dev.example.bare";
  config.workers.web.bindings = { HEARD: { object: "Heard" }, MENUS: { menus: true } };
  writeFileSync(join(bare, "app.json"), text(config));
  const r = await h.start(bare);
  w = await h.window("dev.example.bare");
  check("an app without a tray in app.json can't put one there", r.status?.state === "running" && /has no \\?"tray\\?" in its app.json/.test(text(await ask("MENUS", "setTray", { items: [] }))), text(r));
  rmSync(mine, { recursive: true });
} finally { await h.quit(); }
finish();

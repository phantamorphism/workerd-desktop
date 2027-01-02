// The same in a browser, where Cell runs on a computer with no desktop: an app's menus are in the bar, its notifications
// are on the page, and its files come and go through the browser. Needs chromedriver.
import { join, resolve } from "node:path";
import { browse } from "./driver.mjs";
import { cell, check, finish, temp, until } from "./lib.mjs";

const D = "dev.example.desk", T = "dev.example.timer", text = JSON.stringify;
const one = cell("one", { DBUS_SESSION_BUS_ADDRESS: "", DISPLAY: "", WAYLAND_DISPLAY: "", XDG_RUNTIME_DIR: temp });
let p;
try {
  await one.start(resolve("test/desk"));
  const app = await one.app(D), ask = (binding, call, ...args) => app(`/${binding}/${call}`, { method: "POST", body: text(args) });
  const heard = (test) => until(async () => (await app("/heard")).some(test), 50);
  check("with nobody there, show() says that nobody could see it", (await ask("NOTES", "show", { title: "Anyone?" })) === false && /nothing shows notifications/.test((await one.ask("logs", { id: D })).at(-1).text), (await one.ask("logs", { id: D })).at(-1)?.text);
  p = await browse(one.p.address);
  await p.css("#bar [data-menu='0']");

  // Menus.
  await p.click("File");
  await p.picture("desk-page-menu");
  check("an app's menus are in the bar", await p.run(() => [...document.querySelectorAll("ui-menu:popover-open button")].map((b) => `${b.textContent}${b.disabled ? " off" : ""}`).join("|")) === "New note|Not now off");
  await p.click("New note");
  check("and a choice reaches the app", await heard((h) => h.on === "menu" && h.id === "new"));
  await p.click("Note"); await p.click("Pin");
  check("a change of them shows", await p.until("one", () => p.run(() => document.querySelectorAll("#bar [data-menu]").length === 2)) && await heard((h) => h.id === "pin"), await p.run(() => document.querySelector("#bar").innerText));
  await p.click("Quick menu of Desk"); await p.click("Quick note");
  check("what its icon's menu has is there too", await heard((h) => h.on === "tray" && h.id === "quick"));

  // Notifications.
  const toast = (t) => p.until(t, () => p.run((t) => [...document.querySelectorAll(".ui-toast")].some((x) => x.innerText.replace(/\s+/g, " ").includes(t)), t));
  check("a notification shows on the page, with the app's name", (await ask("NOTES", "show", { id: "a", title: "Tea is ready", body: "Four minutes", buttons: [{ id: "more", label: "One more" }] })) === true && await toast("Desk: Tea is ready. Four minutes"));
  await p.picture("desk-page-notice");
  await p.click("One more");
  check("its button reaches the app", await heard((h) => h.on === "notification" && h.id === "a" && h.button === "more"));
  await ask("NOTES", "show", { id: "b", title: "Gone soon" }); await toast("Gone soon");
  await ask("NOTES", "remove", "b");
  check("the app takes one away", await p.until("gone", () => p.run(() => !document.querySelector(".ui-toast"))));
  await p.click("css:[data-page=settings]");
  await ask("NOTES", "show", { id: "c", title: "Look here" }); await toast("Look here");
  await p.click("Show");
  check("pressing one goes to the app", await p.until("there", () => p.run((d) => document.querySelector(`[data-app="${d}"]`).getAttribute("aria-current") === "true", D)) && await heard((h) => h.id === "c" && !h.button));

  // Before an install, with the example.
  await p.click("css:[data-page=market]");
  await p.click(`css:[data-item='${T}'] .ui-cover`);
  await p.css("#market .hero");
  const says = await p.run(() => document.querySelector("#market").innerText.replace(/\s+/g, " "));
  check("the marketplace says what an app shows and asks for", /Shows you Notifications and an icon in the menu bar or tray\. You can turn that off/.test(says) && /Files Only those that you pick when it asks/.test(says) && /Menus Its own/.test(says), says.slice(0, 600));
  await p.picture("desk-page-install");
  await p.click("Install Timer");
  await p.click("Open Timer");
  check("the example runs", await p.until("timer", () => p.inside(() => p.sees("25 minutes", 200)).catch(() => false), 20000));
  const timer = await one.app(T), post = (path, body) => one.ask("window_url", { id: T, path: "/" }).then(async (u) => { const r = await fetch(u, { redirect: "manual" }); return fetch(new URL(u).origin + path, { method: "POST", body, headers: { cookie: r.headers.get("set-cookie").split(";")[0] } }); });
  await p.inside(() => p.click("5 minutes"));
  check("its menu follows what it does", await until(async () => { const m = (await one.ask("menus"))[T]; return m.menu[0].items.find((i) => i.id === "stop").enabled !== false && m.tray.title === "5 min"; }) && (await timer("/state")).now?.minutes === 5, text((await one.ask("menus"))[T]));
  await p.picture("desk-page-timer");
  await p.click("css:#bar [data-menu='0']"); await p.click("css:ui-menu:popover-open button:nth-of-type(3)");
  check("and a choice there stops it", await until(async () => (await timer("/state")).now === null));
  check("without dialogs its page downloads the list", text(await (await post("/save")).json()) === '{"download":"/Timers.csv"}');
  check("minutes that make no sense are refused", (await post("/start", "-1")).status === 400);

  // Its settings.
  await p.tab("workers");
  await p.click("css:.choose[data-key='web/b/DIALOGS/kind']");
  const kinds = await p.run(() => document.querySelector(".choices:popover-open")?.textContent ?? "");
  check("the list of kinds says what each of them is", ["Notifications", "File dialogs", "Menus"].every((k) => kinds.includes(k)), kinds.slice(0, 1500));
} catch (e) { check("the test runs through", false, e.stack); } finally { await p?.leave(); await one.stop(); }
finish();

// A running app, inside the manager. The app's page is a webview of its own that lies over #stage,
// so nothing drawn there can be seen while it shows, and a dialog has to send it away.
import { $, button, h, invoke } from "./dom.js";

/** Each app's open windows, as the manager last said. */
let open = {};
/** The window of each app that was last looked at. */
const chosen = new Map();

export const load = async () => { open = await invoke("windows"); };
export const windowsOf = (id) => open[id] ?? [];
export const choose = (id, name) => { chosen.set(id, name); };

/** Every window that can be shown: the ones in app.json, and those that the app opened itself. */
export function known(id, app) {
  const all = Object.entries(app?.windows ?? {}).map(([name, w]) => ({ name, title: w.title || app.name, opens: w.open !== false }));
  for (const w of windowsOf(id)) {
    const same = all.find((x) => x.name === w.name);
    same ? Object.assign(same, w) : all.push({ ...w });
  }
  return all;
}

/** The window to show: the one chosen, or else what the app opened with. */
export function selected(id, app) {
  const all = known(id, app);
  return all.find((w) => w.name === chosen.get(id)) ?? all.find((w) => w.place === "inside") ?? all.find((w) => w.place) ?? all.find((w) => w.opens) ?? all[0];
}

/** What stands in the app's place when there's no page to see. */
function notice(app, w, { start, act }) {
  const { state } = app.status, id = app.id;
  const say = (title, text, ...buttons) => h("div", { class: "empty" }, h("h2", {}, title), text && h("p", { class: "dim" }, text), h("div", {}, buttons));
  if (state === "starting") return say(`${app.name} is starting`);
  if (state === "stopping") return say(`${app.name} is stopping`);
  if (state !== "running") return say(state === "failed" ? `${app.name} stopped with an error` : `${app.name} isn't running`, null, button("Start", () => start(id), { class: "main", "aria-label": `Start ${app.name}` }));
  if (!w) return say(`${app.name} has no window`, app.extends ? "It runs, and adds to the app that it extends." : "It runs. Add a window to it under Windows.");
  if (w.place === "own") {
    return say(`${w.title} is in its own window`, null,
      button("Show that window", () => act(id, () => invoke("open_window", { id, name: w.name }))),
      button("Bring it back here", () => act(id, () => invoke("place_window", { id, name: w.name, place: "inside" }))));
  }
  return w.place ? null : say(`${w.title} isn't open`, null, button("Open it", () => act(id, () => invoke("open_window", { id, name: w.name })), { class: "main" }));
}

/** The App tab. `then` draws the page again. */
export function draw(app, doc, does) {
  const id = app.id, w = selected(id, doc.app), all = known(id, doc.app);
  const strip = app.status.state === "running" && all.length > 1 && h("div", { class: "strip", role: "tablist", "aria-label": "Windows" },
    all.map((x) => h("button", { type: "button", role: "tab", "aria-selected": x.name === w.name, "data-window": x.name, class: x.place ? null : "closed", onclick: () => { choose(id, x.name); does.render(true); } },
      x.title, x.place === "own" && h("span", { class: "out", title: "In its own window" }))));
  return h("div", { class: "body fill", id: "app" }, strip, h("div", { id: "stage" }, notice(app, w, does)));
}

let last = "", focus = false;
/** The next time an app shows, it gets the keyboard. */
export const wantFocus = () => { focus = true; };

/** Tells the manager which window lies over the stage and where that is. */
export function sync(app, doc) {
  const at = $("stage")?.getBoundingClientRect();
  const w = at && app?.status.state === "running" && !$("dialog").open ? selected(app.id, doc?.app) : null;
  const which = w?.place === "inside" ? [app.id, w.name] : null;
  const margins = at ? { left: at.left, top: at.top, right: innerWidth - at.right, bottom: innerHeight - at.bottom } : { left: 0, top: 0, right: 0, bottom: 0 };
  // The page's size too: with it the title bar can come or go, and that moves the app.
  const next = JSON.stringify([which, which && [margins, innerWidth, innerHeight]]);
  if (next === last && !(which && focus)) return;
  last = next;
  invoke("show_window", { which, margins, focus: Boolean(which && focus) }).catch(() => { last = ""; });
  if (which) focus = false;
}

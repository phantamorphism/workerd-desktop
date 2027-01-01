// A running app, inside the manager. The app's page lies over #stage, so nothing drawn there can be seen
// while it shows. In a browser it's a frame. In the desktop window it's a webview of its own, and that
// covers dialogs too: a dialog has to send it away, and a picture of it takes its place meanwhile.
import { $, button, desktop, glyph, h, invoke } from "./dom.js";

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
function notice(app, w, { start, act, settings, render }) {
  const { state } = app.status, id = app.id;
  const say = (title, text, ...buttons) => h("div", { class: "empty" }, h("h2", {}, title), text && h("p", { class: "dim" }, text), h("div", {}, buttons));
  if (state === "starting") return say(`${app.name} is starting`);
  if (state === "stopping") return say(`${app.name} is stopping`);
  if (state !== "running") return say(state === "failed" ? `${app.name} stopped with an error` : `${app.name} isn't running`, app.status.again ? "It starts again by itself in a moment. Its log says what happened." : null, button(app.status.again ? "Start now" : "Start", () => start(id), { class: "main", "aria-label": `Start ${app.name}` }));
  if (!w && app.kinds.length) return say(`${app.name} has no window`, `It runs, and adds to what you can choose under Add binding: ${app.kinds.map((k) => k.name).join(", ")}.`);
  if (!w) return app.extends ? say(`${app.name} has no window`, "It runs, and adds to the app that it extends.")
    : say(`${app.name} has no window`, "It runs. Its settings are where you can add one.", button("Add a window", () => settings("windows")));
  if (w.place === "own") {
    return say(`${w.title} is in its own window`, null,
      button("Show that window", () => act(id, () => invoke("open_window", { id, name: w.name }))),
      button("Bring back inside", async () => { await act(id, () => invoke("place_window", { id, name: w.name, place: "inside" })); render(); }));
  }
  return w.place ? null : say(`${w.title} isn't open`, null, button("Open it", () => act(id, () => invoke("open_window", { id, name: w.name })), { class: "main" }));
}

/** An app's windows, to choose from. Nothing when there is only one. */
export function strip(app, doc, does) {
  const id = app.id, w = selected(id, doc.app), all = known(id, doc.app);
  return app.status.state === "running" && all.length > 1 && h("div", { class: "strip", role: "tablist", "aria-label": "Windows" },
    all.map((x) => h("button", { type: "button", role: "tab", "aria-selected": x.name === w.name, "data-window": x.name, class: x.place ? null : "closed", onclick: () => { choose(id, x.name); does.render(true); } },
      x.title, x.place === "own" && h("i", { class: "icon out", title: "In its own window" }))));
}

/** Moves the window that shows out of the manager. */
export function out(app, doc, { act }) {
  const id = app.id, w = app.status.state === "running" && selected(id, doc.app);
  return w?.place === "inside" && glyph("out", desktop ? "Open in new window" : "Open in new tab", () => act(id, () => invoke("place_window", { id, name: w.name, place: "own" })));
}

/** A picture of the window that a dialog sent away, and whose it is. */
let picture = null;

/** The app itself, or what stands in its place. */
export function draw(app, doc, does) {
  const w = selected(app.id, doc.app), instead = notice(app, w, does);
  return h("div", { id: "stage" }, instead ?? (picture?.of === `${app.id}/${w.name}` && picture.img));
}

let last = "", focus = false;
/** The next time an app shows, it gets the keyboard. */
export const wantFocus = () => { focus = true; };

/** What a window shows now, as large as it is there. */
async function take([id, name], { width, height }) {
  const img = h("img", { alt: "", src: URL.createObjectURL(new Blob([await invoke("picture", { id, name })])), style: `width:${width}px;height:${height}px` });
  await img.decode();
  return { of: `${id}/${name}`, img };
}

function put(next) {
  if (picture) URL.revokeObjectURL(picture.img.src);
  picture?.img.remove();
  picture = next;
  if (next) $("stage")?.append(next.img);
}

/** Tells the manager which window lies over the stage and where that is. */
export async function sync(app, doc) {
  const at = $("stage")?.getBoundingClientRect();
  const w = at && app?.status.state === "running" ? selected(app.id, doc?.app) : null;
  const inside = w?.place === "inside" ? [app.id, w.name] : null, which = desktop && $("dialog").open ? null : inside;
  const margins = at ? { left: at.left, top: at.top, right: innerWidth - at.right, bottom: innerHeight - at.bottom } : { left: 0, top: 0, right: 0, bottom: 0 };
  // The page's size too: with it the title bar can come or go, and that moves the app.
  const next = JSON.stringify([which, which && [margins, innerWidth, innerHeight]]);
  if (!inside) put(null);
  if (next === last && !(which && focus)) return;
  const now = focus && which !== null;
  last = next;
  if (which) focus = false;
  if (inside && !which) {
    // Without a picture in time, the dialog matters more.
    const taken = await Promise.race([take(inside, at).catch(console.warn), new Promise((done) => setTimeout(done, 400))]);
    // The dialog may have closed meanwhile.
    if (last !== next) return;
    if (taken) put(taken);
  }
  try { await invoke("show_window", { which, margins, focus: now }); } catch { last = ""; }
  if (which && last === next) put(null);
}

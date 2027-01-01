// What Cell waits for before it stops an app: what the app is in the middle of, or its containers that finish. Whoever
// sees it can stop the app now, or let it go on.
import { ask, button, dialog, h, icon, invoke } from "./dom.js";

/** What a wait ends with when someone chose that the app goes on. That's no problem to show. */
export const KEPT = "It goes on, as someone chose that.";

let all = [];
export const load = async () => { all = await invoke("waiting").catch(() => []); };
export const of = (id) => all.find((w) => w.id === id);

const THEN = { stop: "stops", restart: "restarts", update: "gets its new version", restore: "gets its data back", move: "stops while the data moves", remove: "is removed", quit: "stops with Cell" };
const end = (w, stops) => invoke(stops ? "stop_now" : "keep_running", { id: w?.id });

/** What's waited for. With a `name` it's among others. */
function says(w, when, name) {
  const at = when(w.until);
  if (!w.work.length) return `${name ? `${name}'s` : "Its"} containers finish what they're doing first, until ${at} at the latest.`;
  return [`${name ?? "It"} ${THEN[w.for]} once this is done, or at ${at}: `, h("b", {}, w.work.map((one) => one.what).join(", "))];
}
const buttons = (w) => [button("Stop now", () => end(w, true), { "data-key": "stop-now" }), w.keeps && button("Keep it running", () => end(w, false), { "data-key": "keep-running" })];
const line = (w, when, name) => h("div", { class: "ui-notice ui-is-wait trouble waiting", role: "status", "data-waits": w.id }, icon("history"), h("span", { class: "ui-grow" }, says(w, when, name)), h("span", { class: "ui-row" }, buttons(w)));

/** Above an app that's waited for. */
export const notice = (id, when) => of(id) && line(of(id), when);

let asked = null;
/** In the dialog that's open, if what it does waits. What stops every app gets a dialog of its own. */
export function show(when) {
  const at = dialog(), every = all.filter((w) => ["quit", "move"].includes(w.for)), list = () => h("div", { class: "ui-stack", id: "waits" }, all.map((w) => h("p", {}, says(w, when, w.name))));
  const old = document.getElementById("waits");
  if (at && at !== asked) {
    const now = all.length > 0 && h("div", { class: "ui-stack", id: "waits" }, all.map((w) => line(w, when, w.name)));
    if (old) old.replaceWith(now || "");
    else if (now) { const foot = at.querySelector("footer"); foot ? foot.before(now) : (at.querySelector("form") ?? at).append(now); }
    return;
  }
  if (asked) {
    if (every.length) return old?.replaceWith(list());
    const gone = asked;
    asked = null;
    return gone.close();
  }
  if (!every.length) return;
  const keeps = every.some((w) => w.keeps);
  let stops = false;
  ask({
    title: every[0].for === "quit" ? "Cell stops when this is done" : "The data moves when this is done", more: [list()],
    yes: "Stop now", no: keeps ? "Keep running" : "Wait",
    run: () => { stops = true; return end(null, true); },
  }).then(() => {
    // Closed by someone, and not since it's over or stops now.
    if (asked && !stops && keeps && all.some((w) => w.keeps)) end(null, false);
    asked = null;
  });
  asked = dialog();
}

// Which apps can use the microphone. Cell asks about each one when its page first wants to listen.
import { ask, closeDialog, desktop, dialog, h, invoke, oneOf } from "./dom.js";

/** The apps inside the window that wait for an answer, by id. */
let waiting = [];
/** The one that's being asked about. */
let asked = null;

export async function load() {
  if (!desktop) return;
  waiting = await invoke("who_asks");
  // It stopped, or someone answered elsewhere.
  if (asked && !waiting.includes(asked)) { asked = null; closeDialog(); }
}

/** Asks about the app that someone looks at, if it waits. One that's out of sight waits until it's looked at. */
export function offer(app) {
  if (asked || !waiting.includes(app.id) || dialog()) return;
  asked = app.id;
  let yes = false;
  ask({
    title: `Let ${app.name} use the microphone?`, say: "It can then listen whenever it runs, until you change that in its settings, under Reach. Other apps still have to ask.",
    yes: "Allow", no: "Don't allow", run: () => { yes = true; },
  });
  // Someone may be typing in the app when this comes up, so Enter isn't a yes.
  const el = dialog();
  el.querySelector("footer .ui-button:not(.ui-main)").focus();
  el.addEventListener("close", async () => {
    // Nobody waits for it any more.
    if (asked !== app.id) return;
    asked = null;
    waiting = waiting.filter((id) => id !== app.id);
    await invoke("answer_microphone", { id: app.id, allow: yes }).catch(console.error);
  }, { once: true });
}

/** What someone said, in the app's settings. */
export const draw = (app, set) => h("section", { id: "microphone" }, h("h3", {}, "Microphone"),
  oneOf("Microphone", [["ask", "Ask me"], ["yes", "Allow"], ["no", "Don't allow"]], app.microphone == null ? "ask" : app.microphone ? "yes" : "no", (to) => set(to === "ask" ? null : to === "yes")),
  h("p", { class: "hint" }, desktop
    ? "For its own pages alone, and never the camera. If you change this, they load again. On a Mac, macOS also asks once, for all of Cell."
    : "For its own pages alone, and never the camera. If you change this, they load again. Here in a browser Cell can't tell that an app wants to listen, so until you allow it here it can't. Your browser then asks too."));

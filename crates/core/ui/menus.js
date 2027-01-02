// What stands in for the desktop in a browser: the apps' own menus as buttons in the bar, and notifications where the
// computer that Cell runs on shows none. In the desktop window, the system shows both.
import { h, icon, invoke } from "./dom.js";
import { toast } from "./palette/palette.js";

/** What each app that runs has in its menus and its tray, by its id. */
let all = {};
export const load = async () => { all = await invoke("menus"); };

const tell = (id, press) => invoke("press", { id, press }).catch((e) => toast(String(e), { tone: "bad" }));

/** A menu in a menu stands under its name, since there's no room for one beside it. */
function rows(items, press) {
  return items.flatMap((x) => x === "-" ? h("hr")
    : x.items ? h("div", { role: "group", "aria-label": x.label }, h("small", { class: "ui-label" }, x.label), rows(x.items, press))
      : h("button", { type: "button", disabled: x.enabled === false, "aria-checked": x.checked ?? null, onclick: () => press(x.id) }, x.label));
}

const menu = (id, label, name, items, press, face = [label, icon("down")]) => {
  const at = `menu-${id}-${name}`.replace(/[^\w-]/g, "_");
  return [h("button", { type: "button", class: "ui-button ui-plain", id: at, "data-key": at, "data-menu": name, "aria-label": label }, face), h("ui-menu", { for: at }, rows(items, press))];
};

/** In the bar of an app that has any. */
export function buttons(app) {
  const has = app.status.state === "running" && all[app.id];
  if (!has) return null;
  const of = (on) => (id) => tell(app.id, { on, id });
  // Two can have the same name.
  return [has.menu.map((m, i) => menu(app.id, m.label, String(i), m.items, of("menu"))),
    has.tray?.items.length > 0 && menu(app.id, `Quick menu of ${app.name}`, "tray", has.tray.items, of("tray"), [has.tray.title || "Quick", icon("down")])];
}

/** The ones that show here, by the app and their own id. */
const shown = new Map();
export function over([app, id]) {
  const key = `${app}/${id}`;
  shown.get(key)?.();
  shown.delete(key);
}

/** Nothing else here shows this one. `show` goes to the app. The browser asks nobody by itself whether it may show one
 * of its own, so this does that only where someone has allowed it before. */
export function notice({ app, name, id, title, body, buttons }, show) {
  over([app, id]);
  const press = (button) => { over([app, id]); tell(app, { on: "notification", id, ...(button && { button }) }); if (!button) show(); };
  const key = `${app}/${id}`;
  if (document.hidden && globalThis.Notification?.permission === "granted") {
    const it = new Notification(title, { body: [name, body].filter(Boolean).join("\n"), tag: key });
    it.onclick = () => { focus(); press(); };
    shown.set(key, () => it.close());
    return;
  }
  const first = buttons[0];
  const text = `${name}: ${title}${body ? `. ${body}` : ""}`;
  // A toast has room for one thing to press.
  shown.set(key, toast(text, { time: 20_000, action: first ? { label: first.label, run: () => press(first.id) } : { label: "Show", run: () => press() } }));
}

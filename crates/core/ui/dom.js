// What every part of the page draws with: Palette's pieces, as this page uses them.

import { ask as question, defineIcons, h, icon } from "./palette/palette.js";
import * as byWindow from "./desktop.js";
import * as byWeb from "./web.js";

export { h, icon };
defineIcons({
  shop: "M4.7 11.3V20h14.6v-8.7M5.1 4h13.8l2.2 4.8a2.9 2.9 0 0 1-4.5 1.5 3.2 3.2 0 0 1-4.6 0 3.2 3.2 0 0 1-4.6 0A2.9 2.9 0 0 1 2.9 8.8zM9.6 20v-4.3h4.8V20",
  globe: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM3.3 9.3h17.4M3.3 14.7h17.4M12 3c-5 5.4-5 12.6 0 18M12 3c5 5.4 5 12.6 0 18",
  gear: "M10.1 5.5l.3-2.6h3.2l.3 2.6 1.4.6 2-1.6 2.2 2.2-1.6 2 .6 1.4 2.6.3v3.2l-2.6.3-.6 1.4 1.6 2-2.2 2.2-2-1.6-1.4.6-.3 2.6h-3.2l-.3-2.6-1.4-.6-2 1.6-2.2-2.2 1.6-2-.6-1.4-2.6-.3v-3.2l2.6-.3.6-1.4-1.6-2 2.2-2.2 2 1.6zM12 15.1a3.1 3.1 0 1 0 0-6.2 3.1 3.1 0 0 0 0 6.2z",
});

/** Whether this is the desktop window, and not a page in a browser. */
export const desktop = "__TAURI__" in window;
/** `invoke` runs a command and gives back its answer, and `listen` hears what happens. */
export const { invoke, listen } = (desktop ? byWindow : byWeb).connect();
export const $ = (id) => document.getElementById(id);

const named = (...names) => names.filter(Boolean).join(" ");
export const button = (label, onclick, { class: more, ...props } = {}) => h("button", { type: "button", class: named("ui-button", more), onclick, ...props }, label);
/** A button with only a drawing on it. Its name shows when the mouse rests there. In the desktop window
 * the system shows it, since a running app lies over everything that the page can draw. */
export const glyph = (drawing, label, onclick, { class: more, ...props } = {}) => button(icon(drawing), onclick, { class: named("ui-plain ui-only", more), "aria-label": label, [desktop ? "title" : "data-ui-tip"]: label, ...props });
/** A button that leads to a page of another site, in someone's own browser. */
export const away = (label, url, { class: more, ...props } = {}) => h("a", { class: named("ui-button", more), href: url, target: "_blank", rel: "noopener noreferrer", onclick: (e) => { if (desktop) { e.preventDefault(); invoke("visit", { url }); } }, ...props }, label, icon("out"));
export const field = (label, control, hint) => h("ui-field", {}, h("label", {}, label), control, hint && h("small", {}, hint));
export const check = (key, label, checked, set, { hint, ...props } = {}) => h("label", { class: "ui-check" }, h("input", { type: "checkbox", "data-key": key, checked, onchange: (e) => set(e.target.checked), ...props }), h("span", {}, label, hint && h("small", {}, hint)));
/** One of a few, all in sight. `all` is pairs of a value and its name. */
export const oneOf = (label, all, now, set) => h("fieldset", { class: "ui-segmented", "aria-label": label }, all.map(([value, name]) =>
  h("label", { "data-value": value }, h("input", { type: "radio", name: label, "data-key": `${label}/${value}`, checked: value === now, onchange: () => set(value) }), name)));
export const code = (...what) => h("code", { class: "ui-mono" }, what);
/** Names with values. What isn't there leaves no row. */
export const facts = (...rows) => h("dl", { class: "ui-facts" }, rows.filter(Boolean).map(([name, value, props]) => [h("dt", {}, name), h("dd", props, value)]));
export const problem = (text) => text && h("div", { class: "ui-notice ui-is-bad problem", role: "alert" }, icon("warn"), h("span", { class: "ui-grow" }, text));
/** In place of something that isn't there. */
export const empty = (title, text, ...more) => h("div", { class: "ui-empty" }, h("h2", { class: "ui-head" }, title), text && h("p", {}, text), more);
/** Across the top of every page: where this is, and what can be done. Where there's no room for the side, its first button brings that. */
export const bar = (...what) => h("header", { id: "bar", class: "ui-bar" }, glyph("side", "Show the apps", null, { "data-ui-fold": "" }), what);
/** The way back to what this is a part of. */
export const crumb = (name, go, props) => [button(name, go, { class: "ui-plain crumb", ...props }), icon("right")];
export const title = (text) => h("h2", { class: "ui-title" }, text);

/** The space doesn't break, so that a number and its unit stay on one line. */
/** The size of a download, as its makers say it: in thousands, and with nothing behind the point that doesn't help. */
export const large = (n) => n < 999.5e3 ? `${Math.max(1, Math.round(n / 1e3))}\u00a0KB` : n < 999.5e6 ? `${Math.round(n / 1e6)}\u00a0MB` : `${(n / 1e9).toFixed(1)}\u00a0GB`;
export const bytes = (n) => n < 1024 ? `${n}\u00a0B` : n < 1048576 ? `${Math.round(n / 1024)}\u00a0KB` : n < 1073741824 ? `${(n / 1048576).toFixed(1)}\u00a0MB` : `${(n / 1073741824).toFixed(1)}\u00a0GB`;

// --- Dialogs ---

export const dialog = () => document.querySelector("dialog[open]");
export const closeDialog = () => dialog()?.close();

/** Asks, and runs `then` after a yes. Without `yes` it only says something. What `run` throws shows in the dialog, which stays. */
export async function ask({ title, say, more = [], yes = null, no = "Cancel", danger, run, then }) {
  if (await question({ title, text: say, body: more, yes, no, danger, run })) await then?.();
}

/** Asks for a folder, by its path on the computer that Cell runs on. `top` goes under the title, and `extra` above the folder. `run` gets it, and what it throws shows in the dialog. `then` runs after it closes. */
export async function folderForm({ title, top, say, label, action, extra, appFile = () => false, run, then }) {
  const dir = h("input", { class: "ui-input ui-mono", required: true, autofocus: true, spellcheck: "false", autocomplete: "off", placeholder: appFile() ? "/path/to/app.json" : "/path/to/folder" });
  const browse = desktop && button("Browse", async () => { dir.value = (await invoke("pick", { appFile: appFile() })) ?? dir.value; });
  const where = h("ui-field", { class: "pick" }, h("label", {}, label), dir, browse);
  let result;
  if (await question({ title, text: say, body: [top, extra, where], yes: action, run: async () => { result = await run(dir.value.trim()); } })) await then(result);
}

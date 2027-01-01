// What every part of the page draws with.

import * as byWindow from "./desktop.js";
import * as byWeb from "./web.js";

/** Whether this is the desktop window, and not a page in a browser. */
export const desktop = "__TAURI__" in window;
/** `invoke` runs a command and gives back its answer, and `listen` hears what happens. */
export const { invoke, listen } = (desktop ? byWindow : byWeb).connect();
export const $ = (id) => document.getElementById(id);

/** Makes an element. Text always goes in as text. */
export function h(tag, props = {}, ...children) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props ?? {})) {
    if (v == null) continue;
    // For these, "false" says something too.
    if (k.startsWith("aria-")) { el.setAttribute(k, String(v)); continue; }
    if (v === false) continue;
    if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k === "value") el.value = v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  el.append(...children.flat(Infinity).filter((c) => c != null && c !== false));
  return el;
}

export const button = (label, onclick, props = {}) => h("button", { type: "button", onclick, ...props }, label);
/** A button with only a drawing on it. Its name shows when the mouse rests there. */
export const glyph = (icon, label, onclick, props = {}) => h("button", { type: "button", class: "glyph", title: label, "aria-label": label, onclick, ...props }, h("i", { class: `icon ${icon}` }));
export const field = (label, input) => h("label", {}, h("span", {}, label), input);
/** The space doesn't break, so that a number and its unit stay on one line. */
export const bytes = (n) => n < 1024 ? `${n}\u00a0B` : n < 1048576 ? `${Math.round(n / 1024)}\u00a0KB` : n < 1073741824 ? `${(n / 1048576).toFixed(1)}\u00a0MB` : `${(n / 1073741824).toFixed(1)}\u00a0GB`;

// --- Dialogs ---

/** Shows a dialog, or something else in the one that's open. */
function show(form) {
  $("dialog").replaceChildren(form);
  if (!$("dialog").open) $("dialog").showModal();
  form.querySelector("[autofocus]")?.focus();
}
export const closeDialog = () => $("dialog").close();

export function ask({ title, say, more = [], code, yes, no = "Cancel", then }) {
  show(h("form", { onsubmit: async (e) => { e.preventDefault(); closeDialog(); await then?.(); } },
    h("h2", {}, title), say && h("p", {}, say), more,
    code && h("pre", { class: "mono", style: "overflow:auto;max-height:55vh;margin:0" }, code),
    h("footer", {}, button(no, closeDialog), yes && h("button", { class: "main" }, yes))));
}

/** Asks for a folder, by its path on the computer that Cell runs on. `top` goes under the title, and `extra` above the folder. `run` gets it, and what it throws shows in the dialog. `then` runs after it closes. */
export function folderForm({ title, top, say, label, action, extra, appFile = false, run, then }) {
  const dir = h("input", { required: true, autofocus: !extra, class: "mono", spellcheck: "false", "aria-label": label, placeholder: appFile ? "/path/to/app.json" : "/path/to/folder" });
  const bad = h("p", { class: "bad", role: "alert" });
  const go = h("button", { class: "main" }, action);
  show(h("form", { onsubmit: async (e) => {
    e.preventDefault();
    bad.textContent = "";
    go.disabled = true;
    try {
      const result = await run(dir.value.trim());
      closeDialog();
      await then(result);
    } catch (e) { bad.textContent = String(e); } finally { go.disabled = false; }
  } }, h("h2", {}, title), top, say && h("p", {}, say), extra,
  field(label, h("div", { class: "pick" }, dir, desktop && button("Browse", async () => { dir.value = (await invoke("pick", { appFile })) ?? dir.value; }))), bad,
  h("footer", {}, button("Cancel", closeDialog), go)));
}

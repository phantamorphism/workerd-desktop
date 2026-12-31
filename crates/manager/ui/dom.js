// What every part of the page draws with.

export const { invoke } = window.__TAURI__.core;
export const { listen } = window.__TAURI__.event;
export const $ = (id) => document.getElementById(id);

/** Makes an element. Text always goes in as text. */
export function h(tag, props = {}, ...children) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props ?? {})) {
    if (k.startsWith("aria-")) { el.setAttribute(k, String(v)); continue; }
    if (v == null || v === false) continue;
    if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k === "value") el.value = v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  el.append(...children.flat(Infinity).filter((c) => c != null && c !== false));
  return el;
}

export const button = (label, onclick, props = {}) => h("button", { type: "button", onclick, ...props }, label);
export const field = (label, input) => h("label", {}, h("span", {}, label), input);
export const bytes = (n) => n < 1024 ? `${n} B` : n < 1048576 ? `${Math.round(n / 1024)} KB` : n < 1073741824 ? `${(n / 1048576).toFixed(1)} MB` : `${(n / 1073741824).toFixed(1)} GB`;

// --- Dialogs ---

const show = (form) => { $("dialog").replaceChildren(form); $("dialog").showModal(); };
export const closeDialog = () => $("dialog").close();

export function ask({ title, say, more = [], code, yes, no = "Cancel", then }) {
  show(h("form", { onsubmit: async (e) => { e.preventDefault(); closeDialog(); await then?.(); } },
    h("h2", {}, title), say && h("p", {}, say), more,
    code && h("pre", { class: "mono", style: "overflow:auto;max-height:55vh;margin:0" }, code),
    h("footer", {}, button(no, closeDialog), yes && h("button", { class: "main" }, yes))));
}

/** Asks for a folder. `run` gets it, and what it throws shows in the dialog. `then` runs after it closes. */
export function folderForm({ title, say, label, action, extra, appFile = false, run, then }) {
  const dir = h("input", { required: true, class: "mono", spellcheck: "false", "aria-label": label, placeholder: appFile ? "/path/to/app.json" : "/path/to/folder" });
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
  } }, h("h2", {}, title), say && h("p", {}, say), extra,
  field(label, h("div", { class: "pick" }, dir, button("Browse", async () => { dir.value = (await invoke("pick", { appFile })) ?? dir.value; }))), bad,
  h("footer", {}, button("Cancel", closeDialog), go)));
}

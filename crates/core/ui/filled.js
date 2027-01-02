// The settings of an app that aren't secret and differ from one computer to the next: what app.json says about each, and
// what someone filled in here.
import { free, renameSetting, showValue } from "./config.js";
import { button, check, field, h, invoke } from "./dom.js";

/** Whether an app has such settings, so that it has a page for them. */
export const has = (app) => Object.keys(app.settings ?? {}).length > 0 || Object.values(app.workers ?? {}).some((w) => Object.values(w.bindings ?? {}).some((b) => b && typeof b === "object" && "setting" in b));

const KINDS = [["text", "Text"], ["number", "A number"], ["switch", "On or off"]];
const kindOf = (s) => s.kind ?? { number: "number", boolean: "switch" }[typeof s.default] ?? "text";
const show = (v) => (typeof v === "boolean" ? (v ? "on" : "off") : String(v));

/** What the app has now for one of them. `now` is what Cell says, for the file as it's saved. */
function value(name, { id, now, runs, act, again }) {
  const s = now?.find((x) => x.name === name);
  if (!s) return h("p", { class: "ui-soft" }, "Save first, and then fill it in.");
  const own = s.filled !== null, is = own ? s.filled : s.default;
  const put = async (value) => { await act(id, () => invoke("fill_in", { id, name, value })); await again(); };
  const says = [own ? (s.default !== null ? `The app's own is ${show(s.default) || "empty"}.` : null) : s.default !== null ? "The app's own." : "Not filled in, so the app doesn't have it.", runs && "A change counts from the app's next start."].filter(Boolean).join(" ");
  const back = own && button(s.default !== null ? "Use the app's own" : "Take it away", () => put(null), { class: "ui-plain", "aria-label": `Take away what ${name} has here` });
  if (s.kind === "switch") return h("div", { class: "row address" }, check(`v/${name}`, "On", !!is, put, { "aria-label": s.about }), back, h("small", {}, says));
  const el = h("input", { class: "ui-input", "data-key": `v/${name}`, type: s.kind === "number" ? "number" : "text", step: "any", value: is ?? "", spellcheck: "false", autocomplete: "off", "aria-label": s.about, onkeydown: (e) => e.key === "Enter" && save() });
  const save = () => (s.kind !== "number" ? put(el.value) : el.value === "" ? el.focus() : put(el.valueAsNumber));
  return h("div", { class: "row address" }, el, button("Save", save, { "aria-label": `Save ${name}` }), back, h("small", {}, says));
}

export function draw(app, does) {
  const { input, pick, edit, remove } = does, of = (a, name) => a.settings[name];
  /** The default goes with its kind, so another kind starts without one. */
  const turn = (s, kind) => { delete s.default; if (kind === "text") delete s.kind; else s.kind = kind; };
  /** As someone typed it, of the kind that it has. Text that isn't one is kept, and Cell says what's wrong with it. */
  const read = (s, v) => {
    const kind = kindOf(s);
    if (v === "") { delete s.default; if (kind !== "text") s.kind = kind; return; }
    s.default = kind === "number" && !Number.isNaN(+v) ? +v : kind === "switch" && /^(on|off|true|false)$/.test(v) ? /^(on|true)$/.test(v) : v;
    // It says itself what it is.
    if (typeof s.default !== "string") delete s.kind;
  };
  return [
    h("p", { class: "hint" }, "What can differ from one computer to the next, such as the address of a server. What's filled in here stays on this computer: it isn't in app.json or in backups. For a password or key, use Secrets."),
    Object.entries(app.settings ?? {}).map(([name, s]) => h("section", { "data-setting": name },
      h("header", {}, h("h3", {}, s.about?.trim() || name), remove(`setting ${name}`, (a) => { delete a.settings[name]; })),
      value(name, does),
      h("h4", {}, "In app.json"),
      h("div", { class: "grid" },
        field("Name", input(`st/${name}/name`, name, (a, v, el) => { if (!renameSetting(a, name, v)) el.value = name; })),
        field("What it is", input(`st/${name}/about`, s.about, (a, v) => { of(a, name).about = v; })),
        field("Kind", pick(`st/${name}/kind`, kindOf(s), KINDS, (a, v) => turn(of(a, name), v))),
        field("The app's own", input(`st/${name}/default`, s.default === undefined ? "" : typeof s.default === "string" ? s.default : typeof s.default === "boolean" ? show(s.default) : showValue(s.default), (a, v) => read(of(a, name), v), { placeholder: "None" }))))),
    button("Add setting", () => edit((a) => { const all = (a.settings ??= {}); all[free(all, "setting")] = { about: "" }; })),
  ];
}

// The folders of someone's own that an app asks for: what app.json says about each, and which one it got.
import { free, renameFolder } from "./config.js";
import { ask, button, check, code, desktop, dialog, field, folderForm, h, invoke, oneOf, problem } from "./dom.js";
import { shared } from "./internet.js";

/** What an app says that it's for. Those are its own words, so they're set apart from Cell's. */
const quoted = (f) => `"${f.about.replace(/[\s.]+$/, "")}"`;
/** The same before an install, with what it could do there. */
export const wish = (f) => `${quoted(f)}. You choose which folder, and it gets no other. ${f.write ? "It asks to change and delete files in it too." : "It only reads there."}`;

/** Whether an app has to do with folders, so that its settings have a page for them. */
export const has = (app) => Object.keys(app.folders ?? {}).length > 0 || Object.values(app.workers ?? {}).some((w) => Object.values(w.bindings ?? {}).some((b) => b && typeof b === "object" && "folder" in b));

/** Those that nobody chose a folder for yet. */
export const open = (app) => app.folders.filter((f) => !app.picked?.[f.name]);

/** Where what's in a folder could go from this app. */
function leaves(doc) {
  const app = doc?.app;
  if (!app) return null;
  if (Object.values(app.services ?? {}).some((s) => !s.container) || Object.keys(app.jobs ?? {}).length) return "It also runs native programs, which can reach all that you can.";
  // Its page can, whatever app.json says of its workers.
  return "It can reach the internet, so it could send files there.";
}

/** Where a chosen folder is, as someone here would say it. */
const at = (p) => p.ssh ? `${p.ssh.folder} on ${p.ssh.host}` : p.folder;
/** The same as Cell takes it. */
const where = (p) => p.ssh ? { dir: p.ssh.folder, host: p.ssh.host } : { dir: p.folder };

/** What an app that others can reach has of its person's own. */
export const shows = (app) => { const all = Object.values(app.picked ?? {}); return all.length ? `It has ${all.map((p) => `your folder ${at(p)}${p.write ? ", to change as well" : ""}`).join(" and ")}. So others may get to what's in there through it.` : null; };

/** An app that can change what other apps do needs one more yes. */
const giveAfter = (app, write, programs, give) => !write || !programs.length ? give() : ask({
  title: `Let ${app.name} change programs?`,
  say: `${programs.join(", ")} ${programs.length > 1 ? "run" : "runs"} from in there. ${app.name} could change what ${programs.length > 1 ? "they do" : "it does"}, and so run anything on this computer.`,
  yes: "Let it", danger: true, then: give,
});

/** Asks which folder, and gives the app that one. `then` runs after that. */
export function choose(app, f, doc, then) {
  const had = app.picked?.[f.name];
  // One that someone held to reading stays that way with another folder.
  let write = f.write && (had ? !!had.write : true), far = !!had?.ssh;
  const host = h("input", { class: "ui-input ui-mono", spellcheck: "false", autocomplete: "off", autocapitalize: "off", "data-key": "folder/host", placeholder: "me@studio.local", value: had?.ssh?.host ?? "" });
  const computer = field("Computer", host, "As you write it for ssh. That has to get in there without asking you anything.");
  const note = h("p", { class: "hint" }, "Cell looks out for links there too, but it can't hold the app to the folder as tightly as on this computer.");
  const turn = (to) => {
    far = to === "ssh";
    const pick = dialog().querySelector(".pick"), browse = pick.querySelector(".ui-button");
    if (browse) browse.hidden = far;
    computer.hidden = note.hidden = !far;
    host.required = far;
    pick.querySelector("label").textContent = far ? "Folder there" : desktop ? "Folder" : "Folder, on the computer that Cell runs on";
    (far && !host.value ? host : pick.querySelector("input")).focus();
  };
  folderForm({
    title: `Choose a folder for ${app.name}`,
    say: `It asks for one with ${quoted(f)}. It gets all that's in the folder, and nothing outside of it. ${leaves(doc) ?? ""}${shared(app.id) ? " It's shared on the internet, so whoever has a pass may get to those files through it." : ""}`.trim(),
    top: oneOf("Where", [["here", desktop ? "This computer" : "Where Cell runs"], ["ssh", "Another, over SSH"]], far ? "ssh" : "here", turn),
    extra: [f.write && check("folder/write", "Let it change and delete files in there", write, (on) => { write = on; }), computer, note],
    label: "Folder", action: "Choose",
    run: (dir) => invoke("look_at_folder", { dir, ...(far && { host: host.value.trim() }) }),
    then: ({ programs, ...place }) => giveAfter(app, write, programs, async () => { await invoke("pick_folder", { id: app.id, name: f.name, ...where(place), write }); await then(); }),
  });
  turn(far ? "ssh" : "here");
}

/** In the bar of an app that has no folder yet. */
export const chooseButton = (app, doc, then, settings) => {
  const all = open(app);
  return all.length > 0 && button("Choose folder", () => (all.length > 1 ? settings("folders") : choose(app, all[0], doc, then)), { "data-key": "choose-folder", "aria-label": `Choose a folder for ${app.name}` });
};

/** Which folder an app got, and what can be done about it. `now` is what Cell says of it, for the file as it's saved. */
export function chosen(name, { id, now, app, doc, act, again }) {
  const f = now?.find((x) => x.name === name), el = (...what) => h("div", { class: "chosen", "data-chosen": name }, what);
  if (!f) return el(h("p", { class: "ui-soft" }, "Save first, and then choose a folder."));
  const pick = () => choose(app, f, doc, again);
  const tell = async (command, more) => { await act(id, () => invoke(command, { id, name, ...more })); await again(); };
  if (!f.picked) return el(h("div", { class: "ui-card place" }, h("div", { class: "ui-grow ui-soft" }, "No folder yet, so the app has none."), button("Choose", pick, { class: "ui-main", "aria-label": `Choose the folder for ${name}` })));
  return el(
    h("div", { class: "ui-card place" },
      h("div", { class: "ui-grow" }, code(at(f.picked)), h("small", {}, f.picked.write ? "It can read, change and delete what's in there" : "It can only read what's in there")),
      h("div", { class: "ui-row" },
        button("Change", pick, { "aria-label": `Change the folder for ${name}` }),
        button("Take away", () => tell("drop_folder"), { class: "ui-plain", title: "The app can't reach it any more. What's in it stays as it is.", "aria-label": `Take away the folder for ${name}` }))),
    f.write && check(`f/${name}/allow`, "Let it change and delete files in there", f.picked.write, async (on) => {
      await giveAfter(app, on, f.programs, () => tell("pick_folder", { ...where(f.picked), write: on }));
      // After a no the box says what holds.
      await again();
    }),
    problem(f.problem),
    f.picked.write && f.programs.length > 0 && h("p", { class: "hint" }, `${f.programs.join(", ")} ${f.programs.length > 1 ? "run" : "runs"} from in there, so this app could change what ${f.programs.length > 1 ? "they do" : "it does"}.`));
}

export function draw(app, does) {
  const { input, edit, remove } = does;
  return [
    h("p", { class: "hint" }, "Folders of your own that this app asks for, on this computer or on another one over SSH. You choose which ones it gets, it reaches nothing outside of them, and links in them lead nowhere. Cell's backups leave them out."),
    Object.entries(app.folders ?? {}).map(([name, f]) => h("section", { "data-folder-of": name },
      h("header", {}, h("h3", {}, f.about?.trim() || name), remove(`folder ${name}`, (a) => { delete a.folders[name]; })),
      chosen(name, does),
      h("h4", {}, "What the app asks for"),
      h("div", { class: "grid" },
        field("Name", input(`f/${name}/name`, name, (a, v, el) => { if (!renameFolder(a, name, v)) el.value = name; })),
        field("What it's for", input(`f/${name}/about`, f.about, (a, v) => { a.folders[name].about = v; })),
        check(`f/${name}/write`, "Changes and deletes files", f.write, (on) => edit((a) => { a.folders[name].write = on || undefined; }))))),
    button("Add folder", () => edit((a) => { const all = (a.folders ??= {}); all[free(all, "folder")] = { about: "" }; })),
  ];
}

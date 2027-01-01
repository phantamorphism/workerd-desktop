// The manager's own settings. Each change is saved as it's made.
import { $, ask, button, bytes, desktop, field, folderForm, h, invoke } from "./dom.js";

let now = null, notice = null, cell = null;
export const load = async () => { [now, cell] = await Promise.all([invoke("settings"), invoke("updates")]); };

/** What's known of updates, for whoever shows a note about one. */
export const updates = () => cell;
export const loadUpdates = async () => { cell = await invoke("updates"); $("update")?.replaceWith(update()); };

async function change(edit) {
  notice = null;
  // At once, so that another change on the heels of this one doesn't undo it.
  const s = now.settings = { ...now.settings, ...edit };
  try { await invoke("change_settings", { place: s.place, resume: s.resume, saveLogs: s.saveLogs, logMegabytes: s.logMegabytes }); } catch (e) { notice = String(e); }
  await again();
}

async function again() {
  await load();
  $("settings")?.replaceWith(draw());
}

const tell = async (what) => { try { notice = null; await what(); } catch (e) { notice = String(e); } await again(); };
const check = (key, label) => h("label", { class: "check" }, h("input", { type: "checkbox", "data-key": `set/${key}`, checked: now.settings[key], onchange: (e) => change({ [key]: e.target.checked }) }), h("span", {}, label));
const folder = (what, path, size, ...buttons) => h("div", { class: "place" },
  h("div", {}, h("code", { "data-folder": what }, path), h("br"), h("small", {}, size)),
  h("div", { class: "buttons" }, desktop && button("Show", () => tell(() => invoke("reveal", { what })), { "aria-label": `Show the ${what} folder` }), buttons));

function moveStorage(dir) {
  return invoke("move_storage", { dir });
}
async function moved(aside) {
  await again();
  if (aside) ask({ title: "The data was copied", say: `The new folder is on another disk. The old copy is still in ${aside}, and you can delete it once all is well.`, no: "Close" });
}

const many = (n, what) => `${n} ${what}${n === 1 ? "" : "s"}`;
/** What a newer version is called: by its number, or by how much there is in it. */
export const named = (o) => o.version ? `Cell ${o.version}` : many(o.changes, "newer change");

function update() {
  const o = cell.offer, was = cell.last;
  const breaks = `Every app then stops for a moment, and those that run now start again.${cell.jobs ? ` ${cell.jobs === 1 ? "1 job is running, and it ends" : `${cell.jobs} jobs are running, and they end`}.` : ""}`;
  const go = (command) => tell(() => invoke(command));
  const news = cell.doing ? `${cell.doing}. ${cell.doing === "Building" ? "Your apps go on, and this can take some minutes." : "The apps stop for a moment."}`
    : o ? `${o.version ? `${named(o)} is out` : `There ${o.changes === 1 ? "is" : "are"} ${named(o)}`}.${o.blocked ? ` ${o.blocked} Sort that out, and then you can update.` : ""}`
    : cell.checked ? `Nothing newer on ${new Date(cell.checked).toLocaleString([], { dateStyle: "medium", timeStyle: "short" })}.` : "It hasn't looked for anything newer yet.";
  return h("section", { id: "update" }, h("h3", {}, "This Cell"),
    h("dl", {}, h("dt", {}, "Version"), h("dd", {}, cell.version, cell.commit && [", ", h("code", {}, cell.commit)]), cell.repo && [h("dt", {}, "From"), h("dd", {}, h("code", {}, cell.repo))]),
    !cell.repo ? h("p", { class: "hint" }, "Cell updates itself only where it runs from a clone of its repo, with the usual data.") : [
      h("p", { class: "about", role: "status", "data-key": "update/news" }, news),
      cell.problem && h("p", { class: "bad", role: "alert" }, cell.problem),
      !cell.doing && was && (!was.done || was.note) && h("p", { class: "bad" }, was.done ? "" : `${was.to} didn't work, so ${was.from} runs again: `, was.note),
      h("div", { class: "buttons" },
        o && !o.blocked && button("Update", () => ask({ title: "Update Cell?", say: `The new version is built first, while your apps go on. ${breaks}`, yes: "Update", then: () => go("update") }), { class: "main", disabled: !!cell.doing }),
        button("Look now", () => go("look_for_update"), { disabled: !!cell.doing }),
        cell.back && button(`Go back to ${cell.back}`, () => ask({ title: `Go back to ${cell.back}?`, say: `Your clone and your data stay as they are. ${breaks}`, yes: "Go back", then: () => go("go_back") }), { disabled: !!cell.doing })),
      h("label", { class: "check" }, h("input", { type: "checkbox", "data-key": "update/on", checked: cell.on, onchange: (e) => tell(() => invoke("look_every_day", { on: e.target.checked })) }), h("span", {}, "Look for a newer one once a day"))]);
}

export function draw() {
  const s = now.settings;
  const where = h("select", { "data-key": "set/place", onchange: (e) => change({ place: e.target.value }) },
    h("option", { value: "inside" }, "Inside Cell"), h("option", { value: "own" }, "In their own windows"));
  where.value = s.place;
  return h("div", { class: "body", id: "settings" },
    h("h2", {}, "Settings"),
    notice && h("div", { class: "problem", role: "alert" }, notice),
    update(),
    h("section", {}, h("h3", {}, "Apps"),
      desktop && [field("Where apps open", where), h("p", { class: "hint" }, "A window that you move goes on opening where you put it.")],
      check("resume", "Start the apps that were running when Cell opens")),
    h("section", {}, h("h3", {}, "Storage"),
      h("p", { class: "about" }, "Every app's Durable Objects, as SQLite files."),
      folder("storage", now.storage, bytes(now.storageBytes),
        button("Move", () => folderForm({
          title: "Move the storage", say: "Every app stops while its data moves. Those that run now start again after it.",
          label: "New folder", action: "Move", run: moveStorage, then: moved,
        }), { "aria-label": "Move the storage" }),
        now.storageMoved && button("Move back", () => ask({
          title: "Move the storage back?", say: "It goes to the usual folder. Every app stops while its data moves, and those that run now start again.", yes: "Move back",
          then: () => tell(async () => { await moved(await moveStorage(null)); }),
        })))),
    h("section", {}, h("h3", {}, "Logs"),
      check("saveLogs", "Save what apps print, one file for each app"),
      s.saveLogs && folder("logs", now.logs, bytes(now.logsBytes),
        button("Change", () => folderForm({
          title: "Change the log folder", say: "New lines go there from now on. The files so far stay where they are.",
          label: "New folder", action: "Change", run: (dir) => invoke("move_logs", { dir }), then: again,
        }), { "aria-label": "Change the log folder" }),
        now.logsMoved && button("Use the usual folder", () => tell(() => invoke("move_logs", { dir: null })))),
      s.saveLogs && field("Start a new file at, in MB", h("input", { type: "number", min: 1, max: 1000, "data-key": "set/logMegabytes", value: s.logMegabytes, onchange: (e) => change({ logMegabytes: Math.min(1000, Math.max(1, Math.round(+e.target.value) || 10)) }) })),
      s.saveLogs && h("p", { class: "hint" }, "The last full file is kept beside the new one.")),
    h("section", {}, h("h3", {}, "In the background"),
      h("p", { class: "about" }, desktop ? "Apps go on when you close this window. Stop everything, or Quit, ends them and Cell itself." : "Apps go on when you close this page."),
      h("label", { class: "check" }, h("input", { type: "checkbox", "data-key": "set/login", checked: now.login.on, disabled: !!now.login.missing && !now.login.on, onchange: (e) => tell(() => invoke("start_at_login", { on: e.target.checked })) }), h("span", {}, "Start when I log in")),
      h("p", { class: "hint" }, now.login.missing ?? (now.login.on ? ["Cell starts without its window, and the apps that ran last start with it", !s.resume && ", once you turn that on above", ". ", h("code", {}, now.login.file), " does it."] : "Without its window. The apps that ran last start with it.")),
      h("dl", {}, h("dt", {}, "Process"), h("dd", {}, String(now.pid)), h("dt", {}, "In a browser"), h("dd", {}, now.address ? h("code", {}, now.address.split("#")[0]) : "Not open")),
      h("div", { class: "buttons" },
        desktop && button("Open in a browser", () => tell(() => invoke("browse"))),
        button("Stop everything", () => ask({
          title: "Stop Cell?", say: "Every app stops, and so does Cell. The apps that run now start again when you open it.", yes: "Stop everything",
          then: () => invoke("quit"),
        })))),
    h("section", {}, h("h3", {}, "workerd"),
      h("dl", {}, h("dt", {}, "Version"), h("dd", {}, now.workerdVersion.replace(/^workerd /, "") || "It doesn't say"), h("dt", {}, "Program"), h("dd", {}, h("code", {}, now.workerd)),
        h("dt", {}, "Processes"), h("dd", {}, "One for each app that runs"))));
}

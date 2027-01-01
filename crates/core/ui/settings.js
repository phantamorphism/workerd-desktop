// The manager's own settings. Each change is saved as it's made.
import { $, ask, button, bytes, desktop, field, folderForm, h, invoke } from "./dom.js";

let now = null, notice = null;
export const load = async () => { now = await invoke("settings"); };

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

export function draw() {
  const s = now.settings;
  const where = h("select", { "data-key": "set/place", onchange: (e) => change({ place: e.target.value }) },
    h("option", { value: "inside" }, "Inside Cell"), h("option", { value: "own" }, "In their own windows"));
  where.value = s.place;
  return h("div", { class: "body", id: "settings" },
    h("h2", {}, "Settings"),
    notice && h("div", { class: "problem", role: "alert" }, notice),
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

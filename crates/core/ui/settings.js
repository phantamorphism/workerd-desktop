// The manager's own settings. Each change is saved as it's made.
import * as backups from "./backups.js";
import * as connections from "./connections.js";
import { $, ask, bar, button, bytes, check, code, desktop, facts, field, folderForm, h, icon, invoke, problem, title } from "./dom.js";
import * as internet from "./internet.js";

/** `all` gives the apps, and `told` runs when something changed that the side shows. `waits` keeps a drawing for later while
 * a button is down, since its click would be lost. */
let now = null, notice = null, cell = null, all = () => [], told = () => {}, waits = () => false;
export const load = async () => { const [s, c, , , kept, sandbox] = await Promise.all([invoke("settings"), invoke("updates"), backups.load(), internet.load(), invoke("kept"), invoke("sandbox"), connections.load()]); now = { ...s, kept, sandbox }; cell = c; };

/** What's known of a newer Cell, for whoever shows a note about one. */
export const updates = () => cell;
export const loadUpdates = async () => { cell = await invoke("updates"); $("update")?.replaceWith(update()); };

async function change(edit) {
  notice = null;
  // At once, so that another change on the heels of this one doesn't undo it.
  const s = now.settings = { ...now.settings, ...edit };
  try { await invoke("change_settings", { place: s.place, resume: s.resume, saveLogs: s.saveLogs, updates: s.updates, logMegabytes: s.logMegabytes }); } catch (e) { notice = String(e); }
  await again();
}

export function redraw() {
  if (!waits(redraw)) $("settings")?.replaceWith(column());
}
async function again() {
  await load();
  redraw();
  told();
}

const tell = async (what) => { try { notice = null; await what(); } catch (e) { notice = String(e); } await again(); };
const yesOrNo = (key, label, hint) => check(`set/${key}`, label, now.settings[key], (on) => change({ [key]: on }), { hint });
const hold = (on) => tell(() => invoke("set_sandbox", { on }));
const folder = (what, path, size, ...buttons) => h("div", { class: "ui-card place" },
  h("div", { class: "ui-grow" }, h("code", { class: "ui-mono", "data-folder": what }, path), h("small", {}, size)),
  h("div", { class: "ui-row" }, desktop && button("Show", () => tell(() => invoke("reveal", { what })), { "aria-label": `Show the ${what} folder` }), buttons));

function moveStorage(dir) {
  return invoke("move_storage", { dir });
}
async function moved(aside) {
  await again();
  if (aside) ask({ title: "The data was copied", say: `The new folder is on another disk. The old copy is still in ${aside}, and you can delete it once all is well.`, no: "Close" });
}

const part = (name, about, ...what) => h("section", { class: "split" }, h("header", {}, h("div", {}, h("h3", {}, name), h("small", {}, about))), h("div", { class: "ui-stack" }, what));

function update() {
  const o = cell.offer, was = cell.last, big = "This is a bigger step than usual, and your apps may need a change for it.";
  const breaks = `Every app then stops for a moment, and those that run now start again.${cell.jobs ? ` ${cell.jobs === 1 ? "1 job is running, and it ends" : `${cell.jobs} jobs are running, and they end`}.` : ""}`;
  const go = (command) => tell(() => invoke(command));
  const news = cell.doing ? `${cell.doing}. ${cell.doing === "Building" || cell.doing === "Backing up" ? "Your apps go on, and this can take some minutes." : cell.doing === "Waiting" ? "Your apps finish what they're in the middle of." : "The apps stop for a moment."}`
    : o ? `Cell ${o.version} is out.${o.blocked ? ` ${o.blocked} Sort that out, and then you can update.` : ""}`
    : cell.checked ? `Nothing newer on ${new Date(cell.checked).toLocaleString([], { dateStyle: "medium", timeStyle: "short" })}.` : "It hasn't looked for anything newer yet.";
  const section = part("This Cell", cell.repo ? null : "It updates itself only where it runs from a clone of its repo, with the usual data.",
    facts(["Version", [cell.version, cell.commit && [", ", code(cell.commit)]]], cell.repo && ["From", code(cell.repo)]),
    cell.repo && [
      h("p", { role: "status", "data-key": "update/news" }, news),
      problem(cell.problem),
      problem(!cell.doing && was && (!was.done || was.note) && [!was.done && `${was.to} didn't work, so ${was.from} runs again: `, was.note]),
      o?.big && !cell.doing && h("div", { class: "ui-notice ui-is-wait" }, icon("warn"), h("span", { class: "ui-grow" }, big)),
      h("div", { class: "ui-row" },
        o && !o.blocked && button("Update", () => ask({ title: `Update to Cell ${o.version}?`, say: `${o.big ? `${big} ` : ""}The new version is built first, while your apps go on. ${breaks}`, yes: "Update", then: () => go("update") }), { class: "ui-main", disabled: !!cell.doing }),
        button("Look now", () => go("look_for_update"), { disabled: !!cell.doing }),
        cell.back && button(`Go back to ${cell.back}`, () => ask({ title: `Go back to ${cell.back}?`, say: `Your clone and your data stay as they are. ${breaks}`, yes: "Go back", then: () => go("go_back") }), { disabled: !!cell.doing }))],
    yesOrNo("updates", "Look once a day for new versions", `Of ${cell.repo ? "Cell, of " : ""}apps from Git and of marketplaces.`));
  section.id = "update";
  return section;
}

function accounts() {
  const section = part("Connections", "Accounts of yours that apps can use, once you let them.", connections.part(all(), tell));
  section.id = "connections";
  return section;
}
/** Draws only that part again, so that what someone is typing elsewhere stays. */
export function redrawConnections() {
  if (!waits(redrawConnections)) $("connections")?.replaceWith(accounts());
}

function column() {
  const s = now.settings, { login } = now;
  const where = h("select", { class: "ui-input", "data-key": "set/place", onchange: (e) => change({ place: e.target.value }) },
    h("option", { value: "inside" }, "Inside Cell"), h("option", { value: "own" }, "In their own windows"));
  where.value = s.place;
  return h("div", { class: "column", id: "settings" },
    h("header", { class: "top" }, h("h1", { class: "ui-head" }, "Settings")),
    problem(notice),
    update(),
    part("Apps", null,
      desktop && field("Where apps open", where, "A window that you move goes on opening where you put it."),
      yesOrNo("resume", "Start the apps that were running when Cell opens")),
    accounts(),
    part("Sandbox", "A second wall around each app, beside the one that workerd has.",
      check("set/sandbox", "Hold apps to what they need", s.sandbox, (on) => on ? hold(true) : ask({
        title: "Switch the sandbox off?", say: "Code that breaks out of workerd could then reach all that you can on this computer. Do this only if an app doesn't work with it.", yes: "Switch off",
        then: () => hold(false),
      }).then(redraw), { hint: "An app that runs has it from its next start." }),
      now.sandbox.state === "on" ? h("p", { id: "sandbox-says" }, now.sandbox.says) : h("div", { class: "ui-notice ui-is-wait", id: "sandbox-says" }, icon("warn"), h("span", { class: "ui-grow" }, now.sandbox.says)),
      h("p", { class: "hint" }, "Native programs and jobs of an app aren't in it. They can do what you can, and Reach says which apps have some.")),
    part("Storage", "Every app's Durable Objects, as SQLite files.",
      folder("storage", now.storage, bytes(now.storageBytes),
        button("Move", () => folderForm({
          title: "Move the storage", say: "Every app stops while its data moves. Those that run now start again after it.",
          label: "New folder", action: "Move", run: moveStorage, then: moved,
        }), { "aria-label": "Move the storage" }),
        now.storageMoved && button("Move back", () => ask({
          title: "Move the storage back?", say: "It goes to the usual folder. Every app stops while its data moves, and those that run now start again.", yes: "Move back",
          then: () => tell(async () => { await moved(await moveStorage(null)); }),
        })))),
    now.kept.length > 0 && part("Containers that stay up", "They go on when their app stops and when Cell quits, in Docker.",
      h("div", { class: "rows" }, now.kept.map((k) => { const app = all().find((a) => a.id === k.app), up = app && !["stopped", "failed"].includes(app.status.state); return h("div", { class: "row kept" },
        h("span", {}, k.service, h("small", {}, `${app?.name ?? k.app}, from ${k.image}`)),
        button("Stop", () => tell(() => invoke("stop_kept", { id: k.app })), { disabled: up, title: up ? `Stop ${app.name} first` : null, "aria-label": `Stop ${k.service} of ${app?.name ?? k.app}` })); }))),
    part("Backups", "Copies of every app's data, somewhere else.", backups.part(all(), tell)),
    part("Logs", "What apps print, one file for each app.",
      yesOrNo("saveLogs", "Save what apps print"),
      s.saveLogs && folder("logs", now.logs, bytes(now.logsBytes),
        button("Change", () => folderForm({
          title: "Change the log folder", say: "New lines go there from now on. The files so far stay where they are.",
          label: "New folder", action: "Change", run: (dir) => invoke("move_logs", { dir }), then: again,
        }), { "aria-label": "Change the log folder" }),
        now.logsMoved && button("Use the usual folder", () => tell(() => invoke("move_logs", { dir: null })))),
      s.saveLogs && field("Start a new file at, in MB", h("input", { type: "number", class: "ui-input", min: 1, max: 1000, "data-key": "set/logMegabytes", value: s.logMegabytes, onchange: (e) => change({ logMegabytes: Math.min(1000, Math.max(1, Math.round(+e.target.value) || 10)) }) }), "The last full file is kept beside the new one.")),
    part("On the internet", "An app's own settings have a button to share it. Here is how it gets there.", internet.choose({ tell })),
    part("In the background", desktop ? "Apps go on when you close this window. Stop everything, or Quit, ends them and Cell itself." : "Apps go on when you close this page.",
      check("set/login", "Start when I log in", login.on, (on) => tell(() => invoke("start_at_login", { on })), {
        disabled: !!login.missing && !login.on,
        hint: login.missing ?? (login.on ? ["Cell starts without its window, and the apps that ran last start with it", !s.resume && ", once you turn that on above", ". ", code(login.file), " does it."] : "Without its window. The apps that ran last start with it."),
      }),
      facts(["Process", String(now.pid)], ["In a browser", now.address ? code(now.address.split("#")[0]) : "Not open"]),
      h("div", { class: "ui-row" },
        desktop && button("Open in a browser", () => tell(() => invoke("browse"))),
        button("Stop everything", () => ask({
          title: "Stop Cell?", say: "Every app stops, and so does Cell. The apps that run now start again when you open it.", yes: "Stop everything",
          then: () => invoke("quit"),
        })))),
    part("workerd", "What runs the apps, in one process for each.",
      facts(["Version", now.workerdVersion.replace(/^workerd /, "") || "It doesn't say"], ["Program", code(now.workerd)])));
}

export function draw(apps, then, later) {
  [all, told, waits] = [apps, then, later];
  return [bar(title("Settings")), h("div", { id: "scroll" }, column())];
}

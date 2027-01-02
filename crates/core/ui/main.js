import * as art from "./art.js";
import * as backups from "./backups.js";
import { choose, opened, reopen } from "./choose.js";
import * as cfg from "./config.js";
import * as connections from "./connections.js";
import * as containers from "./containers.js";
import * as display from "./display.js";
import { $, ask, bar, button, bytes, check, closeDialog, code, crumb, desktop, dialog, empty, facts, field, folderForm, glyph, h, icon, invoke, listen, oneOf, problem, title } from "./dom.js";
import * as folders from "./folders.js";
import * as git from "./git.js";
import * as internet from "./internet.js";
import * as jobs from "./jobs.js";
import * as market from "./market.js";
import * as menus from "./menus.js";
import * as microphone from "./microphone.js";
import * as queues from "./queues.js";
import * as settings from "./settings.js";
import * as view from "./view.js";
import * as waiting from "./waiting.js";

/** The settings of one app. */
market.knows(() => apps);
const TABS = { workers: "Workers", windows: "Windows", display: "Display", services: "Programs", queues: "Queues", containers: "Containers", extensions: "Extensions", secrets: "Secrets", folders: "Folders", reach: "Reach", internet: "Internet", storage: "Storage", backups: "Backups", logs: "Logs", file: "app.json" };
/** Those that show only for an app that has to do with them. */
const SOME = { containers: containers.has, folders: folders.has };
/** What keeps an app that runs from having its containers, by its id. */
let troubles = {};
/** The containers that stay up by themselves, of every app. */
let kept = [];
let apps = [], memory = {}, current = null, tab = "workers";
/** Whether the settings of the current app show, in place of the app. */
let setup = false;
/** Whether the sidebar is only a strip of icons. */
let folded = false;
/** What isn't about one app has the whole of the main part. Each has load() and draw(). */
const PAGES = { market: { load: market.load, draw: () => market.draw(shop) }, settings: { load: settings.load, draw: () => settings.draw(() => apps, renderSide, waits) } };
let page = null;
/** What the core says about itself. */
let hello = {};
/** One open app: the file as read, the version being edited, and what's wrong with it. */
const open = new Map();

async function refresh() {
  apps = await invoke("apps");
  view.call(apps);
  await art.load(apps);
}
const status = (id) => apps.find((a) => a.id === id)?.status ?? { state: "stopped" };
const busy = (id) => ["starting", "stopping"].includes(status(id).state);
const running = (id) => status(id).state === "running";
/** The app as its file would say it. A binding that was added and not filled in yet isn't in there. */
const written = (doc) => cfg.tidy(JSON.parse(JSON.stringify(doc.app, (_, v) => (doc.blank.has(v) ? undefined : v))));
const text = (doc) => (doc.raw !== null ? doc.raw : cfg.format(written(doc)));
const dirty = (doc) => doc.raw !== null ? doc.raw !== doc.base : JSON.stringify(written(doc)) !== doc.clean;

async function load(id) {
  const old = open.get(id);
  const doc = { base: "", app: null, raw: null, clean: "", problem: null, notice: old?.notice ?? null, logs: old?.logs ?? [], secrets: {}, typed: old?.typed ?? {}, storage: [], schedules: [], queues: null, jobs: null, containers: null, folders: null, blank: new WeakSet() };
  open.set(id, doc);
  try {
    doc.base = await invoke("read", { id });
    try {
      doc.app = JSON.parse(doc.base);
      doc.clean = JSON.stringify(written(doc));
      doc.problem = await invoke("check", { id, text: doc.base });
    } catch (e) { doc.problem = `app.json: ${e.message}`; }
    if (doc.problem) { doc.raw = doc.base; doc.broken = true; }
  } catch (e) { doc.notice = String(e); doc.raw = ""; doc.broken = true; }
  doc.logs = await invoke("logs", { id });
}

async function select(id) {
  [current, page] = [id, null];
  if (id && !open.has(id)) await load(id);
  if (setup) await enter();
  render();
}

/** The app itself, across the whole of the main part. */
async function visit(id, name) {
  if (name) view.choose(id, name);
  setup = false;
  view.wantFocus();
  await select(id);
}

/** Text that can't be read stays text: the forms would show what was there before it. */
async function enter() {
  const doc = open.get(current);
  if (tab === "containers" && !(doc?.app && containers.has(doc.app))) tab = "workers";
  if (doc && !AS_TEXT.includes(tab) && !leaveText(doc)) tab = "file";
  await refreshTab();
}

/** The settings of the current app, and back to the app. */
async function settle(which = tab) {
  [setup, tab] = [true, which];
  backups.forget();
  await enter();
  render();
}

async function turnTo(name, ...what) {
  await PAGES[name].load(...what);
  page = name;
  render();
}

async function refreshTab() {
  const doc = open.get(current);
  if (setup && tab === "internet") await internet.load().catch(() => {});
  if (!setup || !doc?.app || doc.broken) return;
  try {
    if (tab === "secrets") doc.secrets = await invoke("secrets", { id: current, names: cfg.secrets(doc.app).map((s) => s.name) });
    if (tab === "workers") [doc.schedules, doc.storage] = await Promise.all([invoke("schedules", { id: current }), invoke("storage", { id: current })]);
    if (tab === "services") doc.jobs = await invoke("jobs", { id: current });
    if (tab === "queues") doc.queues = await invoke("queues", { id: current });
    if (tab === "folders") doc.folders = await invoke("folders", { id: current });
    if (tab === "reach") doc.found = await invoke("look", { dir: apps.find((a) => a.id === current).dir });
    if (tab === "containers") doc.containers = await invoke("containers", { id: current });
    if (tab === "extensions") doc.comes = await invoke("look", { dir: apps.find((a) => a.id === current).dir }).catch(() => null);
    if (tab === "storage") doc.storage = await invoke("storage", { id: current });
    if (tab === "backups") backups.look(current, renderBackups);
  } catch (e) { doc.notice = String(e); }
}

/** Every edit comes through here: change the draft, check it, draw it. */
async function edit(change) {
  const id = current, doc = open.get(id);
  change(doc.app);
  render();
  const problem = await invoke("check", { id, text: text(doc) });
  if (problem !== doc.problem) { doc.problem = problem; render(); }
}

async function act(id, what) {
  const doc = open.get(id);
  if (doc) doc.notice = null;
  renderStatus();
  try { await what(); return true; } catch (e) {
    if (doc && e !== waiting.KEPT) doc.notice = String(e);
    return false;
  } finally { await refresh(); renderStatus(); }
}
const start = async (id) => {
  // A program can come and go with nobody telling.
  await refresh();
  const app = apps.find((a) => a.id === id);
  if (app?.needs.length && !(await getFirst(app))) return false;
  return act(id, async () => {
    await invoke("start", { id });
    await view.load();
  });
};
/** Asks about the packages and programs that it can't start without, and gets them. */
async function getFirst(app) {
  let got = false;
  await ask({
    title: `Get what ${app.name} needs?`, say: running(app.id) ? "It starts again with them when they're here." : app.needs.every((n) => n.step?.old) ? "Its code wants other versions of its packages than those that are here." : "It can't start without this.", more: market.needed(app, true), yes: market.runs(app) ? "Run this and start" : running(app.id) ? "Get them" : "Get it and start",
    then: async () => { got = await git.gets(app); },
  });
  await refresh();
  renderStatus();
  return got;
}
/** When code was saved that an app doesn't run yet: why that is, and what someone can do about it. */
function newer(app) {
  const s = running(app.id) && !waiting.of(app.id) && app.stays;
  if (!s) return null;
  const [first, ...rest] = s.text.split("\n"), more = rest.join("\n").trim();
  const again = () => button("Restart", () => restartAll(app.id), { "data-key": "stays/restart" });
  return h("div", { class: "ui-notice ui-is-wait trouble", role: "status", "data-stays": s.why }, icon("warn"),
    h("span", { class: "ui-grow" }, first, more && h("details", {}, h("summary", {}, "What's wrong"), h("pre", { class: "ui-code" }, more))),
    s.why === "packages" ? app.needs.some((n) => n.step) && button("Get them", () => getFirst(app), { "data-key": "stays/get" }) : s.why !== "build" && again());
}
/** Starts an app that someone wants to see. */
const launch = async (id) => {
  const up = await start(id);
  if (up && id === current && view.windowsOf(id).some((w) => w.place === "inside")) {
    setup = false;
    view.wantFocus();
    render();
  }
};
/** What the marketplace can do with an app. */
const shop = {
  apps: () => apps,
  render: () => render(),
  install: async (found, x) => { if ((await install(found)) === false) await visit(x.id); },
  remove: (app) => removeDialog(app, render),
  /** An app from Git is here now. It runs at once, as that's what someone got it for. */
  came: async (id, x, more = [], failed = []) => {
    await refresh();
    for (const other of more) { await load(other); await start(other); }
    if (failed.length) ask({ title: `Not all that comes with ${x.name} is here`, more: failed.map((f) => h("pre", { class: "ui-code" }, f)), yes: null, no: "Close" });
    if (!market.isExtension(x)) {
      if (!git.asksFirst(x)) return shop.open(id);
      await visit(id);
      return settle("secrets");
    }
    await start(id);
    await select(id);
  },
  /** There is another source. It's the last one. */
  sourced: async () => {
    await market.load();
    render();
    $("shelves").lastElementChild?.scrollIntoView();
  },
  /** Something about the apps from Git is different, such as what version one is. */
  changed: async (id) => {
    await refresh();
    if (id && open.has(id)) await load(id);
    render();
  },
  open: async (id) => {
    await visit(id);
    if (!running(id) && !busy(id)) await launch(id);
  },
};
const stop = (id, why = "stop") => act(id, () => invoke("stop", { id, for: why }));
const restart = async (id) => (await stop(id, "restart")) && start(id);
/** The same with the extensions of it that run, for new code in any of their folders. */
const restartAll = (id) => act(id, async () => {
  const { failed } = await invoke("restart", { id });
  await view.load();
  if (failed.length) throw failed.join("\n");
});

async function save(id, again) {
  const doc = open.get(id), next = text(doc);
  try { await invoke("write", { id, base: doc.base, text: next }); } catch (e) {
    if (e !== "changed-on-disk") { doc.problem = String(e); return render(); }
    return ask({
      title: "app.json changed on disk", say: "Something else saved this file after you opened it.",
      yes: "Load the new file", no: "Keep editing",
      then: async () => { await load(id); render(); },
    });
  }
  await load(id);
  await refresh();
  if (again) await restart(id);
  await refreshTab();
  render();
}

// --- Pieces of the page ---

function input(key, value, set, props = {}) {
  const { mono, ...more } = props;
  return h("input", { class: `ui-input${mono ? " ui-mono" : ""}`, "data-key": key, value: value ?? "", spellcheck: "false", autocomplete: "off", onchange: (e) => edit((a) => set(a, e.target.value.trim(), e.target)), ...more });
}
function pick(key, value, options, set, props = {}) {
  const known = options.map((o) => (Array.isArray(o) ? o : [o, o]));
  if (!known.some(([v]) => v === value)) known.unshift([value ?? "", value ? `${value} (missing)` : "Choose…"]);
  const el = h("select", { class: "ui-input", "data-key": key, onchange: (e) => edit((a) => set(a, e.target.value)), ...props }, known.map(([v, t]) => h("option", { value: v }, t)));
  el.value = value ?? "";
  return el;
}
/** Whether a class has anything that a new name would leave behind. */
const hasData = (id, worker, name) => open.get(id).storage.some((s) => s.worker === worker && s.name === name && s.count > 0);
const removeButton = (what, change) => glyph("trash", `Remove ${what}`, () => edit(change));
const head = (cls, ...names) => h("div", { class: `row ${cls} head` }, names.map((n) => h("span", {}, n)));

/** The kinds of binding, each with what it is for someone who sees it for the first time. */
const KINDS = {
  object: { name: "Durable Object", says: "Something with saved data of its own, such as a chat room." },
  worker: { name: "Worker", says: "Another worker of this app, to send requests to." },
  service: { name: "Service", says: "A program or a container that runs beside the app." },
  key: { name: "Service key", says: "The key that Cell makes for a service that asks for one, new at each start." },
  job: { name: "Job", says: "A program to run once for each call, from the Programs tab." },
  bucket: { name: "Bucket", says: "A place for files. Type a name, like photos, and Cell makes it." },
  folder: { name: "Folder", says: "A folder of your own that you choose for the app, from the Folders tab." },
  queue: { name: "Queue", says: "Sends messages to a queue from the Queues tab, for a worker to deal with later." },
  topic: { name: "Topic", says: "Tells everyone who follows a topic from the Queues tab that something happened." },
  secret: { name: "Secret", says: "A password or key. Type its name here, and its value under Secrets." },
  connection: { name: "Your account", says: "An account at GitHub or Cloudflare, once someone lets the app use theirs. The worker never sees the key." },
  assets: { name: "Its own files", says: "The folder of files that this worker serves, to read one of them." },
  windows: { name: "App windows", says: "Lets the worker open, close and retitle this app's windows." },
  notifications: { name: "Notifications", says: "Lets the worker tell you something, also with no window open." },
  dialogs: { name: "File dialogs", says: "Lets the worker ask you for a file, or where to save one. It gets only what you pick." },
  menus: { name: "Menus", says: "Lets the worker change this app's own menus and its icon in the menu bar while it runs." },
  app: { name: "Another app", says: "Something that another app here offers, to ask it questions." },
  local: { name: "One address", says: "One program on this computer, or one device on your home network." },
  busy: { name: "Busy", says: "Lets the worker say what it's in the middle of, so that Cell waits before it stops the app." },
  loader: { name: "Code loader", says: "Runs code that the app gets while it runs, such as a plugin or a tool." },
  extensions: { name: "Extensions", says: "What extensions add to this app, at a point from the Extensions tab." },
  offered: { name: "From the app it extends", says: "For an extension: something that its app lets it use, by name." },
  value: { name: "Value", says: "A fixed setting, such as a number or some text." },
};

/** What the apps here offer to others. */
const openOffers = () => apps.filter((x) => x.id !== current).flatMap((x) => x.openOffers.map((o) => `${x.id}/${o}`));
/** The kinds that extensions add to Cell, from those that are here. */
const newKinds = () => apps.flatMap((x) => x.kinds.map((k) => ({ ...k, by: x })));
/** What a binding has of such a kind: which one, and what it calls the thing. */
const fromAdded = (b) => b.added ?? (b.bucket?.from !== undefined ? b.bucket : null);

/** The name of something that apps share, and who has it too. */
function sharedName(key, { from, name }, change, props) {
  const by = newKinds().find((k) => k.from === from)?.by, others = apps.filter((x) => x.id !== current && x.shares.some((s) => s.from === from));
  const also = others.filter((x) => x.shares.some((s) => s.from === from && s.name === name)).map((x) => x.name), taken = `${key}/names`;
  return h("div", {},
    input(key, name, change, { ...props, list: taken }),
    h("datalist", { id: taken }, [...new Set(others.flatMap((x) => x.shares.filter((s) => s.from === from).map((s) => s.name)))].map((value) => h("option", { value }))),
    by && !running(by.id) ? h("small", { class: "ui-bad" }, `${by.name} isn't running`) : also.length > 0 && h("small", {}, `Shared with ${also.join(", ")}`));
}

function bindingRow(app, worker, name, b) {
  const kind = fromAdded(b)?.from ?? Object.keys(b)[0], at = `${worker}/b/${name}`;
  const objects = Object.entries(app.workers).flatMap(([w, x]) => cfg.classes(x).map(([c]) => (w === worker ? c : `${w}.${c}`)));
  const set = (a, v) => { a.workers[worker].bindings[name] = { [kind]: v }; };
  const props = { "aria-label": `Target of ${name}` };
  const keyed = Object.entries(app.services ?? {}).filter(([, s]) => [...s.command ?? [], ...Object.values(s.env ?? {})].some((part) => part.includes("{key}"))).map(([n]) => n);
  const to = {
    object: () => pick(`${at}/to`, b.object, objects, set, props),
    worker: () => pick(`${at}/to`, b.worker, Object.keys(app.workers), set, props),
    service: () => pick(`${at}/to`, b.service, Object.keys(app.services ?? {}), set, props),
    bucket: () => input(`${at}/to`, b.bucket, set, props),
    key: () => pick(`${at}/to`, b.key, keyed, set, props),
    job: () => pick(`${at}/to`, b.job, Object.keys(app.jobs ?? {}), set, props),
    folder: () => pick(`${at}/to`, b.folder, Object.keys(app.folders ?? {}), set, props),
    queue: () => pick(`${at}/to`, b.queue, Object.keys(app.queues ?? {}), set, props),
    topic: () => pick(`${at}/to`, b.topic, Object.keys(app.topics ?? {}), set, props),
    assets: () => h("span", { class: "ui-soft" }, app.workers[worker].assets?.directory ?? "Fill in Folder of files above"),
    windows: () => h("span", { class: "ui-soft" }, "This app's own windows"),
    notifications: () => h("span", { class: "ui-soft" }, "Shown as from this app"),
    dialogs: () => h("span", { class: "ui-soft" }, "Files that someone picks"),
    menus: () => h("span", { class: "ui-soft" }, "Those in app.json, to change"),
    busy: () => h("span", { class: "ui-soft" }, "What the app is in the middle of"),
    loader: () => h("span", { class: "ui-soft" }, "Code that isn't in the app's folder"),
    extensions: () => pick(`${at}/to`, b.extensions, app.accepts ?? [], set, props),
    offered: () => input(`${at}/to`, b.offered, set, props),
    app: () => input(`${at}/to`, b.app, set, { ...props, mono: true, placeholder: "dev.example.news/content", list: `${at}/offers` }),
    local: () => input(`${at}/to`, b.local, set, { ...props, mono: true, placeholder: "http://localhost:8080" }),
    secret: () => {
      const s = typeof b.secret === "string" ? { name: b.secret, for: [] } : b.secret;
      return h("div", { class: "secret-to" },
        input(`${at}/to`, s.name, (a, v) => set(a, s.for.length || s.seen ? { ...s, name: v } : v), props),
        input(`${at}/for`, s.for.join(" "), (a, v) => { const all = v.split(/[\s,]+/).filter(Boolean); set(a, all.length ? { ...s, for: all } : s.name); }, { mono: true, placeholder: "Any site", "aria-label": `Sites that get ${s.name}` }),
        h("small", {}, s.for.length ? (s.seen ? "The worker sees it, because it signs with it." : "Only these sites get it. The worker never sees it.") : "To keep it to one site, name that here."));
    },
    connection: () => pick(`${at}/to`, b.connection, [["github", "GitHub"], ["cloudflare", "Cloudflare"]], set, props),
    value: () => input(`${at}/to`, cfg.showValue(b.value), (a, v) => set(a, cfg.readValue(v)), props),
  }[fromAdded(b) ? "" : kind] ?? (fromAdded(b) && (() => sharedName(`${at}/to`, fromAdded(b), (a, v) => { fromAdded(a.workers[worker].bindings[name]).name = v; }, props)));
  const kinds = [...Object.entries(KINDS).filter(([value]) => value !== "key" || keyed.length || kind === "key").map(([value, k]) => ({ value, ...k })), ...newKinds().filter((k) => k.by.id !== app.id).map((k) => ({ value: k.from, name: k.name, says: k.about }))];
  if (!kinds.some((k) => k.value === kind)) kinds.push({ value: kind, name: `${kind} (missing)`, says: "From an extension that isn't here. Install it, or choose something else." });
  /** The same name goes on, for example from Cell's own bucket to one that apps share. */
  const chosen = (k) => {
    const new_ = newKinds().find((x) => x.from === k), had = fromAdded(b)?.name ?? b.bucket;
    if (!new_) return { [k]: k === "bucket" && had ? had : first[k] };
    return { [new_.gives === "bucket" ? "bucket" : "added"]: { from: k, name: had || "files" } };
  };
  const first = { object: objects[0] ?? "", worker: Object.keys(app.workers).find((w) => w !== worker) ?? "", service: Object.keys(app.services ?? {})[0] ?? "", key: keyed[0] ?? "", bucket: "files", job: Object.keys(app.jobs ?? {})[0] ?? "", folder: Object.keys(app.folders ?? {})[0] ?? "", queue: Object.keys(app.queues ?? {})[0] ?? "", topic: Object.keys(app.topics ?? {})[0] ?? "", secret: name, connection: "github", app: openOffers()[0] ?? "", local: "", assets: true, windows: true, notifications: true, dialogs: true, menus: true, busy: true, loader: true, extensions: app.accepts?.[0] ?? "", offered: "", value: "" };
  return h("div", { class: "row binding" },
    input(`${at}/name`, name, (a, v, el) => { if (cfg.renameKey(a.workers[worker].bindings, name, v)) open.get(current).blank.delete(b); else el.value = name; }, { mono: true, "aria-label": `Name of binding ${name}` }),
    choose(`${at}/kind`, kind, kinds, (k) => edit((a) => { a.workers[worker].bindings[name] = chosen(k); }), { label: `Kind of ${name}` }),
    to ? to() : code(JSON.stringify(b[kind])), kind === "app" && h("datalist", { id: `${at}/offers` }, openOffers().map((value) => h("option", { value }))),
    removeButton(name, (a) => { delete a.workers[worker].bindings[name]; }));
}

/** A time as someone here would say it, with the day when that isn't today. */
function when(ms) {
  const d = new Date(ms), near = Math.abs(ms - Date.now()) < 6.5 * 86400e3, today = d.toDateString() === new Date().toDateString();
  return d.toLocaleString([], { ...(today ? {} : near ? { weekday: "short" } : { day: "numeric", month: "short" }), hour: "2-digit", minute: "2-digit" });
}

/** How a schedule goes: when it runs next, and how it went last. */
function going(id, worker, cron) {
  const now = open.get(id).schedules.find((x) => x.worker === worker && x.cron === cron), last = now?.last;
  const said = !now ? "Once it's saved and the app runs again" : [
    now.running ? "Runs now" : now.next ? `Next ${when(now.next)}` : "Runs while the app does",
    last && (last.failed ? h("span", { class: "ui-bad", title: last.failed }, `Failed ${when(last.started)}`) : `Last ${when(last.started)}`),
  ].filter(Boolean).flatMap((x, n) => (n ? [" · ", x] : [x]));
  return h("div", { class: "going", "data-worker": worker, "data-schedule": cron }, h("small", {}, said),
    button("Run now", () => act(id, () => invoke("run_schedule", { id, worker, cron })), { disabled: !now || now.running || !running(id), "aria-label": `Run ${cron} now` }));
}
/** Draws only that again, so that what someone is typing beside it stays. */
async function renderGoing() {
  await refreshTab();
  for (const el of document.querySelectorAll(".going")) el.replaceWith(going(current, el.dataset.worker, el.dataset.schedule));
}

function scheduleRow(id, worker, s, i) {
  const at = `${worker}/s/${i}`, of = (a) => a.workers[worker].schedules[i];
  return h("div", { class: "row schedule" },
    input(`${at}/cron`, s.cron, (a, v) => { of(a).cron = v; }, { mono: true, "aria-label": `Schedule ${i + 1} of ${worker}`, placeholder: "0 * * * *" }),
    pick(`${at}/missed`, s.missed ?? "run", [["run", "Run once when it's back"], ["skip", "Wait for the next"]], (a, v) => { of(a).missed = v; }, { "aria-label": `When ${s.cron} was missed` }),
    going(id, worker, s.cron),
    removeButton(`schedule ${s.cron}`, (a) => { a.workers[worker].schedules.splice(i, 1); }));
}

function workerSection(app, name, w) {
  const at = (a) => a.workers[name];
  return h("section", { "data-worker": name },
    h("header", {}, h("h3", {}, name), Object.keys(app.workers).length > 1 && removeButton(`worker ${name}`, (a) => { delete a.workers[name]; if (a.entry === name) delete a.entry; })),
    h("div", { class: "grid" },
      field("Name", input(`${name}/name`, name, (a, v, el) => { if (!cfg.renameWorker(a, name, v)) el.value = name; })),
      field("Script", input(`${name}/main`, w.main, (a, v) => { at(a).main = v; }, { mono: true, placeholder: w.assets ? "None, it only serves files" : undefined })),
      field("Folder of files", input(`${name}/assets`, w.assets?.directory, (a, v) => { at(a).assets = v ? { ...at(a).assets, directory: v } : undefined; }, { mono: true, placeholder: "None" })),
      w.assets && field("Where there's no such file", pick(`${name}/none`, w.assets.notFoundHandling ?? "none", [["none", w.main ? "Ask the script" : "Say so"], ["single-page-application", "A page gets index.html"], ["404-page", "A page gets 404.html"]], (a, v) => { at(a).assets.notFoundHandling = v; })),
      field("Network", pick(`${name}/network`, Array.isArray(w.network) ? "sites" : w.network ?? "public", [["public", "Any site on the internet"], ["sites", "Only these sites"], ["all", "Any site, this computer and the home network"], ["none", "None"]], (a, v) => { at(a).network = v === "sites" ? [] : v; })),
      Array.isArray(w.network) && field("Sites", input(`${name}/sites`, w.network.join(" "), (a, v) => { at(a).network = v.split(/[\s,]+/).filter(Boolean); }, { mono: true, placeholder: "api.example.com *.example.org" })),
      field("Compatibility flags", input(`${name}/flags`, (w.compatibilityFlags ?? []).join(" "), (a, v) => { at(a).compatibilityFlags = v.split(/[\s,]+/).filter(Boolean); }, { mono: true }))),
    h("h4", {}, "Bindings"),
    Object.keys(w.bindings ?? {}).length > 0 && h("div", { class: "rows" },
      head("binding", "Name in env", "Kind", "Points to", ""),
      Object.entries(w.bindings).map(([k, b]) => bindingRow(app, name, k, b))),
    button("Add binding", () => edit((a) => { const b = (at(a).bindings ??= {}), blank = { value: "" }; b[cfg.free(b, "NEW")] = blank; open.get(current).blank.add(blank); }), { class: "add", "aria-label": `Add binding to ${name}` }),
    h("h4", {}, "Schedules"),
    w.schedules?.length > 0 && [
      h("div", { class: "rows" }, head("schedule", "When, in UTC", "If it was off or asleep", "", ""), w.schedules.map((s, i) => scheduleRow(app.id, name, s, i))),
      h("p", { class: "hint" }, "Minute, hour, day, month and weekday, as on Cloudflare. At those times Cell calls the worker's scheduled(). Next and Last are in your own time."),
    ],
    button("Add schedule", () => edit((a) => { const l = (at(a).schedules ??= []); l.push({ cron: ["0 * * * *", "0 6 * * *", "*/15 * * * *"].find((c) => !l.some((s) => s.cron === c)) ?? "" }); }), { class: "add", "aria-label": `Add schedule to ${name}` }),
    h("h4", {}, "Durable Object classes"),
    cfg.classes(w).length > 0 && h("div", { class: "rows" },
      head("object", "Class it exports", "Was called", "", ""),
      cfg.classes(w).map(([c, o]) => h("div", { class: "row object" },
        input(`${name}/o/${c}`, c, (a, v, el) => { if (!cfg.renameObject(a, name, c, v, hasData(app.id, name, c))) el.value = c; }, { mono: true, "aria-label": `Class ${c}` }),
        h("span", {}, cfg.former(app, name, c).flatMap((one, i) => [i > 0 && ", ", code(one)])),
        o.container ? button("Its container", () => settle("containers"), { class: "ui-plain", "aria-label": `The container of ${c}` }) : button("Add container", async () => { await edit((a) => { at(a).objects[c].container = containers.first(); }); await settle("containers"); }, { class: "ui-plain", "aria-label": `Add a container to ${c}` }),
        removeButton(`class ${c}`, (a) => { delete at(a).objects[c]; })))),
    button("Add class", () => edit((a) => { const o = (at(a).objects ??= {}); o[cfg.free(o, "NewClass")] = {}; }), { class: "add", "aria-label": `Add class to ${name}` }));
}

/** What starts again with an app. */
const along = (id) => apps.filter((a) => a.extends?.app === id && running(a.id)).map((a) => a.name);
/** What comes with an app and isn't here yet. One from Git gets a clone of its own, as the app's goes with each update. */
function absent(id) {
  const app = apps.find((a) => a.id === id), { brings = [], brings_broken: broken = [] } = open.get(id).comes ?? {}, mine = brings.filter((b) => !apps.some((a) => a.id === b.id));
  const from = (b) => `${app.git.address}#${app.git.follows.branch ?? app.git.follows.tag ?? ""}:${[app.git.folder, b.folder].filter(Boolean).join("/")}`;
  return (mine.length > 0 || broken.length > 0) && h("section", { id: "absent" }, h("h3", {}, "Comes with this app"),
    h("div", { class: "rows" }, mine.map((b) => h("div", { class: "row installed", "data-brings": b.id }, h("span"), h("span", {}, b.name, h("br"), h("small", {}, b.description ?? b.folder)), h("span"),
      button("Install", () => (app.git ? git.look(from(b), shop) : installDialog(b)), { "aria-label": `Install ${b.name}` })))),
    broken.map((b) => h("p", { class: "ui-bad" }, b)));
}
/** The extensions of an app that are here, running or not. */
function installed(app, id) {
  const says = (x) => [x.extends.adds?.length && `Adds ${x.extends.adds.map(market.called).join(", ")}`, x.uses.length && `Calls ${x.uses.join(", ")}`].filter(Boolean).join(" · ");
  const mine = apps.filter((a) => a.extends?.app === id);
  return h("div", { id: "installed" }, h("section", {}, h("h3", {}, "Installed"),
    mine.length ? h("div", { class: "rows" }, mine.map((x) => h("div", { class: "row installed", "data-extension": x.id },
      dot(x),
      h("span", {}, x.name, h("br"), h("small", {}, says(x))),
      button("Details", () => select(x.id), { class: "ui-plain", "aria-label": `Details of ${x.name}` }),
      running(x.id) ? button("Stop", () => stop(x.id), { "aria-label": `Stop ${x.name}` }) : button("Start", () => start(x.id), { disabled: busy(x.id), "aria-label": `Start ${x.name}` }))))
      : h("p", { class: "ui-soft" }, app.accepts?.length ? "None yet." : "This app doesn't accept extensions. Add a point below, and a binding of the kind Extensions to the worker that uses it."),
    app.accepts?.length > 0 && button("Install extension", () => addDialog(), { class: "add" }),
    app.accepts?.length > 0 && button("Find one in the marketplace", () => turnTo("market", "extensions"), { class: "add ui-plain" })), absent(id));
}

/** What the page about queues needs of this one. */
const about = () => ({ id: current, now: tab === "services" ? open.get(current).jobs : open.get(current).queues, apps, act, when, input, pick, edit, remove: removeButton });
async function renderInside() {
  await refreshTab();
  for (const el of document.querySelectorAll("[data-runs]")) el.replaceWith(jobs.runs(el.dataset.runs, about()));
  for (const el of document.querySelectorAll(".inside")) el.replaceWith(queues.inside(el.dataset.kind, el.dataset.name, about()));
}

/** What the page about folders needs of this one. */
const aboutFolders = () => ({ id: current, now: open.get(current).folders, app: apps.find((a) => a.id === current), doc: open.get(current), act, input, edit, remove: removeButton, again: renderChosen });
/** Draws only which ones were chosen. */
async function renderChosen() {
  await refresh();
  await refreshTab();
  renderStatus();
  for (const el of document.querySelectorAll("[data-chosen]")) el.replaceWith(folders.chosen(el.dataset.chosen, aboutFolders()));
}

/** It goes by what the app said when it started, and not by what's being edited here. */
const drawInternet = () => internet.draw(apps.find((a) => a.id === current), { act, when });
function renderInternet() {
  $("internet")?.replaceWith(drawInternet());
}

/** What the page about containers needs of this one. */
const aboutContainers = () => ({ id: current, act: async (id, what) => { await act(id, what); await renderLive(); }, when, ask, input, pick, edit, remove: removeButton });
async function renderLive() {
  await refreshTab();
  $("live")?.replaceWith(containers.live(open.get(current).containers, aboutContainers()));
}
async function lookForTroubles() {
  const was = JSON.stringify([troubles, kept]), some = apps.some((a) => a.containers);
  [troubles, kept] = some ? await Promise.all([invoke("container_troubles"), invoke("kept")]) : [{}, []];
  if (JSON.stringify([troubles, kept]) !== was) page ? renderMemory() : renderStatus();
}
/** For an app that's stopped: what stays up, and a way to end that. */
const staying = (id) => { const says = ["stopped", "failed"].includes(apps.find((a) => a.id === id)?.status.state) && containers.staying(kept, id); return says && { says, end: () => act(id, async () => { await invoke("stop_kept", { id }); await lookForTroubles(); }) }; };

/** Leaves the rest of the page alone, so what's being typed there stays. */
function renderBackups() {
  if (waits(renderBackups)) return;
  renderSide();
  const at = $("backups");
  if (at?.dataset.app === current) keepFocus($("scroll"), () => at.replaceWith(backups.draw(open.get(current).app, aboutBackups())));
}
const aboutBackups = () => ({ id: current, when, draw: renderBackups, settings: () => turnTo("settings") });

function drawDisplay() {
  const id = current, x = apps.find((a) => a.id === id);
  const change = async (what) => { await act(id, what); await view.load(); renderDisplay(); };
  return display.draw(x, open.get(id).app, { groups: [...new Set(apps.map(groupOf))].filter(Boolean).sort(), host: hosted(x) ? apps.find((a) => a.id === x.extends.app) : null, change });
}
function renderDisplay() {
  if (waits(renderDisplay)) return;
  const at = $("display");
  if (at?.dataset.app === current) keepFocus(at, () => display.again(at, drawDisplay()));
}

const views = {
  workers: (app) => [
    h("section", {}, h("div", { class: "grid" },
      field("Name in app.json", input("app/name", app.name, (a, v) => { a.name = v; })),
      field("Answers the windows", pick("app/entry", app.entry ?? (Object.keys(app.workers).length === 1 ? Object.keys(app.workers)[0] : ""), Object.keys(app.workers), (a, v) => { a.entry = v; })),
      field("Compatibility date", input("app/date", app.compatibilityDate, (a, v) => { a.compatibilityDate = v; })),
      field("Who can call it", pick("app/access", app.access ?? "windows", [["windows", "Only its own windows"], ["local", "Anything on this computer"]], (a, v) => { a.access = v; })),
      field("Port", input("app/port", app.port, (a, v) => { a.port = /^\d+$/.test(v) ? +v : v || undefined; }, { placeholder: "Any free port" }))),
      !apps.find((a) => a.id === current).git && check("app/saves", "Start again when its code is saved", !apps.find((a) => a.id === current).by_hand, (on) => act(current, () => invoke("reload_on_save", { id: current, on })), { hint: "It keeps its data, and finishes what it's in the middle of first." }),
      app.public?.length > 0 && app.access !== "local" && h("p", { class: "hint", id: "public" }, `Open also to others who reach its address, only to read: ${app.public.join(", ")}. The app decides what they get.`)),
    ...Object.entries(app.workers).map(([n, w]) => workerSection(app, n, w)),
    button("Add worker", () => edit((a) => {
      a.entry ??= Object.keys(a.workers)[0];
      const n = cfg.free(a.workers, "worker");
      a.workers[n] = { main: `src/${n}.js` };
    })),
  ],

  windows: (app, id) => [
    ...Object.entries(app.windows ?? {}).map(([n, w]) => {
      const at = (a) => a.windows[n], size = (k) => (a, v) => { at(a)[k] = /^\d+$/.test(v) ? +v : v || undefined; };
      return h("section", {},
        h("header", {}, h("h3", {}, n), removeButton(`window ${n}`, (a) => { delete a.windows[n]; })),
        h("div", { class: "grid" },
          field("Name", input(`w/${n}/name`, n, (a, v, el) => { if (!cfg.renameKey(a.windows, n, v)) el.value = n; })),
          field("Title", input(`w/${n}/title`, w.title, (a, v) => { at(a).title = v; }, { placeholder: app.name })),
          field("Path", input(`w/${n}/path`, w.path ?? "/", (a, v) => { at(a).path = v || "/"; }, { mono: true })),
          field("Width", input(`w/${n}/width`, w.width, size("width"), { placeholder: "900" })),
          field("Height", input(`w/${n}/height`, w.height, size("height"), { placeholder: "700" })),
          check(`w/${n}/open`, "Opens with the app", w.open !== false, (on) => edit((a) => { at(a).open = on; }))));
    }),
    Object.keys(app.windows ?? {}).length > 0 && h("section", {}, field("Sites it shows in frames", input("frames", (app.frames ?? []).join(" "), (a, v) => { a.frames = v.split(/[\s,]+/).filter(Boolean); }, { mono: true, placeholder: "www.example.com" }), "Pages of other sites that its windows can show, such as a video. Put a space between them, and *. in front for all below one.")),
    button("Add window", () => edit((a) => { const w = (a.windows ??= {}); w[cfg.free(w, "window")] = { path: "/" }; })),
  ],

  display: () => [drawDisplay()],

  services: (app) => [
    h("h2", { class: "part" }, "Services"),
    h("p", { class: "hint" }, "A service is a native program that starts with the app and answers HTTP. Only workers with a binding to it can call it. It can also be a container, with Docker."),
    ...Object.entries(app.services ?? {}).filter(([, s]) => !s.container).map(([n, s]) => h("section", {},
      h("header", {}, h("h3", {}, n), removeButton(`service ${n}`, (a) => cfg.dropCommand(a, "services", n))),
      h("div", { class: "grid" },
        field("Name", input(`s/${n}/name`, n, (a, v, el) => { if (!cfg.renameService(a, n, v)) el.value = n; })),
        field("Program", input(`s/${n}/program`, s.command[0], (a, v) => cfg.renameProgram(a, a.services[n], v), { mono: true })),
        field("Arguments, separated by spaces", input(`s/${n}/args`, s.command.slice(1).join(" "), (a, v) => { a.services[n].command.splice(1, Infinity, ...v.split(/\s+/).filter(Boolean)); }, { mono: true }))),
      s.env && h("p", { class: "hint" }, `It also gets ${Object.keys(s.env).join(" and ")}, from app.json.`),
      jobs.sources(app, s))),
    button("Add service", () => edit((a) => { const s = (a.services ??= {}); s[cfg.free(s, "service")] = { command: ["./program"] }; })),
    !containers.has(app) && button("Add container", async () => { await edit(containers.add); await settle("containers"); }),
    jobs.draw(app, about()),
  ],

  queues: (app) => queues.draw(app, about()),

  containers: (app, id) => containers.draw(app, open.get(id).containers, aboutContainers()),

  extensions: (app, id) => {
    const workers = Object.keys(app.workers), e = app.extends;
    const itself = h("section", {}, h("h3", {}, "This app as an extension"),
        e ? [
          h("div", { class: "grid" }, field("Extends", pick("x/app", e.app, apps.filter((a) => a.id !== id).map((a) => [a.id, a.name]), (a, v) => { a.extends.app = v; }))),
          h("div", { class: "rows adds" }, e.adds?.length > 0 && head("adds", "Adds to", "Answered by", "What the app is told, as JSON", ""),
            (e.adds ?? []).map((x, i) => h("div", { class: "row adds" },
              input(`x/adds/${i}/to`, x.to, (a, v) => { a.extends.adds[i].to = v; }, { mono: true, "aria-label": `Point ${i + 1}` }),
              pick(`x/adds/${i}/worker`, x.worker, workers, (a, v) => { a.extends.adds[i].worker = v; }, { "aria-label": `Worker ${i + 1}` }),
              input(`x/adds/${i}/info`, x.info === undefined ? "" : cfg.showValue(x.info), (a, v) => { a.extends.adds[i].info = cfg.readValue(v); }, { mono: true, "aria-label": `Info ${i + 1}` }),
              removeButton(`addition ${i + 1}`, (a) => { a.extends.adds.splice(i, 1); })))),
          h("div", { class: "ui-row" },
            button("Add an addition", () => edit((a) => { (a.extends.adds ??= []).push({ to: apps.find((b) => b.id === e.app)?.accepts[0] ?? "point", worker: workers[0] }); }), { class: "add" }),
            button("Make it an app of its own", () => edit((a) => { delete a.extends; }), { class: "add ui-plain" })),
        ] : button("Make it an extension", () => edit((a) => { a.extends = { app: apps.find((b) => b.id !== id)?.id ?? "", adds: [] }; }), { class: "add" }));
    return [
      e && itself,
      installed(app, id),
      h("section", {}, h("h3", {}, "Points where extensions can add something"),
        h("div", { class: "rows" }, (app.accepts ?? []).map((p) => h("div", { class: "row point" },
          input(`x/point/${p}`, p, (a, v, el) => { if (!cfg.renamePoint(a, p, v)) el.value = p; }, { mono: true, "aria-label": `Point ${p}` }),
          removeButton(`point ${p}`, (a) => { a.accepts = a.accepts.filter((q) => q !== p); })))),
        button("Add point", () => edit((a) => { const l = (a.accepts ??= []); l.push(cfg.free(Object.fromEntries(l.map((p) => [p, 1])), "point")); }), { class: "add" })),
      h("section", {}, h("h3", {}, "What extensions and other apps can call"),
        h("div", { class: "rows" }, Object.entries(app.offers ?? {}).map(([n, w]) => h("div", { class: "row offer" },
          input(`x/offer/${n}`, n, (a, v, el) => { if (!cfg.renameKey(a.offers, n, v)) el.value = n; }, { mono: true, "aria-label": `Offer ${n}` }),
          pick(`x/offer/${n}/to`, cfg.offered(w), workers, (a, v) => { a.offers[n] = typeof w === "string" ? v : { ...w, worker: v }; }, { "aria-label": `Worker for ${n}` }),
          check(`x/offer/${n}/shared`, "Other apps too", !!w.shared, (on) => edit((a) => { a.offers[n] = { worker: cfg.offered(w), shared: on }; })),
          removeButton(`offer ${n}`, (a) => { delete a.offers[n]; })))),
        button("Offer a worker", () => edit((a) => { const o = (a.offers ??= {}); o[cfg.free(o, "offer")] = workers[0]; }), { class: "add" })),
      !e && itself,
    ];
  },

  secrets: (app, id) => {
    const list = cfg.secrets(app), doc = open.get(id);
    const put = async (name, el) => {
      if (!el.value) return el.focus();
      if (await act(id, () => invoke("set_secret", { id, name, value: el.value }))) delete doc.typed[name];
      await refreshTab();
      render();
    };
    return [
      list.length ? h("div", { class: "rows" }, head("secret", "Name", "Value", "New value", "", ""), list.map(({ name, by }) => {
        const el = h("input", { type: "password", class: "ui-input", "data-key": `secret/${name}`, autocomplete: "off", "aria-label": `New value for ${name}`, value: doc.typed[name] ?? "", oninput: () => { doc.typed[name] = el.value; }, onkeydown: (e) => e.key === "Enter" && put(name, el) });
        return h("div", { class: "row secret" },
          h("span", {}, code(name), h("small", {}, by.join(", "))),
          h("span", { class: doc.secrets[name] ? "" : "ui-faint" }, doc.secrets[name] ? "Set" : "Not set"), el,
          button("Save", () => put(name, el), { "aria-label": `Save ${name}` }),
          button("Delete", async () => { await act(id, () => invoke("delete_secret", { id, name })); await refreshTab(); render(); }, { class: "ui-plain", disabled: !doc.secrets[name], "aria-label": `Delete ${name}` }));
      })) : h("p", {}, "No worker asks for a secret. Add a binding of the kind Secret to one."),
      h("p", { class: "hint" }, `Values are kept in ${hello.secretsFile ? "a file that only Cell's user can read" : "this computer's keychain"}, not in app.json. A running app gets a new value when it restarts.`),
    ];
  },

  folders: (app) => folders.draw(app, aboutFolders()),

  reach: (app, id) => {
    const x = open.get(id).found, own = apps.find((a) => a.id === id), named = (i) => apps.find((a) => a.id === i)?.name ?? i;
    if (!x) return h("p", {}, "Its app.json can't be read.");
    /** One thing that an app asks another, with a switch. `who` has it in its bindings. */
    const asking = (who, what, label, hint) => check(`reach/${who.id}/${what}`, label, !who.silent?.includes(what), (on) => act(who.id, async () => { await invoke("let_ask", { id: who.id, what, on }); await refresh(); render(); }), { hint });
    const by = apps.flatMap((a) => a.asks.filter((w) => w.startsWith(`${id}/`)).map((w) => [a, w]));
    const each = Object.entries(app.workers);
    /** What someone can switch off. That counts at once. */
    const allow = (what, label, hint) => check(`reach/allow/${what}`, label, !own.off?.includes(what), (on) => act(id, async () => { await invoke("allow", { id, what, on }); await refresh(); render(); }), { hint });
    return [
      h("section", { id: "can-reach" }, h("h3", {}, `What ${x.name} can reach`), market.reach(x, apps.find((a) => a.id === x.extends?.app))),
      microphone.draw(own, (allow) => act(id, async () => { await invoke("set_microphone", { id, allow }); await refresh(); render(); })),
      (each.length > 1 || x.beside.length > 0) && h("section", {}, h("h3", {}, "Each of its workers"), h("dl", { class: "ui-facts" }, each.map(([name, w]) => [h("dt", {}, name), h("dd", {}, market.sites(w.network))]))),
      x.connects.length > 0 && h("section", {}, h("h3", {}, "Your accounts"), connections.switches(own, aboutAccounts)),
      (x.notifies || x.tray) && h("section", { id: "allow" }, h("h3", {}, "What it can show"),
        x.notifies && allow("notifications", "Notifications", "Also with Cell's window closed"), x.tray && allow("tray", "An icon in the menu bar or tray", "While the app runs and Cell is open")),
      x.asks.length > 0 && h("section", {}, h("h3", {}, "Asks other apps"), x.asks.map((what) => { const [to, offer] = what.split("/"); return asking(own, what, `${named(to)}, for ${offer}`, apps.some((a) => a.id === to) ? (running(to) ? null : `${named(to)} isn't running`) : "That app isn't here"); })),
      by.length > 0 && h("section", {}, h("h3", {}, "Is asked by"), by.map(([a, what]) => asking(a, what, `${a.name}, for ${what.split("/")[1]}`))),
      x.addresses.length > 0 && h("section", {}, h("h3", {}, "Single addresses"), x.addresses.map((from) => {
        const now = own.moved?.[from] ?? from, el = h("input", { class: "ui-input ui-mono", "data-key": `reach/at/${from}`, value: now, spellcheck: "false", "aria-label": `Address in place of ${from}` });
        const put = (to) => act(id, async () => { await invoke("move_address", { id, from, to }); await refresh(); render(); });
        return h("div", { class: "row address" }, el, button("Save", () => put(el.value.trim() || null), { "aria-label": `Save the address ${from}` }), now !== from && button("Use the app's own", () => put(null), { class: "ui-plain" }),
          h("small", {}, now === from ? `${market.placeOf(now)[0].toUpperCase()}${market.placeOf(now).slice(1)}.` : `In place of ${from}.`, running(id) ? " A change counts from the app's next start." : ""));
      })),
    ];
  },
  internet: () => [drawInternet()],

  storage: (_, id) => {
    const all = open.get(id).storage, old = all.filter((s) => s.kind === "object" && s.now !== "used"), list = all.filter((s) => !old.includes(s)), shares = apps.find((a) => a.id === id).shares;
    const kept = shares.map((s) => h("p", {}, code(s.name), ` is shared, and ${newKinds().find((k) => k.from === s.from)?.by.name ?? s.from} keeps it.`));
    if (!all.length && shares.length) return kept;
    return all.length ? [
      list.length > 0 && h("table", { class: "ui-table" }, h("tr", {}, h("th", {}, "Name"), h("th", { class: "ui-number" }, "Holds"), h("th", { class: "ui-number" }, "Size"), h("th", { class: "path" }, "Folder")),
        list.map((s) => h("tr", {}, h("td", {}, code(s.name), h("small", {}, { object: `Class in ${s.worker}`, file: "Bucket", run: "Job", server: "Service", list: "What they hold" }[s.kind])), h("td", { class: "ui-number" }, s.kind === "server" ? "" : many(s.count, s.kind)), h("td", { class: "ui-number" }, bytes(s.bytes)), h("td", { class: "path" }, code(s.folder.split(/(?<=\/)/).flatMap((part) => [part, h("wbr")])))))),
      list.length > 0 && h("p", { class: "hint" }, [list.some((s) => s.worker) && "Each Durable Object is one SQLite file.", list.some((s) => s.kind === "file") && "In a bucket's folder, files have codes for names. The app knows them by their own.", "Removing an app from Cell leaves all of it here."].filter(Boolean).join(" ")),
      old.length > 0 && h("section", { id: "old-classes" }, h("h3", {}, "From classes that it had"), old.map((s) => h("div", { class: "row old" },
        h("div", {}, code(s.name), h("p", { class: "hint" }, `${many(s.count, "object")}, ${bytes(s.bytes)}. `, { left: "No class in app.json has this name. If it has another one now, say so there, and the data goes along.", deleted: "app.json says that this class is deleted. It's here until you delete it.", clashes: "app.json gives this and another class's data to one class. Delete one of the two, and the app can start." }[s.now])),
        button("Delete", () => deleteClass(id, s), { "data-key": `old/${s.name}`, "aria-label": `Delete what ${s.name} stored` })))),
      kept,
    ] : [h("p", {}, "This app stores nothing: it has no Durable Object classes, buckets, queues or jobs.")];
  },

  backups: (app) => [backups.draw(app, aboutBackups())],
};

function deleteClass(id, s) {
  const name = apps.find((a) => a.id === id).name;
  ask({
    title: `Delete what ${s.name} stored?`, say: `${many(s.count, "object")}, ${bytes(s.bytes)}. ${name} can't get it back, unless there's a backup.`, yes: "Delete", danger: true,
    run: () => invoke("delete_class", { id, name: s.name }), then: async () => { await refreshTab(); render(); },
  });
}

const many = (n, what) => `${n}\u00a0${what}${n === 1 ? "" : "s"}`;
const logLine = (l) => h("div", { class: l.source === "host" ? "host" : "" }, h("b", {}, l.source), h("span", {}, l.text));

function logsView(id) {
  const { logs } = open.get(id);
  const box = h("ui-log", { id: "log", label: `Log of ${apps.find((a) => a.id === id).name}` }, logs.length ? logs.map(logLine) : h("p", { class: "ui-soft" }, "Nothing yet. What the workers print with console.log shows here."));
  const show = () => act(id, () => invoke("reveal", { what: { log: id } }));
  return [h("header", {}, h("p", { class: "ui-soft" }, "Since Cell started. Settings says where logs are saved."), desktop && button("Show file", show)), box];
}

function fileView(id) {
  const doc = open.get(id);
  let wait;
  const area = h("textarea", { class: "ui-input ui-mono file", "data-key": "file", spellcheck: "false", "aria-label": "app.json", oninput: () => {
    doc.raw = area.value;
    clearTimeout(wait);
    wait = setTimeout(async () => { doc.problem = await invoke("check", { id, text: doc.raw }); renderSave(); }, 200);
  } });
  area.value = doc.raw ?? (dirty(doc) ? text(doc) : doc.base);
  const show = button("Show the workerd config", async () => {
    const made = await invoke("generated", { id });
    ask({ title: "workerd config", more: h("pre", { class: "ui-code", tabindex: 0 }, made ?? "It's made when the app starts."), no: "Close" });
  });
  return [h("header", {}, h("p", { class: "ui-soft" }, "The same file, as text."), show), area];
}

/** Going from the text to the forms takes the text with it, if it can be read. */
function leaveText(doc) {
  if (doc.raw === null) return true;
  try { doc.app = JSON.parse(doc.raw); } catch { return false; }
  if (doc.problem) return false;
  doc.raw = null;
  doc.broken = false;
  return true;
}

// Drawing replaces elements. If that happened between pressing and releasing the mouse, the click
// would be lost, so while a button is down, drawing waits.
let held = null, release;
function letGo() {
  clearTimeout(release);
  release = setTimeout(() => { const waiting = held ?? []; held = null; for (const draw of waiting) draw(); });
}
addEventListener("pointerdown", () => { held ??= new Set(); clearTimeout(release); release = setTimeout(letGo, 1500); }, true);
for (const e of ["pointerup", "pointercancel"]) addEventListener(e, letGo, true);
// A <select> may keep the release to itself. A text field changes when the press leaves it, and the button is still down then.
addEventListener("change", (e) => e.target.matches("select") && letGo(), true);
const waits = (draw) => { held?.add(draw); return held !== null; };

/** Each extension under the app it extends, where that one is here. */
const hosted = (a) => a.extends && apps.some((b) => b.id === a.extends.app && !b.extends);
/** What an app is under in the sidebar. An extension goes with the app that it's under. */
const groupOf = (a) => (hosted(a) ? apps.find((b) => b.id === a.extends.app) : a).display?.group ?? "";
/** Those without a group come first. */
const nested = () => apps.filter((a) => !hosted(a)).sort((a, b) => groupOf(a).localeCompare(groupOf(b))).flatMap((a) => [a, ...apps.filter((b) => hosted(b) && b.extends.app === a.id)]);

const AS_TEXT = ["file", "logs"];
const LABEL = { stopped: "Stopped", starting: "Starting", stopping: "Stopping", running: "Running", failed: "Stopped with an error" };

/** What the strip has no room for shows when the mouse rests on an icon. */
const says = (a) => [a.name, LABEL[a.status.state], view.windowsOf(a.id).some((w) => w.stays && w.place === "own") && "In its own window", internet.shared(a.id) && "On the internet"].filter(Boolean).join(" · ");

/** The dot that says how an app is. One that's stopped has none. */
const TONE = { running: "ok", failed: "bad", starting: "wait", stopping: "wait" };
const dot = (a) => h("i", { class: `ui-dot ui-is-${TONE[a.status.state] ?? "off"}`, role: "img", "aria-label": LABEL[a.status.state], "data-state": a.status.state });

function renderSide() {
  if (waits(renderSide)) return;
  /** Over the first app of a group. Folded, it's a line, and its name shows when the mouse rests there. */
  const over = (group) => h("li", { class: "group", role: "presentation", title: folded ? group : null }, h("h2", { class: "ui-label ui-wide" }, group));
  const row = (a, i, all) => [groupOf(a) !== (i ? groupOf(all[i - 1]) : "") && over(groupOf(a)), h("li", {}, h("button", { type: "button", class: `ui-item ${a.status.state}${hosted(a) ? " extension" : ""}`, "aria-current": !page && a.id === current, "data-app": a.id, "data-key": `app/${a.id}`, title: says(a), onclick: () => visit(a.id) },
    art.keep("side", a), h("span", { class: "ui-item-text" }, a.name), view.windowsOf(a.id).some((w) => w.stays && w.place === "own") && icon("out"), internet.shared(a.id) && icon("globe"), h("small", { "data-memory": a.id }), dot(a)))];
  const behind = backups.late(apps).length > 0 && "Some backups fail";
  const cell = settings.updates()?.offer, newer = apps.filter((a) => a.newer).length, news = newer === 1 ? "1 app has a new version" : `${newer} apps have a new version`;
  const go = (name, drawing, label, wrong, note) => h("li", {}, h("button", { type: "button", class: "ui-item", "data-page": name, "data-key": `page/${name}`, "aria-current": page === name, title: [label, wrong, name === "settings" && cell && `Cell ${cell.version} is out`].filter(Boolean).join(" · "), onclick: () => turnTo(name) }, icon(drawing), h("span", { class: "ui-item-text" }, label), wrong && h("i", { class: "ui-dot ui-is-wait", role: "img", "aria-label": wrong }), note));
  keepFocus($("side"), () => $("side").replaceChildren(
    h("header", {}, h("h1", { class: "ui-title ui-grow ui-wide" }, hello.name ?? "Cell"), glyph("plus", "Add app", () => addDialog()), glyph("side", folded ? "Open the sidebar" : "Fold the sidebar", null, { "data-ui-fold": "", "data-key": "fold" })),
    h("nav", { "aria-label": "Apps" }, h("ul", { class: "ui-list" }, nested().map(row))),
    h("footer", {}, h("small", { id: "total", class: "ui-wide" }), h("ul", { class: "ui-list" }, go("market", "shop", "Marketplace", null, newer > 0 && h("span", { class: "count", title: news, "aria-label": news, role: "img" }, newer)), go("settings", "gear", "Settings", behind, cell && [h("small", { class: "note" }, `${cell.version} is out`), !behind && h("i", { class: "ui-dot" })])))));
  renderMemory();
}

function redrawAccounts() {
  if (page === "settings") settings.redrawConnections();
  else if (!page) setup && tab === "reach" ? render() : renderHead();
}

/** Draws a part of the page again, and gives the keyboard back to what had it there. */
function keepFocus(at, draw) {
  const key = document.hasFocus() && at.contains(document.activeElement) && document.activeElement.dataset.key;
  draw();
  if (key) at.querySelector(`[data-key="${CSS.escape(key)}"]`)?.focus({ preventScroll: true });
}

/** Only the numbers. Drawing the whole sidebar every few seconds would take a name away while it shows. */
function renderMemory() {
  const up = apps.filter((a) => a.status.state === "running"), total = Object.values(memory).reduce((a, b) => a + b, 0);
  for (const at of document.querySelectorAll("[data-memory]")) {
    const id = at.dataset.memory, stay = running(id) ? 0 : kept.filter((k) => k.app === id).length;
    at.textContent = running(id) && memory[id] ? bytes(memory[id]) : stay ? (stay === 1 ? "1 container" : `${stay} containers`) : "";
  }
  if ($("total")) $("total").textContent = up.length ? `${up.length} running${total ? `, ${bytes(total)}` : ""}` : "";
}

/** The shell folds it, and this keeps how it was left. */
$("shell").addEventListener("ui-fold", async (e) => {
  folded = e.detail.folded;
  // After a click the app has the keyboard, as it does after any other click here.
  if (!document.querySelector("[data-key=fold]:focus-visible")) view.wantFocus();
  render();
  await invoke("fold", { folded });
});

/** What's wrong with an app now. */
const wrong = (app, doc) => doc.notice ?? (app.status.state === "failed" ? app.status.reason : null);

function renderMain() {
  if (page) return $("main").replaceChildren(...PAGES[page].draw());
  const app = apps.find((a) => a.id === current), doc = open.get(current);
  if (!app || !doc) {
    return $("main").replaceChildren(bar(), empty(apps.length ? "Choose an app" : "No apps yet", "An app is a folder with an app.json. Each one runs in its own workerd process, so you can add one while others run.",
      h("div", { class: "ui-row" }, button("Browse the marketplace", () => turnTo("market"), { class: "ui-main" }), button("Add app", () => addDialog()), button("New app", () => addDialog("new")))));
  }
  const id = app.id;
  if (!setup) $("main").replaceChildren(h("header", { id: "bar" }), h("div", { id: "problem" }), view.draw(app, doc, wrong(app, doc), does));
  else {
    const asText = tab === "logs" ? logsView(id) : tab === "file" || doc.broken ? fileView(id) : null;
    const tabs = h("ui-tabs", { id: "tabs", selected: tab, "onui-select": (e) => {
      if (AS_TEXT.includes(e.detail.value) || leaveText(doc)) return settle(e.detail.value);
      e.target.selected = tab;
      renderSave();
    } }, h("div", { role: "tablist", "aria-label": `Settings of ${app.name}` }, Object.entries(TABS).filter(([k]) => !SOME[k] || tab === k || (doc.app && SOME[k](doc.app))).map(([k, t]) => h("button", { value: k, "data-tab": k, "data-key": `tab/${k}` }, t))));
    $("main").replaceChildren(h("header", { id: "bar" }),
      h("div", { id: "scroll" }, h("div", { class: "column", id: "head" }), h("div", { class: "column", id: "tabrow" }, tabs),
        h("div", { class: `column body${asText ? " fill" : ""}`, "data-part": tab }, (asText ?? views[tab](doc.app, id)).flat(Infinity).filter(Boolean))),
      h("div", { id: "save" }));
  }
  renderHead();
  renderSave();
}

/** What an app's own view can do. */
const does = {
  staying, start: launch, act, settings: settle,
  /** Draws what a click asked for, and gives that app the keyboard. */
  render: () => { view.wantFocus(); render(); },
};

/** What someone is asked about accounts needs of this page. */
const aboutAccounts = {
  act: async (id, what) => { await act(id, what); render(); },
  settings: async () => { await turnTo("settings"); $("connections")?.scrollIntoView({ block: "start" }); },
};

function renderHead() {
  const app = apps.find((a) => a.id === current), doc = open.get(current);
  if (page || !app || !doc) return;
  const id = app.id, s = app.status;
  const sliders = glyph("sliders", `${app.name} settings`, () => (setup ? visit(id) : settle()), { "data-setup": id, "data-key": "setup", "aria-pressed": setup });
  keepFocus($("main"), () => $("bar").replaceWith(bar(art.keep("bar", app), setup
    ? [crumb(app.name, () => visit(id), { "aria-label": `Back to ${app.name}`, "data-key": "back" }), title("Settings")]
    : [title(app.name), h("div", { class: "ui-grow" }, view.strip(app, doc, does)), menus.buttons(app), folders.chooseButton(app, doc, renderChosen, settle), git.updateButton(app, shop), view.out(app, doc, does)], sliders)));
  if (!setup) return $("problem").replaceChildren(...[waiting.notice(id, when), newer(app), ...connections.notices(app, apps, aboutAccounts), view.covers(app, doc) && problem(doc.notice), containers.trouble(troubles[id])].filter(Boolean));
  const head = $("head");
  keepFocus(head, () => head.replaceChildren(...[
    h("div", { class: "top" }, h("h1", { class: "ui-head" }, app.name), h("div", { class: "ui-row" },
      running(id) && button("Restart", () => restartAll(id), { disabled: busy(id) || !!waiting.of(id), title: along(id).length ? `Together with ${along(id).join(", ")}` : null, "data-key": "restart" }),
      running(id) || s.state === "stopping"
        ? button("Stop", () => stop(id), { disabled: busy(id) || !!waiting.of(id), "data-key": "stop" })
        : button("Start", () => launch(id), { class: "ui-main", disabled: busy(id), "data-key": "start" }),
      git.updateButton(app, shop),
      button("Remove", () => removeDialog(app, () => visit(apps[0]?.id ?? null)), { class: "ui-plain", "data-key": "remove" }))),
    h("p", { class: "where" }, dot(app), h("span", {}, s.state === "running" ? `Running on port ${s.port}` : LABEL[s.state]), h("code", { class: "ui-mono", title: app.dir }, app.git ? `${app.at} · ${git.shortly(app.git.address)}` : app.dir)),
    waiting.notice(id, when),
    newer(app),
    ...connections.notices(app, apps, aboutAccounts),
    staying(id) && h("div", { class: "ui-row" }, h("span", { class: "ui-soft" }, staying(id).says), button("Stop that too", staying(id).end, { "data-key": "stop-kept" })),
    problem(wrong(app, doc)),
    tab !== "containers" && containers.trouble(troubles[id]),
  ].filter(Boolean)));
}

/** For news about running apps. It leaves the forms alone, so what's being typed stays. */
function renderStatus() {
  if (waits(renderStatus)) return;
  if (page || !$("head") && !$("stage")) return page ? renderSide() : render();
  renderSide();
  renderHead();
  renderSave();
  renderInternet();
  $("installed")?.replaceWith(installed(open.get(current).app, current));
  const app = apps.find((a) => a.id === current), doc = open.get(current);
  $("stage")?.replaceWith(view.draw(app, doc, wrong(app, doc), does));
  sync();
}

function renderSave() {
  const doc = open.get(current), at = $("save");
  if (!at || !doc) return;
  if (!dirty(doc) && !doc.problem) return at.replaceChildren();
  at.replaceChildren(h("div", { class: "save" },
    h("p", { class: doc.problem ? "ui-bad" : null, role: "status" }, doc.problem ?? "Not saved yet"),
    dirty(doc) && button("Discard", async () => { await load(current); render(); }),
    dirty(doc) && button(running(current) ? "Save and restart" : "Save", () => save(current, running(current)), { class: "ui-main", disabled: !!doc.problem })));
}

/** What was drawn last: which page, and which tab of it. */
let shows = [];
function render() {
  if (waits(render)) return;
  const active = document.activeElement, key = $("main").contains(active) && active.dataset.key, scroll = $("scroll")?.scrollTop, was = shows;
  const caret = key && active.selectionStart != null ? [active.selectionStart, active.selectionEnd] : null, list = opened();
  renderSide();
  renderMain();
  // Another tab starts under the tabs, and another page at its top.
  const at = $("scroll"), now = [page, current, setup], same = now.every((x, i) => x === was[0]?.[i]);
  shows = [now, tab];
  if (at && scroll && same) at.scrollTop = tab === was[1] ? scroll : Math.min(scroll, $("head")?.offsetHeight ?? 0);
  $("shell").toggleAttribute("data-scrolled", at?.scrollTop > 2);
  if (list) reopen(list);
  const again = key && document.querySelector(`[data-key="${CSS.escape(key)}"]`);
  if (again) {
    again.focus({ preventScroll: true });
    if (caret) try { again.setSelectionRange(...caret); } catch { /* not a text field */ }
  }
  sync();
}

function sync() {
  // Nothing is left of the page once Cell has stopped.
  if (!$("shell")) return;
  const app = !page && apps.find((a) => a.id === current), doc = app && open.get(current);
  // An app has all the room to the window's edges. Cell's own pages are a sheet with the ground around it.
  $("shell").classList.toggle("covered", !!doc && !setup && view.covers(app, doc));
  view.sync(app || null, doc);
  if (app && !setup && doc && view.covers(app, doc)) microphone.offer(app);
}
addEventListener("resize", sync);
// A dialog opens from many places, and the app over the stage would cover it.
new MutationObserver(sync).observe(document.body, { childList: true });

// --- Dialogs ---

const added = async (id) => {
  await refresh();
  await visit(id);
};
/** Every way to get another app: from the marketplace, from a folder, from Git, or a new one. */
function addDialog(way = "folder") {
  const name = h("input", { class: "ui-input", autocomplete: "off" }), named = field("Name", name);
  const label = { folder: "The app.json of an app or extension, or its folder", git: "The address of a repository", new: "Make its folder in" }, yes = { folder: "Add", git: "Continue", new: "Create" };
  const like = { folder: "/path/to/app.json", git: "https://github.com/someone/app", new: "/path/to/folder" };
  const turn = (to) => {
    way = to;
    named.hidden = way !== "new";
    name.required = way === "new";
    const at = dialog(), dir = at.querySelector(".pick input"), browse = at.querySelector(".pick .ui-button");
    if (browse) browse.hidden = way === "git";
    at.querySelector(".pick label").textContent = label[way];
    at.querySelector("footer .ui-main").textContent = yes[way];
    dir.placeholder = like[way];
    (way === "new" ? name : dir).focus();
  };
  const shopping = h("button", { type: "button", class: "ui-item shopping", onclick: async () => { closeDialog(); await turnTo("market"); } },
    icon("shop"), h("span", { class: "ui-item-text" }, "Marketplace", h("small", {}, "Apps and extensions from your sources")), icon("right"));
  const done = async (next) => {
    if (typeof next === "function") return next();
    await added(next);
    if (way === "new") await launch(next);
  };
  folderForm({ title: "Add an app", top: [shopping, oneOf("How", [["folder", "From a folder"], ["git", "From Git"], ["new", "New app"]], way, turn)], extra: named, label: label[way], action: yes[way], appFile: () => way !== "new", then: done, run: async (dir) => {
    if (way === "new") return invoke("create", { dir, name: name.value });
    if (way === "git") return () => git.look(dir, shop);
    const found = await invoke("look", { dir });
    return apps.some((a) => a.id === found.id) ? invoke("add", { dir }) : () => installDialog(found);
  } });
  turn(way);
}

/** An app or extension says what it adds and what it can reach before it's in. It starts right after, unless it
* needs secrets first. */
function installDialog(x) {
  const app = apps.find((a) => a.id === x.extends?.app), own = !market.isExtension(x), waits = own && x.secrets.length > 0, comes = market.bringing(x, x.brings, shop);
  ask({
    title: own ? `Add ${x.name}?` : `Install ${x.name}${app ? ` in ${app.name}` : x.kinds.length ? " in Cell" : ""}?`,
    say: waits ? "It asks for secrets, so it doesn't start yet. Fill them in, then press Start." : app || !x.extends ? null : `It extends ${x.extends.app}, which isn't here. It can run, but it adds nothing until that app is added.`,
    more: [market.reach(x, app, true), comes.draw()],
    yes: market.runs(x) ? `Run this and ${own ? "add" : "install"}` : waits ? "Add" : own ? "Add and start" : "Install",
    then: async () => {
      if (own) {
        if (!(await git.gets(x))) return;
        await added(await invoke("add", { dir: x.dir }));
        // They say themselves why one doesn't start.
        await (waits ? settle("secrets") : launch(x.id));
        await install(comes.chosen());
        return renderStatus();
      }
      const up = await install([x]);
      if (up === null) return;
      await select(up && app && current === app.id ? app.id : x.id);
    },
  });
}
/** Adds these to the list. An extension starts too, since it has no window that someone would open. Gives back whether
 * the last of those did, and nothing when a program that one needs didn't come: then none of them is added. */
async function install(found) {
  let up = true;
  for (const x of found) if (!(await git.gets(x))) return null;
  try {
    for (const x of found) {
      await invoke("add", { dir: x.dir });
      await refresh();
      await load(x.id);
      if (market.isExtension(x)) up = await start(x.id);
    }
  } finally { await refresh(); }
  return up;
}
async function removeDialog(app, then) {
  const goes = app.git ? await git.removal(app) : "It stops and leaves this list. Its folder and its data stay where they are.";
  const users = apps.filter((a) => a.shares.some((s) => app.kinds.some((k) => k.from === s.from))).map((a) => a.name);
  const folders = app.containers ? await invoke("volumes", { id: app.id }) : [];
  let volumes = false;
  ask({
    more: [folders.length > 0 && check("remove/volumes", `Also delete what its containers keep, ${bytes(folders.reduce((n, [, , b]) => n + b, 0))}`, false, (on) => { volumes = on; }, { hint: `${[...new Set(folders.map(([s]) => s))].join(" and ")}. That can't be undone.` })].filter(Boolean),
    title: `Remove ${app.name}?`, say: `${goes}${Object.entries(app.installed).map(([program, command]) => ` ${program} stays on this computer too: ${command} installed it.`).join("")}${users.length ? ` What it gives ${users.join(", ")} stops working until it's back.` : ""}`, yes: "Remove",
    then: async () => { await invoke("forget", { id: app.id, volumes }); open.delete(app.id); await refresh(); await then(); },
  });
}

// --- What the running apps say ---

/** Someone may have edited the file elsewhere. */
async function reread() {
  const id = current, doc = open.get(id);
  if (!doc || dirty(doc) || document.activeElement?.matches("input, textarea, select, .choices *")) return;
  if ((await invoke("read", { id }).catch(() => doc.base)) !== doc.base) { await load(id); render(); }
}
await listen("status", async ({ payload: [id, s] }) => {
  const app = apps.find((a) => a.id === id);
  if (!app) return;
  app.status = s;
  // It may have started again because its file was saved.
  if (id === current && s.state === "running" && setup) await reread();
  if (id !== current || tab !== "storage") {
    renderStatus();
    return id === current && ({ workers: renderGoing, queues: renderInside, services: renderInside, containers: renderLive })[tab]?.();
  }
  await refreshTab();
  render();
});
/** Draws at once, or when the dialog that's open has gone. */
const whenClear = (draw) => (dialog() ? dialog().addEventListener("close", () => setTimeout(() => whenClear(draw)), { once: true }) : draw());
/** Apps came, went or changed version, or there is a newer one. */
await listen("apps", async () => {
  const had = new Map(apps.map((a) => [a.id, a.dir]));
  await refresh();
  for (const a of apps) if (open.has(a.id) && had.get(a.id) !== a.dir) await load(a.id);
  await view.load();
  if (page === "market") whenClear(render); else if (setup && tab === "folders") renderChosen(); else renderStatus();
  renderDisplay();
});
/** A list in Git was looked at again. */
await listen("market", async () => {
  if (page !== "market") return;
  await market.again();
  whenClear(render);
});
await listen("schedules", ({ payload: id }) => id === current && tab === "workers" && renderGoing());
/** An app is about to stop, and is in the middle of something. */
const lookWaiting = async () => {
  await waiting.load();
  waiting.show(when);
  if (!page) renderStatus();
};
await listen("waiting", lookWaiting);
// Something is shared, or no longer, or its tunnel has news.
/** An account was linked or unlinked, or a sign-in goes on. */
await listen("connections", async () => {
  await connections.load();
  if (waits(redrawAccounts)) return;
  redrawAccounts();
});
await listen("outside", async () => {
  await internet.load();
  if (page === "settings") settings.redraw();
  if (waits(renderStatus)) return;
  renderInternet();
  renderSide();
});
// An image is ready, or Docker came or went.
await listen("containers", async ({ payload: id }) => {
  await lookForTroubles();
  const doc = open.get(id);
  if (doc) doc.containers = await invoke("containers", { id });
  if (id === current && !page) renderStatus();
  if (id === current && tab === "containers") $("live")?.replaceWith(containers.live(doc.containers, aboutContainers()));
});
// An app's page wants the microphone.
await listen("microphone", async () => { await microphone.load(); sync(); });
// A window opened, closed, moved or has a new title.
await listen("windows", async () => {
  await view.load();
  renderStatus();
});
// A backup starts or ends.
await listen("backup", async ({ payload: id }) => {
  if (!page && setup && tab === "backups" && id === current) return backups.look(id, renderBackups);
  await backups.load();
  if (!waits(renderSide)) renderSide();
});
// An app's menus changed, or an app with menus came or went. The desktop window shows those itself.
if (!desktop) {
  const again = async () => { await menus.load(); renderStatus(); };
  await listen("menus", again);
  await listen("status", again);
  await listen("notice", ({ payload }) => menus.notice(payload, () => visit(payload.app, payload.window)));
  await listen("notice-over", ({ payload }) => menus.over(payload));
}
/** An app asks for one of its windows, and it's inside. */
await listen("wanted", async ({ payload: [id, name] }) => {
  await view.load();
  await visit(id, name);
});
await listen("log", ({ payload: [id, line] }) => {
  const doc = open.get(id);
  if (!doc || (doc.logs.at(-1)?.n ?? 0) >= line.n) return;
  doc.logs.push(line);
  if (doc.logs.length > 2000) doc.logs.shift();
  const box = $("log");
  if (id !== current || !box) return;
  if (doc.logs.length === 1) box.replaceChildren();
  box.append(logLine(line));
  if (box.childElementCount > 2000) box.firstElementChild.remove();
});
setInterval(async () => {
  memory = await invoke("memory");
  renderMemory();
  await lookForTroubles();
}, 3000);
// A queue changes all the time, so this looks rather than listens.
setInterval(() => { if (setup && !page && ["queues", "services"].includes(tab) && running(current) && !held) renderInside(); }, 1500);
// Nor does anyone say when a pass is used.
setInterval(async () => { if (setup && !page && tab === "internet" && !held) { await refreshTab(); renderInternet(); } }, 3000);
setInterval(() => { if (setup && !page && tab === "containers" && !held) renderLive(); }, 2000);
// How far a backup is.
setInterval(() => { if (setup && !page && tab === "backups" && backups.busy(current)) backups.look(current, renderBackups); }, 1500);
window.addEventListener("focus", reread);

hello = await invoke("hello");
if (hello.name) document.title = `${hello.name} · Cell`;
await Promise.all([refresh(), internet.load(), microphone.load(), settings.loadUpdates(), connections.load()]);
await backups.load();
$("shell").folded = folded = await invoke("folded");
memory = await invoke("memory");
await lookForTroubles();
await view.load();
if (!desktop) await menus.load();
/** What comes with an app that a command added, where nobody saw it. */
async function offerBrought(id) {
  if (dialog() || !(await invoke("unseen", { id }))) return;
  const app = apps.find((a) => a.id === id), x = await invoke("look", { dir: app.dir }).catch(() => null), comes = x && market.bringing(x, x.brings, shop);
  if (!comes?.chosen().length || dialog()) return;
  ask({
    title: `Install what comes with ${app.name}?`, more: comes.draw(), yes: "Install", no: "Not now",
    then: async () => { await install(comes.chosen()); renderStatus(); },
  });
}
// An app named on the command line, now or while the manager was open already.
await listen("given", async ({ payload: id }) => {
  if (!id) return;
  await refresh();
  await visit(id);
  await offerBrought(id);
});
await listen("updates", async () => { await settings.loadUpdates(); renderSide(); });
// Some of what happened got lost.
await listen("again", async () => { await Promise.all([refresh(), internet.load(), connections.load()]); await view.load(); await lookWaiting(); });
await select((apps.find((a) => a.id === location.hash.slice(1)) ?? apps[0])?.id ?? null);
if (current) await offerBrought(current);
await lookWaiting();

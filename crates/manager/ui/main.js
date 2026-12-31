import * as cfg from "./config.js";
import { $, ask, button, bytes, field, folderForm, h, invoke, listen } from "./dom.js";
import * as market from "./market.js";
import * as settings from "./settings.js";
import * as view from "./view.js";

const TABS = { app: "App", workers: "Workers", windows: "Windows", services: "Services", extensions: "Extensions", secrets: "Secrets", storage: "Storage", logs: "Logs", file: "app.json" };
let apps = [], memory = {}, current = null, tab = "app";
/** What isn't about one app has the whole of the main part. Each has load() and draw(). */
const PAGES = { market: { title: "Marketplace", load: market.load, draw: () => market.draw(shop) }, settings: { title: "Settings", ...settings } };
let page = null;
/** One open app: the file as read, the version being edited, and what's wrong with it. */
const open = new Map();

const status = (id) => apps.find((a) => a.id === id)?.status ?? { state: "stopped" };
const busy = (id) => ["starting", "stopping"].includes(status(id).state);
const running = (id) => status(id).state === "running";
const text = (doc) => (doc.raw !== null ? doc.raw : cfg.format(cfg.tidy(structuredClone(doc.app))));
const dirty = (doc) => doc.raw !== null ? doc.raw !== doc.base : JSON.stringify(cfg.tidy(structuredClone(doc.app))) !== doc.clean;

async function load(id) {
  const old = open.get(id);
  const doc = { base: "", app: null, raw: null, clean: "", problem: null, notice: old?.notice ?? null, logs: old?.logs ?? [], secrets: {}, typed: old?.typed ?? {}, storage: [] };
  open.set(id, doc);
  try {
    doc.base = await invoke("read", { id });
    try {
      doc.app = JSON.parse(doc.base);
      doc.clean = JSON.stringify(cfg.tidy(structuredClone(doc.app)));
      doc.problem = await invoke("check", { id, text: doc.base });
    } catch (e) { doc.problem = `app.json: ${e.message}`; }
    if (doc.problem) { doc.raw = doc.base; doc.broken = true; }
  } catch (e) { doc.notice = String(e); doc.raw = ""; doc.broken = true; }
  doc.logs = await invoke("logs", { id });
}

async function select(id) {
  [current, page] = [id, null];
  if (id && !open.has(id)) await load(id);
  await refreshTab();
  render();
}

/** From the sidebar: the running app itself, if it has a page to show. */
async function visit(id, name) {
  if (name) view.choose(id, name);
  if (!open.has(id)) await load(id);
  const has = view.known(id, open.get(id).app).length > 0;
  if (has) tab = "app";
  else if (tab === "app") tab = "workers";
  view.wantFocus();
  await select(id);
}

async function turnTo(name, ...what) {
  await PAGES[name].load(...what);
  page = name;
  render();
}

async function refreshTab() {
  const doc = open.get(current);
  if (!doc?.app || doc.broken) return;
  try {
    if (tab === "secrets") doc.secrets = await invoke("secrets", { id: current, names: cfg.secrets(doc.app).map((s) => s.name) });
    if (tab === "storage") doc.storage = await invoke("storage", { id: current });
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
    if (doc) doc.notice = String(e);
    return false;
  } finally { apps = await invoke("apps"); renderStatus(); }
}
const start = (id) => act(id, async () => {
  await invoke("start", { id });
  await view.load();
});
/** Starts an app that someone wants to see. */
const launch = async (id) => {
  const up = await start(id);
  if (up && id === current && view.windowsOf(id).some((w) => w.place === "inside")) {
    tab = "app";
    view.wantFocus();
    render();
  }
};
/** What the marketplace can do with an app. */
const shop = {
  apps: () => apps,
  render: () => render(),
  install: async (found) => { if (!(await install(found))) await visit(found.at(-1).id); },
  remove: (app) => removeDialog(app, render),
  open: async (id) => {
    await visit(id);
    if (tab === "app" && !running(id) && !busy(id)) await launch(id);
  },
};
const stop = (id) => act(id, () => invoke("stop", { id }));
const restart = async (id) => (await stop(id)) && start(id);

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
  apps = await invoke("apps");
  if (again) await restart(id);
  await refreshTab();
  render();
}

// --- Pieces of the page ---

function input(key, value, set, props = {}) {
  return h("input", { "data-key": key, value: value ?? "", spellcheck: "false", autocomplete: "off", onchange: (e) => edit((a) => set(a, e.target.value.trim(), e.target)), ...props });
}
function pick(key, value, options, set, props = {}) {
  const known = options.map((o) => (Array.isArray(o) ? o : [o, o]));
  if (!known.some(([v]) => v === value)) known.unshift([value ?? "", value ? `${value} (missing)` : "Choose…"]);
  const el = h("select", { "data-key": key, onchange: (e) => edit((a) => set(a, e.target.value)), ...props }, known.map(([v, t]) => h("option", { value: v }, t)));
  el.value = value ?? "";
  return el;
}
const removeButton = (what, change) => button("Remove", () => edit(change), { class: "plain", "aria-label": `Remove ${what}` });
const head = (cls, ...names) => h("div", { class: `row ${cls} head` }, names.map((n) => h("span", {}, n)));

const KINDS = { object: "Durable Object", worker: "Worker", service: "Service", secret: "Secret", windows: "App windows", extensions: "Extensions", offered: "From the app it extends", value: "Value" };

function bindingRow(app, worker, name, b) {
  const kind = Object.keys(b)[0], at = `${worker}/b/${name}`;
  const objects = Object.entries(app.workers).flatMap(([w, x]) => Object.keys(x.objects ?? {}).map((c) => (w === worker ? c : `${w}.${c}`)));
  const set = (a, v) => { a.workers[worker].bindings[name] = { [kind]: v }; };
  const props = { "aria-label": `Target of ${name}` };
  const to = {
    object: () => pick(`${at}/to`, b.object, objects, set, props),
    worker: () => pick(`${at}/to`, b.worker, Object.keys(app.workers), set, props),
    service: () => pick(`${at}/to`, b.service, Object.keys(app.services ?? {}), set, props),
    windows: () => h("span", { class: "dim" }, "This app's own windows"),
    extensions: () => pick(`${at}/to`, b.extensions, app.accepts ?? [], set, props),
    offered: () => input(`${at}/to`, b.offered, set, props),
    secret: () => input(`${at}/to`, b.secret, set, props),
    value: () => input(`${at}/to`, cfg.showValue(b.value), (a, v) => set(a, cfg.readValue(v)), props),
  }[kind];
  const first = { object: objects[0] ?? "", worker: Object.keys(app.workers).find((w) => w !== worker) ?? "", service: Object.keys(app.services ?? {})[0] ?? "", secret: name, windows: true, extensions: app.accepts?.[0] ?? "", offered: "", value: "" };
  return h("div", { class: "row binding" },
    input(`${at}/name`, name, (a, v, el) => { if (!cfg.renameKey(a.workers[worker].bindings, name, v)) el.value = name; }, { class: "mono", "aria-label": `Name of binding ${name}` }),
    pick(`${at}/kind`, kind, Object.entries(KINDS), (a, k) => { a.workers[worker].bindings[name] = { [k]: first[k] }; }, { "aria-label": `Kind of ${name}` }),
    to ? to() : h("span", { class: "mono" }, JSON.stringify(b[kind])),
    removeButton(name, (a) => { delete a.workers[worker].bindings[name]; }));
}

function workerSection(app, name, w) {
  const at = (a) => a.workers[name];
  return h("section", { "data-worker": name },
    h("header", {}, h("h3", {}, name), Object.keys(app.workers).length > 1 && removeButton(`worker ${name}`, (a) => { delete a.workers[name]; if (a.entry === name) delete a.entry; })),
    h("div", { class: "grid" },
      field("Name", input(`${name}/name`, name, (a, v, el) => { if (!cfg.renameWorker(a, name, v)) el.value = name; })),
      field("Script", input(`${name}/main`, w.main, (a, v) => { at(a).main = v; }, { class: "mono" })),
      field("Network", pick(`${name}/network`, w.network ?? "public", [["public", "Public internet"], ["all", "Internet and local network"], ["none", "None"]], (a, v) => { at(a).network = v; })),
      field("Compatibility flags", input(`${name}/flags`, (w.compatibilityFlags ?? []).join(" "), (a, v) => { at(a).compatibilityFlags = v.split(/[\s,]+/).filter(Boolean); }, { class: "mono" }))),
    h("h4", {}, "Bindings"),
    Object.keys(w.bindings ?? {}).length > 0 && h("div", { class: "rows" },
      head("binding", "Name in env", "Kind", "Points to", ""),
      Object.entries(w.bindings).map(([k, b]) => bindingRow(app, name, k, b))),
    button("Add binding", () => edit((a) => { const b = (at(a).bindings ??= {}); b[cfg.free(b, "NEW")] = { value: "" }; }), { class: "add", "aria-label": `Add binding to ${name}` }),
    h("h4", {}, "Durable Object classes"),
    Object.keys(w.objects ?? {}).length > 0 && h("div", { class: "rows" },
      head("object", "Class it exports", "Stored under", ""),
      Object.entries(w.objects).map(([c, o]) => h("div", { class: "row object" },
        input(`${name}/o/${c}`, c, (a, v, el) => { if (!cfg.renameObject(a, name, c, v)) el.value = c; }, { class: "mono", "aria-label": `Class ${c}` }),
        h("span", { class: "mono dim" }, o.storageKey ?? `${name}.${c}`),
        removeButton(`class ${c}`, (a) => { delete at(a).objects[c]; })))),
    button("Add class", () => edit((a) => { const o = (at(a).objects ??= {}); o[cfg.free(o, "NewClass")] = {}; }), { class: "add", "aria-label": `Add class to ${name}` }));
}

/** The extensions of an app that are here, running or not. */
function installed(app, id) {
  const says = (x) => [x.extends.adds?.length && `Adds ${x.extends.adds.map(market.called).join(", ")}`, x.uses.length && `Calls ${x.uses.join(", ")}`].filter(Boolean).join(" · ");
  const mine = apps.filter((a) => a.extends?.app === id);
  return h("section", { id: "installed" }, h("h3", {}, "Installed"),
    mine.length ? h("div", { class: "rows" }, mine.map((x) => h("div", { class: "row installed", "data-extension": x.id },
      h("i", { class: `dot ${x.status.state}`, title: x.status.state }),
      h("span", {}, x.name, h("br"), h("small", {}, says(x))),
      button("Details", () => select(x.id), { class: "plain", "aria-label": `Details of ${x.name}` }),
      running(x.id) ? button("Stop", () => stop(x.id), { "aria-label": `Stop ${x.name}` }) : button("Start", () => start(x.id), { disabled: busy(x.id), "aria-label": `Start ${x.name}` }))))
      : h("p", { class: "dim" }, app.accepts?.length ? "None yet." : "This app doesn't accept extensions. Add a point below, and a binding of the kind Extensions to the worker that uses it."),
    app.accepts?.length > 0 && button("Install extension", addDialog, { class: "add" }),
    app.accepts?.length > 0 && button("Find one in the marketplace", () => turnTo("market", "extensions"), { class: "add plain" }));
}

const views = {
  workers: (app) => [
    h("section", {}, h("div", { class: "grid" },
      field("App name", input("app/name", app.name, (a, v) => { a.name = v; })),
      field("Answers the windows", pick("app/entry", app.entry ?? (Object.keys(app.workers).length === 1 ? Object.keys(app.workers)[0] : ""), Object.keys(app.workers), (a, v) => { a.entry = v; })),
      field("Compatibility date", input("app/date", app.compatibilityDate, (a, v) => { a.compatibilityDate = v; })),
      field("Who can call it", pick("app/access", app.access ?? "windows", [["windows", "Only its own windows"], ["local", "Anything on this computer"]], (a, v) => { a.access = v; })),
      field("Port", input("app/port", app.port, (a, v) => { a.port = /^\d+$/.test(v) ? +v : v || undefined; }, { placeholder: "Any free port" })))),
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
          field("Path", input(`w/${n}/path`, w.path ?? "/", (a, v) => { at(a).path = v || "/"; }, { class: "mono" })),
          field("Width", input(`w/${n}/width`, w.width, size("width"), { placeholder: "900" })),
          field("Height", input(`w/${n}/height`, w.height, size("height"), { placeholder: "700" })),
          h("label", { class: "check" }, h("input", { type: "checkbox", "data-key": `w/${n}/open`, checked: w.open !== false, onchange: (e) => edit((a) => { at(a).open = e.target.checked; }) }), h("span", {}, "Opens with the app"))));
    }),
    button("Add window", () => edit((a) => { const w = (a.windows ??= {}); w[cfg.free(w, "window")] = { path: "/" }; })),
  ],

  services: (app) => [
    ...Object.entries(app.services ?? {}).map(([n, s]) => h("section", {},
      h("header", {}, h("h3", {}, n), removeButton(`service ${n}`, (a) => { delete a.services[n]; })),
      h("div", { class: "grid" },
        field("Name", input(`s/${n}/name`, n, (a, v, el) => { if (!cfg.renameService(a, n, v)) el.value = n; })),
        field("Program", input(`s/${n}/program`, s.command[0], (a, v) => { a.services[n].command[0] = v; }, { class: "mono" })),
        field("Arguments, separated by spaces", input(`s/${n}/args`, s.command.slice(1).join(" "), (a, v) => { a.services[n].command.splice(1, Infinity, ...v.split(/\s+/).filter(Boolean)); }, { class: "mono" }))))),
    button("Add service", () => edit((a) => { const s = (a.services ??= {}); s[cfg.free(s, "service")] = { command: ["./program"] }; })),
    h("p", { class: "hint" }, "A service is a native program that starts with the app and answers HTTP on a Unix socket. Only workers with a binding to it can call it."),
  ],

  extensions: (app, id) => {
    const workers = Object.keys(app.workers), e = app.extends;
    const itself = h("section", {}, h("h3", {}, "This app as an extension"),
        e ? [
          h("div", { class: "grid" }, field("Extends", pick("x/app", e.app, apps.filter((a) => a.id !== id).map((a) => [a.id, a.name]), (a, v) => { a.extends.app = v; }))),
          h("div", { class: "rows adds" }, e.adds?.length > 0 && head("adds", "Adds to", "Answered by", "What the app is told, as JSON", ""),
            (e.adds ?? []).map((x, i) => h("div", { class: "row adds" },
              input(`x/adds/${i}/to`, x.to, (a, v) => { a.extends.adds[i].to = v; }, { class: "mono", "aria-label": `Point ${i + 1}` }),
              pick(`x/adds/${i}/worker`, x.worker, workers, (a, v) => { a.extends.adds[i].worker = v; }, { "aria-label": `Worker ${i + 1}` }),
              input(`x/adds/${i}/info`, x.info === undefined ? "" : cfg.showValue(x.info), (a, v) => { a.extends.adds[i].info = cfg.readValue(v); }, { class: "mono", "aria-label": `Info ${i + 1}` }),
              removeButton(`addition ${i + 1}`, (a) => { a.extends.adds.splice(i, 1); })))),
          h("div", { class: "buttons" },
            button("Add an addition", () => edit((a) => { (a.extends.adds ??= []).push({ to: apps.find((b) => b.id === e.app)?.accepts[0] ?? "point", worker: workers[0] }); }), { class: "add" }),
            button("Make it an app of its own", () => edit((a) => { delete a.extends; }), { class: "add plain" })),
        ] : button("Make it an extension", () => edit((a) => { a.extends = { app: apps.find((b) => b.id !== id)?.id ?? "", adds: [] }; }), { class: "add" }));
    return [
      e && itself,
      installed(app, id),
      h("section", {}, h("h3", {}, "Points where extensions can add something"),
        h("div", { class: "rows" }, (app.accepts ?? []).map((p) => h("div", { class: "row point" },
          input(`x/point/${p}`, p, (a, v, el) => { if (!cfg.renamePoint(a, p, v)) el.value = p; }, { class: "mono", "aria-label": `Point ${p}` }),
          removeButton(`point ${p}`, (a) => { a.accepts = a.accepts.filter((q) => q !== p); })))),
        button("Add point", () => edit((a) => { const l = (a.accepts ??= []); l.push(cfg.free(Object.fromEntries(l.map((p) => [p, 1])), "point")); }), { class: "add" })),
      h("section", {}, h("h3", {}, "What extensions can call"),
        h("div", { class: "rows" }, Object.entries(app.offers ?? {}).map(([n, w]) => h("div", { class: "row offer" },
          input(`x/offer/${n}`, n, (a, v, el) => { if (!cfg.renameKey(a.offers, n, v)) el.value = n; }, { class: "mono", "aria-label": `Offer ${n}` }),
          pick(`x/offer/${n}/to`, w, workers, (a, v) => { a.offers[n] = v; }, { "aria-label": `Worker for ${n}` }),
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
        const el = h("input", { type: "password", "data-key": `secret/${name}`, autocomplete: "off", "aria-label": `New value for ${name}`, value: doc.typed[name] ?? "", oninput: () => { doc.typed[name] = el.value; }, onkeydown: (e) => e.key === "Enter" && put(name, el) });
        return h("div", { class: "row secret" },
          h("span", {}, h("code", {}, name), h("br"), h("small", {}, by.join(", "))),
          h("span", { class: doc.secrets[name] ? "" : "dim" }, doc.secrets[name] ? "Set" : "Not set"), el,
          button("Save", () => put(name, el), { "aria-label": `Save ${name}` }),
          button("Delete", async () => { await act(id, () => invoke("delete_secret", { id, name })); await refreshTab(); render(); }, { class: "plain", disabled: !doc.secrets[name], "aria-label": `Delete ${name}` }));
      })) : h("p", {}, "No worker asks for a secret. Add a binding of the kind Secret to one."),
      h("p", { class: "hint" }, "Values are kept in this computer's keychain, not in app.json. A running app gets a new value when it restarts."),
    ];
  },

  storage: (_, id) => {
    const list = open.get(id).storage;
    return list.length ? [
      h("table", {}, h("tr", {}, h("th", {}, "Class"), h("th", { class: "num" }, "Objects"), h("th", { class: "num" }, "Size"), h("th", {}, "Folder")),
        list.map((s) => h("tr", {}, h("td", {}, h("code", {}, s.class), h("br"), h("small", {}, s.worker)), h("td", { class: "num" }, String(s.objects)), h("td", { class: "num" }, bytes(s.bytes)), h("td", {}, h("code", { class: "dim" }, s.folder))))),
      h("p", { class: "hint" }, "Each object is one SQLite file. Removing an app from the manager leaves them here."),
    ] : [h("p", {}, "This app has no Durable Object classes.")];
  },
};

const logLine = (l) => h("div", { class: l.source === "host" ? "host" : "" }, h("b", {}, l.source), h("span", {}, l.text));

function logsView(id) {
  const box = h("div", { class: "log", id: "log" }, open.get(id).logs.map(logLine));
  if (!open.get(id).logs.length) box.append(h("p", { class: "dim" }, "Nothing yet. What the workers print with console.log shows here."));
  queueMicrotask(() => { box.scrollTop = box.scrollHeight; });
  const show = () => act(id, () => invoke("reveal", { what: { log: id } }));
  return h("div", { class: "body fill" }, h("div", { class: "bar" }, h("p", { class: "dim" }, "Since the manager opened. Settings says where logs are saved."), button("Show file", show)), box);
}

function fileView(id) {
  const doc = open.get(id);
  let wait;
  const area = h("textarea", { class: "file", "data-key": "file", spellcheck: "false", "aria-label": "app.json", oninput: () => {
    doc.raw = area.value;
    clearTimeout(wait);
    wait = setTimeout(async () => { doc.problem = await invoke("check", { id, text: doc.raw }); renderSave(); }, 200);
  } });
  area.value = doc.raw ?? (dirty(doc) ? text(doc) : doc.base);
  const show = button("Show the workerd config", async () => {
    const made = await invoke("generated", { id });
    ask({ title: "workerd config", code: made ?? "It's made when the app starts.", no: "Close" });
  });
  return h("div", { class: "body fill" }, h("div", { class: "bar" }, h("p", { class: "dim" }, "The same file, as text."), show), area);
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
for (const e of ["pointerup", "pointercancel", "change"]) addEventListener(e, letGo, true);
const waits = (draw) => { held?.add(draw); return held !== null; };

/** Each extension under the app it extends, where that one is here. */
const hosted = (a) => a.extends && apps.some((b) => b.id === a.extends.app && !b.extends);
const nested = () => apps.filter((a) => !hosted(a)).flatMap((a) => [a, ...apps.filter((b) => hosted(b) && b.extends.app === a.id)]);

function renderSide() {
  if (waits(renderSide)) return;
  const total = Object.values(memory).reduce((a, b) => a + b, 0), up = apps.filter((a) => a.status.state === "running").length;
  $("side").replaceChildren(
    h("h1", {}, "Apps"),
    h("nav", {}, nested().map((a) => h("button", { type: "button", class: hosted(a) ? "extension" : null, "aria-current": !page && a.id === current, "data-app": a.id, title: a.status.state, onclick: () => visit(a.id) },
      h("i", { class: `dot ${a.status.state}` }), h("span", {}, a.name, view.windowsOf(a.id).some((w) => w.stays && w.place === "own") && h("i", { class: "out", title: "In its own window" })), h("small", {}, a.status.state === "running" && memory[a.id] ? bytes(memory[a.id]) : "")))),
    h("footer", {},
      up > 0 && h("small", {}, `${up} running${total ? `, ${bytes(total)}` : ""}`),
      h("div", {}, button("Add app", addDialog), button("New app", newDialog)),
      Object.entries(PAGES).map(([k, p]) => button(p.title, () => turnTo(k), { class: "page", "aria-current": page === k, "data-page": k }))));
}

const LABEL = { stopped: "Stopped", starting: "Starting", stopping: "Stopping", failed: "Stopped with an error" };

function renderMain() {
  if (page) return $("main").replaceChildren(PAGES[page].draw());
  const app = apps.find((a) => a.id === current), doc = open.get(current);
  if (!app || !doc) {
    return $("main").replaceChildren(h("div", { class: "empty" },
      h("h2", {}, apps.length ? "Choose an app" : "No apps yet"),
      h("p", { class: "dim" }, "An app is a folder with an app.json. Each one runs in its own workerd process, so you can add one while others run."),
      h("div", {}, button("Browse the marketplace", () => turnTo("market"), { class: "main" }), button("Add app", addDialog), button("New app", newDialog))));
  }
  const id = app.id;
  const body = tab === "app" ? view.draw(app, doc, { start: launch, act, render: watch }) : tab === "logs" ? logsView(id) : tab === "file" || doc.broken ? fileView(id) : h("div", { class: "body" }, views[tab](doc.app, id).filter(Boolean));
  $("main").replaceChildren(h("header", { id: "head" }), h("div", { id: "problem" }), body, h("div", { id: "save" }));
  renderHead();
  renderSave();
}

/** Draws what a click in the App tab asked for, and gives that app the keyboard. */
function watch() {
  view.wantFocus();
  render();
}

function renderHead() {
  const app = apps.find((a) => a.id === current), doc = open.get(current), at = $("head");
  if (!at || !app || !doc) return;
  const id = app.id, s = app.status;
  const problem = doc.notice ?? (s.state === "failed" ? s.reason : null);
  const w = running(id) ? view.selected(id, doc.app) : null;
  at.replaceChildren(
    h("div", { class: "top" },
      h("div", {}, h("h2", {}, app.name), h("small", { title: app.dir }, (s.state === "running" ? `Running on port ${s.port}` : LABEL[s.state]) + ` · ${app.dir}`)),
      w?.place === "inside" && button("Open in new window", () => act(id, () => invoke("place_window", { id, name: w.name, place: "own" }))),
      w?.place === "own" && button("Bring back inside", async () => { await act(id, () => invoke("place_window", { id, name: w.name, place: "inside" })); await visit(id, w.name); }),
      running(id) && button("Restart", () => restart(id)),
      running(id) || s.state === "stopping"
        ? button("Stop", () => stop(id), { disabled: busy(id) })
        : button("Start", () => launch(id), { class: "main", disabled: busy(id) }),
      button("Remove", () => removeDialog(app, () => select(apps[0]?.id ?? null)), { class: "plain" })),
    h("div", { class: "tabs", role: "tablist" }, Object.entries(TABS).map(([k, t]) => h("button", { type: "button", role: "tab", "aria-selected": k === tab, "data-tab": k, onclick: async () => {
      if (!["app", "file", "logs"].includes(k) && !leaveText(doc)) return renderSave();
      tab = k;
      await refreshTab();
      render();
    } }, t))));
  $("problem").replaceChildren(...(problem ? [h("div", { class: "problem", role: "alert" }, problem)] : []));
}

/** For news about running apps. It leaves the forms alone, so what's being typed stays. */
function renderStatus() {
  if (waits(renderStatus)) return;
  if (!$("head")) return page ? renderSide() : render();
  renderSide();
  renderHead();
  renderSave();
  $("installed")?.replaceWith(installed(open.get(current).app, current));
  $("app")?.replaceWith(view.draw(apps.find((a) => a.id === current), open.get(current), { start: launch, act, render: watch }));
  sync();
}

function renderSave() {
  const doc = open.get(current), at = $("save");
  if (!at || !doc) return;
  if (!dirty(doc) && !doc.problem) return at.replaceChildren();
  at.replaceChildren(h("div", { class: "save" },
    h("p", { class: doc.problem ? "bad" : "", role: "status" }, doc.problem ?? "Not saved yet"),
    dirty(doc) && button("Discard", async () => { await load(current); render(); }),
    dirty(doc) && button(running(current) ? "Save and restart" : "Save", () => save(current, running(current)), { class: "main", disabled: !!doc.problem })));
}

function render() {
  if (waits(render)) return;
  const active = document.activeElement, key = active?.dataset?.key, scroll = document.querySelector(".body")?.scrollTop;
  const caret = key && active.selectionStart != null ? [active.selectionStart, active.selectionEnd] : null;
  renderSide();
  renderMain();
  const body = document.querySelector(".body");
  if (body && scroll) body.scrollTop = scroll;
  const again = key && document.querySelector(`[data-key="${CSS.escape(key)}"]`);
  if (again) {
    again.focus({ preventScroll: true });
    if (caret) try { again.setSelectionRange(...caret); } catch { /* not a text field */ }
  }
  sync();
}

function sync() {
  const app = !page && apps.find((a) => a.id === current);
  view.sync(app || null, app && open.get(current));
}
addEventListener("resize", sync);
$("dialog").addEventListener("close", sync);
// It opens from many places, and the app over the stage would cover it.
new MutationObserver(sync).observe($("dialog"), { attributeFilter: ["open"] });

// --- Dialogs ---

const added = async (id) => {
  apps = await invoke("apps");
  await select(id);
};
function addDialog() {
  const then = (next) => (typeof next === "function" ? next() : added(next));
  folderForm({ title: "Add an app or an extension", label: "Its app.json, or the folder that holds it", action: "Add", appFile: true, then, run: async (dir) => {
    const found = await invoke("look", { dir });
    return found.extends && !apps.some((a) => a.id === found.id) ? () => installDialog(found) : invoke("add", { dir });
  } });
}

/** An extension says what it adds and what it can reach before it's in. */
function installDialog(x) {
  const app = apps.find((a) => a.id === x.extends.app);
  ask({
    title: `Install ${x.name}${app ? ` in ${app.name}` : ""}?`,
    say: app ? null : `It extends ${x.extends.app}, which isn't here. It can run, but it adds nothing until that app is added.`,
    more: [market.facts(x, app)],
    yes: "Install",
    then: async () => {
      const up = await install([x]);
      await select(up && app && current === app.id ? app.id : x.id);
    },
  });
}
/** Adds these to the list. An extension starts too, since it has no window that someone would open. */
async function install(found) {
  let up = true;
  try {
    for (const x of found) {
      await invoke("add", { dir: x.dir });
      apps = await invoke("apps");
      await load(x.id);
      if (x.extends) up = await start(x.id);
    }
  } finally { apps = await invoke("apps"); }
  return up;
}
function removeDialog(app, then) {
  ask({
    title: `Remove ${app.name}?`, say: "It stops and leaves this list. Its folder and its data stay where they are.", yes: "Remove",
    then: async () => { await invoke("forget", { id: app.id }); open.delete(app.id); apps = await invoke("apps"); await then(); },
  });
}
function newDialog() {
  const name = h("input", { required: true, "aria-label": "Name", autocomplete: "off" });
  folderForm({ title: "New app", label: "Make its folder in", action: "Create", extra: field("Name", name), run: (dir) => invoke("create", { dir, name: name.value }), then: added });
}

// --- What the running apps say ---

await listen("status", async ({ payload: [id, s] }) => {
  const app = apps.find((a) => a.id === id);
  if (!app) return;
  app.status = s;
  if (id !== current || tab !== "storage") return renderStatus();
  await refreshTab();
  render();
});
// A window opened, closed, moved or has a new title.
await listen("windows", async () => {
  await view.load();
  renderStatus();
});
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
  const end = box.scrollHeight - box.scrollTop - box.clientHeight < 40;
  if (doc.logs.length === 1) box.replaceChildren();
  box.append(logLine(line));
  if (box.childElementCount > 2000) box.firstElementChild.remove();
  if (end) box.scrollTop = box.scrollHeight;
});
setInterval(async () => {
  memory = await invoke("memory");
  renderSide();
}, 3000);
// Someone may have edited the file elsewhere.
window.addEventListener("focus", async () => {
  const id = current, doc = open.get(id);
  if (!doc || dirty(doc) || document.activeElement?.matches("input, textarea, select")) return;
  if ((await invoke("read", { id }).catch(() => doc.base)) !== doc.base) { await load(id); render(); }
});

apps = await invoke("apps");
memory = await invoke("memory");
await view.load();
// An app named on the command line, now or while the manager was open already.
await listen("given", async ({ payload: id }) => { apps = await invoke("apps"); await visit(id); });
await select((apps.find((a) => a.id === location.hash.slice(1)) ?? apps[0])?.id ?? null);

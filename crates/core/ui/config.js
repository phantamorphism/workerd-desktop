// Changes to an app.json that touch more than one place. No page here, so tests can use it as it is.

/** The file's layout: an object or list goes on one line when it fits. */
export function format(value, width = 96) {
  const write = (v, indent, room) => {
    if (v === null || typeof v !== "object") return JSON.stringify(v);
    const list = Array.isArray(v), entries = Object.entries(v).filter(([, x]) => x !== undefined);
    if (!entries.length) return list ? "[]" : "{}";
    const flat = JSON.stringify(v, null, 1).replace(/\n\s*/g, " ");
    const deep = !list && entries.some(([, x]) => x && typeof x === "object" && Object.keys(x).length);
    if (indent && !deep && !/\\n/.test(flat) && flat.length <= room) return list ? flat.replace(/^\[ | \]$/g, (m) => m.trim()) : flat;
    const pad = indent + "  ";
    const lines = entries.map(([k, x]) => {
      const key = list ? "" : `${JSON.stringify(k)}: `;
      return pad + key + write(x, pad, width - pad.length - key.length);
    });
    return `${list ? "[" : "{"}\n${lines.join(",\n")}\n${indent}${list ? "]" : "}"}`;
  };
  return write(value, "", width) + "\n";
}

/** Renames a key and keeps its place. */
export function renameKey(object, from, to) {
  if (!to || from === to || Object.hasOwn(object, to)) return false;
  const entries = Object.entries(object);
  for (const k of Object.keys(object)) delete object[k];
  for (const [k, v] of entries) object[k === from ? to : k] = v;
  return true;
}

const bindings = (app) => Object.entries(app.workers).flatMap(([worker, w]) => Object.values(w.bindings ?? {}).map((b) => ({ worker, b })));
/** The classes that a worker has, without those that are only named for what became of them. */
export const classes = (w) => Object.entries(w.objects ?? {}).filter(([, o]) => !o.state || o.state === "created");
/** What a class was called before, as far as app.json says. */
export function former(app, worker, cls) {
  const said = Object.entries(app.workers).flatMap(([w, x]) => Object.entries(x.objects ?? {}).filter(([c, o]) => (w === worker && o.renamedTo === cls) || (o.transferredTo === worker && c === cls)).map(([c]) => (w === worker ? c : `${w}.${c}`)));
  const key = app.workers[worker].objects[cls].storageKey;
  return key && key !== `${worker}.${cls}` ? [...said, key] : said;
}
const storageKey = (app, worker, cls) => app.workers[worker].objects[cls].storageKey ?? `${worker}.${cls}`;
/** The worker and class that an object binding means. */
export const target = (worker, object) => (object.includes(".") ? object.split(/\.(.*)/s).slice(0, 2) : [worker, object]);

/** Whether a service or a job still needs something from `programs` or `files`. */
function needs(app, field, name) {
  const all = [...Object.values(app.services ?? {}), ...Object.values(app.jobs ?? {})];
  return all.some((s) => (field === "programs" && s.command?.[0] === name) || [...s.command ?? [], ...Object.values(s.env ?? {})].some((part) => part.includes(`{${field === "files" ? "file" : "program"}:${name}}`)));
}

/** Gives a service or a job another program. What app.json says about how to get the one it had goes along. */
export function renameProgram(app, one, to) {
  const from = one.command[0];
  one.command[0] = to;
  if (app.programs && !needs(app, "programs", from)) renameKey(app.programs, from, to);
}

/** Takes away a service or a job, and how to get what only that one needed. */
export function dropCommand(app, list, name) {
  delete app[list][name];
  for (const field of ["programs", "files"]) {
    for (const key of Object.keys(app[field] ?? {})) if (!needs(app, field, key)) delete app[field][key];
    if (app[field] && !Object.keys(app[field]).length) delete app[field];
  }
}

/** Renames a worker. Its stored data stays with it, and whatever pointed at it still does. */
export function renameWorker(app, from, to) {
  const keys = Object.keys(app.workers[from].objects ?? {}).map((c) => [c, storageKey(app, from, c)]), was = new Set(Object.values(app.workers[from].objects ?? {}).map((o) => o.renamedTo));
  if (!renameKey(app.workers, from, to)) return false;
  // One that was renamed or moved here has its data by what's said of the class that it was.
  for (const [name, w] of Object.entries(app.workers)) {
    for (const [c, o] of Object.entries(w.objects ?? {})) if (o.transferredTo === from) { o.transferredTo = to; o.storageKey ??= `${name}.${c}`; was.add(c); }
  }
  for (const [c, key] of keys) if (!was.has(c)) app.workers[to].objects[c].storageKey = key;
  if (app.entry === from) app.entry = to;
  for (const { b } of bindings(app)) {
    if (b.worker === from) b.worker = to;
    if (b.object?.startsWith(`${from}.`)) b.object = to + b.object.slice(from.length);
  }
  for (const [name, worker] of Object.entries(app.offers ?? {})) if (offered(worker) === from) app.offers[name] = typeof worker === "string" ? to : { ...worker, worker: to };
  for (const a of app.extends?.adds ?? []) if (a.worker === from) a.worker = to;
  for (const q of Object.values(app.queues ?? {})) if (q.consumer === from) q.consumer = to;
  return true;
}

/** Renames a class. With `keeps`, it has data already, and app.json says for good where that went, as on Cloudflare. */
export function renameObject(app, worker, from, to, keeps) {
  const own = app.workers[worker].objects, before = own[to];
  // Back to a name that it had.
  if (before?.state === "renamed" && before.renamedTo === from) delete own[to];
  const users = bindings(app).filter(({ worker: w, b }) => b.object && target(w, b.object).join(".") === `${worker}.${from}`);
  if (!renameKey(own, from, to)) {
    if (before && !own[to]) own[to] = before;
    return false;
  }
  for (const o of Object.values(own)) if (o.renamedTo === from) o.renamedTo = to;
  for (const w of Object.values(app.workers)) if (w !== app.workers[worker] && w.objects?.[from]?.transferredTo === worker) keeps = true;
  if (keeps && !own[to].storageKey) own[from] = { state: "renamed", renamedTo: to };
  for (const { worker: w, b } of users) b.object = w === worker ? to : `${worker}.${to}`;
  return true;
}

export function renameService(app, from, to) {
  if (!renameKey(app.services, from, to)) return false;
  for (const { b } of bindings(app)) { if (b.service === from) b.service = to; if (b.key === from) b.key = to; }
  return true;
}

export function renameQueue(app, from, to) {
  if (!renameKey(app.queues, from, to)) return false;
  for (const { b } of bindings(app)) if (b.queue === from) b.queue = to;
  for (const q of Object.values(app.queues)) if (q.deadLetterQueue === from) q.deadLetterQueue = to;
  for (const j of Object.values(app.jobs ?? {})) if (j.done === from) j.done = to;
  return true;
}

export function renameTopic(app, from, to) {
  if (!renameKey(app.topics, from, to)) return false;
  for (const { b } of bindings(app)) if (b.topic === from) b.topic = to;
  for (const q of Object.values(app.queues ?? {})) if (q.topic === from) q.topic = to;
  return true;
}

export function renameJob(app, from, to) {
  if (!renameKey(app.jobs, from, to)) return false;
  for (const { b } of bindings(app)) if (b.job === from) b.job = to;
  return true;
}

/** Which folder someone chose is filed under its name, so after this they choose again. */
export function renameFolder(app, from, to) {
  if (!renameKey(app.folders, from, to)) return false;
  for (const { b } of bindings(app)) if (b.folder === from) b.folder = to;
  return true;
}

/** What someone filled in is filed under its name too, so after this they fill it in again. */
export function renameSetting(app, from, to) {
  if (!renameKey(app.settings, from, to)) return false;
  for (const { b } of bindings(app)) if (b.setting === from) b.setting = to;
  return true;
}

/** Renames a point where extensions add things. */
export function renamePoint(app, from, to) {
  if (!to || from === to || app.accepts.includes(to)) return false;
  app.accepts = app.accepts.map((p) => (p === from ? to : p));
  for (const { b } of bindings(app)) if (b.extensions === from) b.extensions = to;
  return true;
}

/** The worker behind an offer, and the name of a secret, which can both be written in two ways. */
export const offered = (o) => (typeof o === "string" ? o : o.worker);
export const secretName = (s) => (typeof s === "string" ? s : s.name);

/** Secret names, each with the workers that ask for it. */
export function secrets(app) {
  const all = {};
  for (const { worker, b } of bindings(app)) if (b.secret !== undefined) (all[secretName(b.secret)] ??= new Set()).add(worker);
  return Object.entries(all).sort(([a], [b]) => a.localeCompare(b)).map(([name, by]) => ({ name, by: [...by] }));
}

/** A name that isn't taken yet. */
export function free(object, base) {
  let name = base;
  for (let n = 2; Object.hasOwn(object ?? {}, name); n++) name = base + n;
  return name;
}

/** A value binding as one line of text: text as it is, anything else as JSON. */
export const showValue = (v) => (typeof v === "string" && !looksLikeJson(v) ? v : JSON.stringify(v));
export function readValue(text) {
  if (!looksLikeJson(text)) return text;
  try { return JSON.parse(text); } catch { return text; }
}
const looksLikeJson = (s) => /^\s*([[{"]|-?\d|(true|false|null)\s*$)/.test(s);

/** Leaves out what's empty or the default, so the file says only what matters. */
export function tidy(app) {
  const drop = (o, k, when) => { if (o && k in o && when(o[k])) delete o[k]; };
  const empty = (v) => v == null || v === "" || (typeof v === "object" && !Object.keys(v).length);
  for (const w of Object.values(app.workers ?? {})) {
    for (const k of ["objects", "bindings", "compatibilityFlags", "schedules"]) drop(w, k, empty);
    for (const k of ["main", "assets"]) drop(w, k, empty);
    for (const { container: c } of Object.values(w.objects ?? {})) {
      for (const k of ["memory", "cpus", "grace", "images"]) drop(c, k, empty);
      drop(c, "fuse", (v) => !v);
      drop(c, "network", (v) => v === "public");
      for (const i of [c?.image, ...Object.values(c?.images ?? {})]) drop(i, "context", empty);
    }
    drop(w.assets, "notFoundHandling", (v) => v === "none");
    drop(w, "network", (v) => v === "public");
    for (const b of Object.values(w.bindings ?? {})) if (b.secret?.for && !b.secret.for.length && !b.secret.seen) b.secret = b.secret.name;
    for (const s of w.schedules ?? []) drop(s, "missed", (v) => v === "run");
  }
  for (const w of Object.values(app.windows ?? {})) {
    for (const k of ["title", "width", "height"]) drop(w, k, empty);
    drop(w, "path", (v) => v === "/");
    drop(w, "open", (v) => v === true);
  }
  for (const q of Object.values(app.queues ?? {})) {
    for (const k of Object.keys(q)) drop(q, k, empty);
    drop(q, "start", (v) => v === "latest");
  }
  for (const { container: c } of Object.values(app.services ?? {})) {
    if (!c) continue;
    for (const k of ["command", "port", "ports", "volumes", "env", "memory", "cpus", "grace"]) drop(c, k, empty);
    drop(c, "protocol", (v) => v === "http");
    drop(c, "network", (v) => v === "public");
    drop(c, "keep", (v) => !v);
  }
  for (const j of Object.values(app.jobs ?? {})) for (const k of Object.keys(j)) if (k !== "command") drop(j, k, empty);
  for (const t of Object.values(app.topics ?? {})) {
    drop(t, "keepDays", empty);
    drop(t, "shared", (v) => !v);
  }
  for (const f of Object.values(app.folders ?? {})) drop(f, "write", (v) => !v);
  for (const [name, o] of Object.entries(app.offers ?? {})) if (typeof o === "object" && !o.shared) app.offers[name] = o.worker;
  if (app.extends) drop(app.extends, "adds", empty);
  for (const a of app.extends?.adds ?? []) drop(a, "info", (v) => v == null || v === "");
  for (const k of ["services", "windows", "jobs", "queues", "topics", "folders", "settings", "port", "public", "frames", "accepts", "offers", "brings"]) drop(app, k, empty);
  drop(app, "access", (v) => v === "windows");
  return app;
}

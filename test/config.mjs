// The manager's edits to app.json that touch more than one place.
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import * as cfg from "../crates/core/ui/config.js";

for (const name of readdirSync("examples").filter((n) => !n.includes("."))) {
  const file = `examples/${name}/app.json`, text = readFileSync(file, "utf8"), app = JSON.parse(text);
  assert.equal(cfg.format(app), text, `${file} should come back as it was`);
  assert.equal(cfg.format(cfg.tidy(structuredClone(app))), text, `${file} should have nothing to tidy`);
}

const app = () => ({
  entry: "web",
  workers: {
    web: { objects: { Notes: {} }, bindings: { N: { object: "Notes" }, S: { service: "v" }, K: { secret: "K" } } },
    api: { bindings: { N: { object: "web.Notes" }, W: { worker: "web" }, K: { secret: "K" } } },
  },
  services: { v: { command: ["x"] } },
});
{
  const a = app();
  assert.ok(cfg.renameWorker(a, "web", "site"));
  assert.equal(a.entry, "site");
  assert.deepEqual(a.workers.site.objects, { Notes: { storageKey: "web.Notes" } });
  assert.deepEqual([a.workers.api.bindings.N, a.workers.api.bindings.W, a.workers.site.bindings.N], [{ object: "site.Notes" }, { worker: "site" }, { object: "Notes" }]);
  assert.deepEqual(Object.keys(a.workers), ["site", "api"]);
  assert.ok(cfg.renameWorker(a, "site", "web"));
  assert.equal(a.workers.web.objects.Notes.storageKey, "web.Notes");
  assert.ok(!cfg.renameWorker(a, "web", "api") && !cfg.renameWorker(a, "web", ""));
}
{
  const a = app();
  assert.ok(cfg.renameObject(a, "web", "Notes", "Book", true));
  assert.deepEqual(a.workers.web.objects, { Book: {}, Notes: { state: "renamed", renamedTo: "Book" } });
  assert.deepEqual([cfg.classes(a.workers.web).map(([c]) => c), cfg.former(a, "web", "Book")], [["Book"], ["Notes"]]);
  assert.deepEqual([a.workers.web.bindings.N, a.workers.api.bindings.N], [{ object: "Book" }, { object: "web.Book" }]);
  assert.ok(cfg.renameService(a, "v", "vault"));
  assert.deepEqual(a.workers.web.bindings.S, { service: "vault" });
  assert.deepEqual(cfg.secrets(a), [{ name: "K", by: ["web", "api"] }]);
}
// What a class was called before is followed through every later change.
{
  const a = app(), objects = () => a.workers.web.objects;
  assert.ok(cfg.renameObject(a, "web", "Notes", "Draft") && !objects().Notes);
  assert.ok(cfg.renameObject(a, "web", "Draft", "Book", true) && cfg.renameObject(a, "web", "Book", "Page", true));
  assert.deepEqual(objects(), { Page: {}, Book: { state: "renamed", renamedTo: "Page" }, Draft: { state: "renamed", renamedTo: "Page" } });
  assert.ok(cfg.renameObject(a, "web", "Page", "Draft", true));
  assert.deepEqual(objects(), { Draft: {}, Page: { state: "renamed", renamedTo: "Draft" }, Book: { state: "renamed", renamedTo: "Draft" } });
  objects().Other = {};
  assert.ok(!cfg.renameObject(a, "web", "Draft", "Other", true) && objects().Draft && !objects().Draft.state);
  // A worker's own new name says it with the key, for the classes that nothing else is said of.
  assert.ok(cfg.renameWorker(a, "web", "site"));
  assert.deepEqual(a.workers.site.objects, { Draft: {}, Page: { state: "renamed", renamedTo: "Draft", storageKey: "web.Page" }, Book: { state: "renamed", renamedTo: "Draft", storageKey: "web.Book" }, Other: { storageKey: "web.Other" } });
}
{
  const a = { ...app(), accepts: ["command", "page"], offers: { all: "web", own: "api" }, extends: { app: "x", adds: [{ to: "p", worker: "web" }, { to: "p", worker: "api" }] } };
  a.workers.api.bindings.X = { extensions: "command" };
  assert.ok(cfg.renameWorker(a, "web", "site"));
  assert.deepEqual([a.offers, a.extends.adds.map((x) => x.worker)], [{ all: "site", own: "api" }, ["site", "api"]]);
  assert.ok(cfg.renamePoint(a, "command", "verb") && !cfg.renamePoint(a, "verb", "page"));
  assert.deepEqual([a.accepts, a.workers.api.bindings.X], [["verb", "page"], { extensions: "verb" }]);
  assert.ok(!("accepts" in cfg.tidy({ accepts: [], offers: {} })));
}
{
  const a = { ...app(), queues: { due: { consumer: "web", deadLetterQueue: "lost" }, lost: {}, news: { topic: "found", consumer: "api", start: "latest", maxRetries: undefined } }, topics: { found: { shared: false } } };
  a.workers.api.bindings = { D: { queue: "due" }, L: { queue: "lost" }, F: { topic: "found" } };
  assert.ok(cfg.renameQueue(a, "lost", "aside") && cfg.renameTopic(a, "found", "seen") && cfg.renameWorker(a, "web", "site"));
  assert.ok(!cfg.renameQueue(a, "due", "aside") && !cfg.renameTopic(a, "seen", ""));
  assert.deepEqual(cfg.tidy(a).queues, { due: { consumer: "site", deadLetterQueue: "aside" }, aside: {}, news: { topic: "seen", consumer: "api" } });
  assert.deepEqual([a.topics, a.workers.api.bindings], [{ seen: {} }, { D: { queue: "due" }, L: { queue: "aside" }, F: { topic: "seen" } }]);
}
{
  const a = { ...app(), services: { db: { container: { image: "postgres:17", protocol: "http", network: "public", keep: undefined, ports: {}, env: { A: "" }, memory: undefined, command: [] } } } };
  assert.ok(cfg.renameService(a, "db", "store"));
  assert.deepEqual(cfg.tidy(a).services, { store: { container: { image: "postgres:17", env: { A: "" } } } });
}
{
  const a = { ...app(), jobs: { say: { command: ["x"], done: "over", timeout: undefined } }, queues: { over: {} } };
  a.workers.api.bindings = { J: { job: "say" } };
  assert.ok(cfg.renameJob(a, "say", "write") && cfg.renameQueue(a, "over", "ended") && !cfg.renameJob(a, "write", ""));
  assert.deepEqual([cfg.tidy(a).jobs, a.workers.api.bindings], [{ write: { command: ["x"], done: "ended" } }, { J: { job: "write" } }]);
}
{
  const a = { ...app(), folders: { photos: { about: "Pictures", write: false }, texts: { about: "Texts", write: true } } };
  a.workers.api.bindings = { P: { folder: "photos" } };
  assert.ok(cfg.renameFolder(a, "photos", "pictures") && !cfg.renameFolder(a, "pictures", "texts"));
  assert.deepEqual([cfg.tidy(a).folders, a.workers.api.bindings], [{ pictures: { about: "Pictures" }, texts: { about: "Texts", write: true } }, { P: { folder: "pictures" } }]);
}
{
  const a = { ...app(), settings: { server: { about: "Where it is", default: "" }, most: { about: "How many", kind: "number" } } };
  a.workers.api.bindings = { S: { setting: "server" } };
  assert.ok(cfg.renameSetting(a, "server", "address") && !cfg.renameSetting(a, "address", "most"));
  assert.deepEqual([cfg.tidy(a).settings, a.workers.api.bindings], [{ address: { about: "Where it is", default: "" }, most: { about: "How many", kind: "number" } }, { S: { setting: "address" } }]);
  assert.ok(!("settings" in cfg.tidy({ ...app(), settings: {} })));
}
{
  const a = { workers: { web: { main: "w.js", network: ["a.test"], bindings: { K: { secret: { name: "K", for: ["a.test"] } }, L: { secret: { name: "L", for: [] } }, M: { secret: "M" } } } }, offers: { x: { worker: "web", shared: true }, y: { worker: "web", shared: false }, z: "web" } };
  assert.deepEqual(cfg.secrets(a).map((s) => s.name), ["K", "L", "M"]);
  assert.ok(cfg.renameWorker(a, "web", "site"));
  assert.deepEqual(cfg.tidy(a).offers, { x: { worker: "site", shared: true }, y: "site", z: "site" });
  assert.deepEqual(a.workers.site, { main: "w.js", network: ["a.test"], bindings: { K: { secret: { name: "K", for: ["a.test"] } }, L: { secret: "L" }, M: { secret: "M" } } });
}
{
  const way = (x) => [{ file: x }], a = { services: { v: { command: ["tool", "{file:words}"], env: { B: "{program:both}" } } }, jobs: { j: { command: ["./j", "{program:both}"] } }, programs: { tool: way("t"), both: way("b") }, files: { words: way("w") } };
  cfg.renameProgram(a, a.services.v, "other");
  assert.deepEqual([Object.keys(a.programs), a.services.v.command[0]], [["other", "both"], "other"]);
  cfg.dropCommand(a, "services", "v");
  assert.deepEqual(a, { services: {}, jobs: a.jobs, programs: { both: way("b") } });
  cfg.dropCommand(a, "jobs", "j");
  assert.deepEqual(a, { services: {}, jobs: {} });
}
assert.deepEqual(cfg.tidy({ workers: { w: { main: "", assets: { directory: "x", notFoundHandling: "none" } }, v: { main: "v.js", assets: undefined } } }), { workers: { w: { assets: { directory: "x" } }, v: { main: "v.js" } } });
for (const v of ["plain", "", "8080", "true", "{x", '"quoted"', "-", 8080, true, null, { a: [1, "b"] }, ["x"]]) {
  assert.deepEqual(cfg.readValue(cfg.showValue(v)), v, `the value ${JSON.stringify(v)} should survive the form`);
}
console.log("ok   config edits");

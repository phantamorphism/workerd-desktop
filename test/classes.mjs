// New versions of an app that rename, move or remove a Durable Object class: what becomes of its data, in real apps.
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { cell, check, esbuild, finish, host, temp } from "./lib.mjs";
import { repos } from "./repos.mjs";

const ID = "dev.test.rooms";
const klass = (name, more = "") => `export class ${name} extends DurableObject {
  constructor(ctx, env) { super(ctx, env); ${more} }
  async add() { const n = ((await this.ctx.storage.get("n")) ?? 0) + 1; await this.ctx.storage.put("n", n); return n; }
}`;
/** The files of an app. `objects` are as in app.json, by worker, and `more` goes in every constructor. /Room/a counts in the object `a` of Room, by its name, and answers with its id too. */
const files = (objects, { more = "", api = objects.api, version } = {}) => {
  const live = (all = {}) => Object.keys(all).filter((c) => !all[c].state), bound = (from) => Object.fromEntries([["web", objects.web], ["api", api]].flatMap(([w, all]) => live(all).map((c) => [c, { object: w === from ? c : `${w}.${c}` }])));
  const script = (all) => `import { DurableObject } from "cloudflare:workers";\n${live(all).map((c) => klass(c, more)).join("\n")}
export default { async fetch(req, env) {
  const [, c, name, how] = new URL(req.url).pathname.split("/");
  if (!c) return new Response(${JSON.stringify(version ?? "page")});
  if (!env[c]) return Response.json({ none: true });
  const id = how === "id" ? env[c].idFromString(name) : env[c].idFromName(name);
  return Response.json({ n: await env[c].get(id).add(), id: String(id) });
} };`;
  return {
    "app.json": { id: ID, name: "Rooms", entry: "web", access: "local", compatibilityDate: "2026-12-01", windows: { main: {} }, workers: { web: { main: "web.js", objects: objects.web, bindings: bound("web") }, ...(api && { api: { main: "api.js", objects: api } }) } },
    "web.js": script(objects.web), ...(api && { "api.js": script(api) }),
  };
};
const dir = join(temp, "rooms");
const write = (objects, how, to = dir) => {
  mkdirSync(to, { recursive: true });
  for (const [f, text] of Object.entries(files(objects, how))) writeFileSync(join(to, f), typeof text === "string" ? text : JSON.stringify(text));
  return to;
};
const room = { web: { Room: {} } }, space = { web: { Space: {}, Room: { state: "renamed", renamedTo: "Space" } } };

try {
  console.log("# The library");
  let h = await host();
  /** Starts a version, and gives back what asks it. */
  const run = async (objects, how) => {
    await h.stop(ID);
    const r = await h.start(write(objects, how));
    if (r.error) return { error: r.error };
    const w = await h.window(ID);
    return { get: (path) => w.json(path) };
  };
  const data = join(temp, "state", ID), log = async () => (await h.ask(`logs ${ID}`)).map((l) => l.text).join("\n");
  let a = await run(room);
  await a.get("/Room/a"); const { id } = await a.get("/Room/a");
  a = await run(space);
  let r = await a.get("/Space/a");
  check("a renamed class has the data of the old one", r.n === 3 && r.id === id, JSON.stringify(r));
  check("also through an id that the app saved", (await a.get(`/Space/${id}/id`)).n === 4);
  check("and the log says so", (await log()).includes("web.Room is web.Space now, and has its data as before"));
  a = await run({ web: { Space: {} } });
  check("without the entry for the old name, it's still there", (await a.get("/Space/a")).n === 5);
  a = await run({ web: { Space: {}, Room: {} } });
  check("a new class with the old name starts empty, and the other has its own", (await a.get("/Room/a")).n === 1 && (await a.get("/Space/a")).n === 6);
  await h.stop(ID); rmSync(join(temp, "state"), { recursive: true }); await h.quit(); h = await host();

  a = await run(room); await a.get("/Room/a");
  a = await run(space); await a.get("/Space/a");
  a = await run(room);
  check("the version before finds the data under its own name", (await a.get("/Room/a")).n === 3);
  a = await run(space);
  check("and so does the newer one after that", (await a.get("/Space/a")).n === 4);
  a = await run({ web: { Space: { state: "transferred", transferredTo: "api" } }, api: { Space: {} } });
  check("a class that moves to another worker takes its data along", (await a.get("/Space/a")).n === 5, a.error);

  const before = readFileSync(join(data, "classes.json"), "utf8");
  r = await run({ web: { Space: { state: "renamed", renamedTo: "Hall" } } });
  check("a rename to a class that isn't there is refused, and names the field", /objects\.Space\.renamedTo: the worker web has no class Hall/.test(r.error), r.error);
  mkdirSync(dir, { recursive: true });
  write({ web: { Other: {}, Space: { state: "deleted" } } });
  writeFileSync(join(dir, "web.js"), files({ web: { Other: {}, Space: {} } })["web.js"]);
  r = await h.start(dir);
  check("so is one that's deleted and still in the code, as on Cloudflare", /its state is "deleted", and web\.js still exports it/.test(r.error), r.error);
  check("neither touched the data", readdirSync(join(data, "objects/web.Room")).some((f) => /^[0-9a-f]{64}\.sqlite$/.test(f)) && before === readFileSync(join(data, "classes.json"), "utf8"));
  a = await run({ web: { Hall: {} } });
  await a.get("/Hall/a");
  check("one that app.json says nothing about stays, and the log says what to do", /api\.Space isn't in app\.json any more, and what it stored \(1 object\) stays/.test(await log()));
  a = await run({ web: { Hall: {}, Space: { state: "renamed", renamedTo: "Hall" } } });
  check("the old name in one worker is not taken for the one in another", !a.error && (await a.get("/Hall/a")).n === 2, a.error);

  console.log("# Published");
  const made = async (objects, how) => {
    const src = write(objects, how, join(temp, "src")), out = join(temp, "published");
    rmSync(out, { recursive: true, force: true });
    execFileSync("cargo", ["build", "--quiet", "-p", "cell-host", "--bin", "app-tool"]);
    execFileSync("target/debug/app-tool", ["package", src, out, esbuild]);
    await h.stop(ID);
    const r = await h.ask(`published ${out}`);
    if (r.error) return r;
    const w = await h.window(ID);
    return { get: (path) => w.json(path) };
  };
  await h.stop(ID); await h.quit(); rmSync(join(temp, "state"), { recursive: true }); h = await host();
  a = await made(room); await a.get("/Room/a");
  a = await made(space);
  check("a new version of a published app has the data under the new name", a.get && (await a.get("/Space/a")).n === 2, a.error);
  a = await made({ web: { Space: {}, Room: {} } });
  check("and keeps two apart that had one name", a.get && (await a.get("/Room/a")).n === 1 && (await a.get("/Space/a")).n === 3, a.error);
  await h.quit();
} catch (e) { check("the library's part ran to its end", false, e.stack); }

try {
  console.log("# In Cell");
  const { env, repo } = repos(), c = cell("one", env), place = join(temp, "place");
  mkdirSync(place);
  await c.start(write(room, undefined, join(temp, "mine")));
  const mine = join(temp, "mine"), restart = () => c.ask("restart", { id: ID });
  const get = async (path) => (await c.app(ID))(path);
  const stored = async () => (await c.ask("storage", { id: ID })).map((s) => [s.worker ? `${s.worker}.${s.name}` : s.name, s.now, s.count].join(" ")).join(", ");
  await c.ask("start", { id: ID });
  await get("/Room/a"); await get("/Room/b");
  check("storage shows the class", (await stored()) === "web.Room used 2", await stored());
  await c.cli("backup", "--to", place);
  await get("/Room/a");
  write(space, undefined, mine);
  let r = await restart();
  check("a folder's app is renamed at its next start", !r.error && (await get("/Space/a")).n === 3, r.error);
  let copies = await c.copies(ID);
  check("with a backup from right before that, where there's a place for them", copies.length === 2 && copies[0].why === "update", JSON.stringify(copies.map((x) => x.why)));
  r = await c.ask("restore", { id: ID, by: copies[1].by, check: copies[1].check });
  check("an older backup fits the new version", !r.error && !r.stopped && (await get("/Space/a")).n === 2, r.error ?? r.stopped);
  write(room, undefined, mine); await restart();
  copies = await c.copies(ID);
  r = await c.ask("restore", { id: ID, by: copies[0].by, check: copies[0].check });
  check("and a newer one the old version", !r.error && !r.stopped && (await get("/Room/a")).n >= 2, r.error ?? r.stopped);

  // Renamed without saying so, and it ran like that.
  write({ web: { Lobby: {} } }, undefined, mine); await restart();
  await get("/Lobby/a");
  check("what nobody names shows in Storage", (await stored()) === "web.Lobby used 1, web.Room left 2", await stored());
  write({ web: { Lobby: {}, Room: { state: "renamed", renamedTo: "Lobby" } } }, undefined, mine);
  r = await restart();
  check("when both have data, the app doesn't start, and nothing is lost", /web\.Room is web\.Lobby now, and both have data: 2 objects and 1 object/.test(r.error), r.error);
  check("Storage shows both", (await stored()) === "web.Lobby clashes 1, web.Room clashes 2", await stored());
  r = await c.cli("data", "Rooms");
  check("so does the command", /web\.Room {2}2 objects, .*Delete one of the two/.test(r.out) && r.code === 0, r.out + r.err);
  r = await c.cli("data", "Rooms", "web.Lobby", "--delete");
  check("which deletes nothing that nobody agreed to", r.code === 1 && /--yes/.test(r.err) && (await stored()).includes("web.Lobby clashes 1"), r.err);
  r = await c.cli("data", "Rooms", "web.Lobby", "--delete", "--yes");
  check("and one of them after a yes", r.code === 0 && /What web\.Lobby of Rooms stored is deleted/.test(r.out), r.out + r.err);
  r = await c.ask("start", { id: ID });
  check("then the other has its name", !r?.error && (await get("/Lobby/b")).n === 2, r?.error);
  check("data that's in use can't be deleted", /uses web\.Lobby\. Stop it first/.test((await c.ask("delete_class", { id: ID, name: "web.Lobby" })).error));
  await c.ask("forget", { id: ID, volumes: false });
  await c.stop(); rmSync(c.live(ID), { recursive: true });

  console.log("# From Git");
  await c.start();
  const its = repo("rooms");
  let job = 0;
  const look = async () => { const j = `u${++job}`, change = await c.ask("git_look_update", { job: j, id: ID }); return { ...change, go: (agreed) => c.ask("git_update", { job: j, id: ID, agreed }) }; };
  its.put(files({ web: { Room: {}, Old: {} } }, { version: "1" }), "v1.0.0");
  await c.ask("git_look", { job: "i", address: its.bare });
  await c.ask("git_install", { job: "i", folder: "", agreed: true });
  await c.ask("start", { id: ID });
  for (const path of ["/Room/a", "/Room/a", "/Old/a", "/Old/b"]) await get(path);

  its.put(files({ web: { Space: {}, Room: { state: "renamed", renamedTo: "Space" }, Old: {} } }, { more: 'ctx.blockConcurrencyWhile(async () => { await ctx.storage.put("n", 1000); throw new Error("half done"); });', version: "2" }), "v2.0.0");
  // Its first page meets the failure, as the docs ask for.
  its.put({ "web.js": files({ web: { Space: {}, Old: {} } }, { more: 'ctx.blockConcurrencyWhile(async () => { ctx.storage.sql.exec("UPDATE _cf_KV SET key = key"); throw new Error("half done"); });' })["web.js"].replace("if (!c) return", 'if (!c) return new Response(String((await env.Space.get(env.Space.idFromName("a")).add())));\n  if (!c) return') }, "v2.0.1");
  let change = await look();
  check("a rename needs no yes", change.deletes.length === 0 && change.lost.length === 0, change.error ?? [change.deletes, change.lost].join("; "));
  r = await change.go(false);
  check("a migration that fails brings back the old version", /2\.0\.1 didn't start, so 1\.0\.0 is back/.test(r?.error), r?.error);
  check("with its data under the old name", (await get("/Room/a")).n === 3);

  its.put(files({ web: { Space: {}, Room: { state: "renamed", renamedTo: "Space" }, Old: { state: "deleted" } } }, { version: "3" }), "v3.0.0");
  change = await look();
  check("an update says what it deletes before it does", /^web\.Old \(2 objects, .*\)$/.test(change.deletes.join()) && change.lost.length === 0, change.error ?? [change.deletes, change.lost].join("; "));
  r = await change.go(false);
  check("and asks for a yes", /someone has to agree first/.test(r?.error) && (await get("/Old/a")).n === 2, r?.error);
  check("the old one goes on until then", (await c.ask("apps"))[0].at === "1.0.0");
  r = await (await look()).go(true);
  check("with one, the renamed class has its data", r === null && (await get("/Space/a")).n === 4, r?.error);
  check("and what was deleted is gone", (await stored()) === "web.Space used 1" && !existsSync(join(c.live(ID), "objects/web.Old")), await stored());

  its.put(files({ web: { Hall: {} } }, { version: "4" }), "v4.0.0");
  change = await look();
  check("one that forgets to say so asks first too, and the data stays", /^web\.Space \(1 object/.test(change.lost.join()) && change.deletes.length === 0, change.error ?? [change.deletes, change.lost].join("; "));
  r = await change.go(true);
  check("in Storage, until someone deletes it", r === null && (await stored()) === "web.Hall used 0, web.Space left 1", await stored());
  r = await c.ask("delete_class", { id: ID, name: "web.Space" });
  check("which works while the app runs", r === null && (await stored()) === "web.Hall used 0", await stored());
  await c.stop();
} catch (e) { check("Cell's part ran to its end", false, e.stack); }
finish();

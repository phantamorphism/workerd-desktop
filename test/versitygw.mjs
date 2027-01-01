// Buckets on a real VersityGW, which Cell downloads for this: https://github.com/versity/versitygw. Without a window.
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { alive, buckets, cell, check, coreTree, finish, gone, host, sleep, temp, tree, until } from "./lib.mjs";

const V = "dev.example.versitygw", K = "dev.example.kept", B = "dev.example.bucket", from = `${V}/bucket`;
// Once, for every Cell here.
const first = cell("first"), programs = join(first.data, "programs");
process.env.CELL_DATA = first.data;
const had = await first.cli("get", "examples/versitygw", "--yes");
if (had.code) { console.log(had.err); process.exit(1); }
/** An app of the tests whose buckets come from the extension. */
const app = (name, id, as = {}) => {
  const dir = join(temp, id), file = join(dir, "app.json");
  cpSync(`test/${name}`, dir, { recursive: true });
  const json = JSON.parse(readFileSync(file));
  json.id = id;
  for (const b of Object.values(json.workers.web.bindings)) if (b.bucket) b.bucket = { from, name: as[b.bucket] ?? b.bucket };
  writeFileSync(file, JSON.stringify(json));
  return dir;
};
const server = (root) => tree(root).find((p) => / --port .*\.sock/.test(p.args) && p.args.includes("posix"))?.pid;
const ready = (c) => { cpSync(programs, join(c.data, "programs"), { recursive: true }); return c; };
const parts = process.argv.slice(2), part = (name) => !parts.length || parts.includes(name);

try {
  if (part("same")) {
    console.log("# The same as R2");
    const h = await host(join(temp, "same")), at = async (id) => new URL((await h.ask(`url ${id} /`)).url).origin;
    let r = await h.start("examples/versitygw");
    check("the extension starts", r.status?.state === "running", r.error);
    await h.start(app("bucket", B));
    const wrong = await buckets(await at(B), 750);
    check("its buckets do what R2 does", wrong.length === 0, wrong.join("\n"));
    await h.start("test/twins");
    const seeds = Array.from({ length: 40 }, () => 1 + Math.floor(Math.random() * 1e6)), said = [];
    for (const seed of seeds) said.push({ seed, ...(await (await fetch(`${await at("dev.example.twins")}/?seed=${seed}&ops=150`)).json()) });
    const other = said.find((s) => s.what);
    check("they give Cell's own bucket's answer to anything", !other, other ? JSON.stringify(other) : `${seeds.length * 150} calls with odd names`);

    // Another app with the same name for the bucket, and one with another.
    await h.start(app("bucket", "dev.example.second"));
    await h.start(app("bucket", "dev.example.third", { files: "elsewhere" }));
    const [one, two, three] = [await at(B), await at("dev.example.second"), await at("dev.example.third")];
    const big = Buffer.alloc(70 << 20);
    for (let i = 0; i < big.length; i += 4096) big.writeUInt32LE(i, i);
    let t = Date.now();
    await fetch(`${one}/Trips/big`, { method: "PUT", body: big });
    const back = Buffer.from(await (await fetch(`${two}/Trips/big`)).arrayBuffer());
    check("70 MB go in from one app and come out in another", back.equals(big), `${Date.now() - t} ms`);
    check("an app with another name for its bucket doesn't see them", (await fetch(`${three}/Trips/big`)).status === 404);
    const files = join(temp, "same", V, "services/server/files/cell");
    check("each is a plain file", statSync(join(files, "files.~/=trips.~/big")).size === big.length);
    check("only for this user", (statSync(join(files, "files.~/=trips.~/big")).mode & 0o077) === 0 && (statSync(join(files, "files.~")).mode & 0o077) === 0);
    await fetch(`${one}/plain.txt`, { method: "PUT", body: "x" });
    writeFileSync(join(files, "files.~/put here.txt"), "by hand");
    const long = await (await fetch(`${one}/${"x".repeat(900)}`, { method: "PUT", body: "x" })).text();
    check("a name that's too long is refused, and nothing else is hurt", /name is not valid|Internal Server Error/.test(long) && (await (await fetch(`${two}/plain.txt`)).text()) === "x", long);

    const pid = server(h.p.pid), open = (what) => spawnSync("lsof", ["-nP", "-a", "-p", pid, ...what], { encoding: "utf8" }).stdout.trim();
    check("the server listens on no port, only on its socket", open(["-i"]) === "" && open(["-U"]).includes("server.sock"), open(["-i"]));
    const log = (await h.ask(`logs ${V}`)).filter((l) => l.source !== "server").map((l) => l.text);
    check("nothing went wrong that the extension knows of", log.length === 0, log.join("\n").slice(0, 600));
    await h.quit();
    check("and it ends with Cell", await gone([pid]));
  }

  if (part("killed")) {
    console.log("# Killed while it writes");
    const h = await host(join(temp, "killed"));
    await h.start("examples/versitygw");
    let r = await h.start(app("kept", K));
    check("an app that keeps its files there starts", r.status?.state === "running", r.error);
    const get = async (path) => (await fetch(new URL((await h.ask(`url ${K} /`)).url).origin + path)).json();
    const saved = [], lost = [];
    let on = true;
    const load = async (size) => { while (on) await get(`/put?size=${size}`).then((name) => saved.push(name), () => lost.push(1)); };
    const all = [3000, 3000, 200_000, 9 << 20].map(load), pids = [];
    for (let i = 0; i < 4; i++) {
      await sleep(1200 + Math.random() * 500);
      const pid = await until(() => server(h.p.pid));
      pids.push(pid);
      process.kill(pid, "SIGKILL");
      await until(async () => { const now = server(h.p.pid); return now && now !== pid && (await h.ask(`status ${V}`)).status.state === "running"; });
    }
    on = false;
    await Promise.all(all);
    const now = await get("/files");
    check("whatever was saved is there, and all of it is whole", now.broken.length === 0 && now.count >= new Set(saved).size, JSON.stringify({ ...now, saved: saved.length, failed: lost.length }));
    check("and each one that was killed is gone", !pids.some(alive));
    await h.quit();
  }

  if (part("backup")) {
    console.log("# Backups, and Cell without a window");
    const place = join(temp, "place"), c = cell("core");
    mkdirSync(place);
    await ready(c).start("examples/versitygw", app("kept", K));
    await c.ask("start", { id: V });
    await c.ask("start", { id: K });
    let get = await c.app(K);
    await get("/put?size=5000");
    await c.ask("set_backup", { backup: { to: { folder: place } } });
    let on = true, acked = 0;
    const all = [2000, 60_000, 400_000].map(async (size) => { while (on) { await get(`/put?size=${size}`); acked++; } }), copies = [];
    for (let i = 0; i < 4; i++) { await sleep(300 + Math.random() * 300); const before = acked; copies.push({ before, ...(await c.ask("back_up", { id: V })) }); }
    on = false;
    await Promise.all(all);
    check("the shared files are in the extension's copies, made while an app writes", copies.every((x) => x.copy && !x.same), copies.map((x) => x.error ?? `held for ${x.held} ms`).join(", "));
    const wrong = [];
    for (const { before, copy } of copies) {
      const back = await c.ask("restore", { id: V, by: copy.by, check: copy.check });
      await until(async () => (await c.status(V)) === "running");
      get = await c.app(K);
      const f = await get("/files");
      if (back.error || f.broken.length || f.count < before + 1) wrong.push({ back, before, f });
    }
    check("each of them goes back whole", wrong.length === 0, JSON.stringify(wrong));
    const pids = coreTree(c.data).map((p) => p.pid);
    check("its server runs under the core", pids.includes(server(pids[0])));
    await c.stop();
    check("and nothing is left when Cell stops", await gone(pids));
    await c.start();
    const again = await until(async () => (await c.status(V)) === "running" && coreTree(c.data).map((p) => p.pid));
    check("the next time it starts by itself", !!again);
    await c.kill();
    check("nor is anything when Cell is killed", await gone(again));
  }
} catch (e) { check("it got to the end", false, e.stack); }
finish();

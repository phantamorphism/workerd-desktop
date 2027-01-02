// The second wall around an app's code: what the system holds workerd to, that apps work in there, and what Cell says and
// does where the system can't. What code can do that broke out of workerd is in crates/host/src/sandbox/linux.rs.
import { chmodSync, mkdirSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join } from "node:path";
import { cell, check, finish, host, sleep, temp, until, workerd } from "./lib.mjs";

const linux = process.platform === "linux", at = (name) => join(realpathSync(temp), name);
const put = (dir, files) => { for (const [name, text] of Object.entries(files)) { mkdirSync(join(dir, name, ".."), { recursive: true }); writeFileSync(join(dir, name), typeof text === "string" ? text : JSON.stringify(text)); } return dir; };
/** What Linux says about a process. */
const walls = (pid) => { const s = readFileSync(`/proc/${pid}/status`, "utf8"), of = (name) => +new RegExp(`^${name}:\\s*(\\d+)`, "m").exec(s)[1]; return of("Seccomp") === 2 && of("NoNewPrivs") === 1; };
const near = createServer((_, a) => a.end("near")).listen(0, "127.0.0.1"), other = createServer((_, a) => a.end("other")).listen(0, "127.0.0.1");
await until(() => near.address() && other.address());

const app = (id, more = {}) => put(at(id), {
  "app.json": {
    id: `dev.test.${id}`, name: id, compatibilityDate: "2026-12-01", access: "local",
    workers: {
      web: { main: "web.js", network: "none", assets: { directory: "dist" }, objects: { Kept: {} }, bindings: { KEPT: { object: "Kept" }, NEAR: { local: `http://localhost:${near.address().port}` }, WINDOWS: { windows: true }, FILES: { assets: true }, ...more.bindings }, ...more.worker },
    },
    windows: { main: {} },
  },
  "dist/page.txt": "one",
  "web.js": `import { DurableObject } from "cloudflare:workers";
export class Kept extends DurableObject { async add() { const n = ((await this.ctx.storage.get("n")) ?? 0) + 1; await this.ctx.storage.put("n", n); return n; } }
const say = (p) => p.then((r) => r.text?.() ?? JSON.stringify(r), (e) => "error: " + e.message);
export default { async fetch(req, env) {
  const to = new URL(req.url).searchParams.get("to");
  if (to) return new Response(await say(fetch(to)));
  return Response.json({ n: await env.KEPT.get(env.KEPT.idFromName("a")).add(), near: await say(env.NEAR.fetch("http://near/")), windows: await say(env.WINDOWS.list()) });
} };`,
});
const get = async (r, path = "/") => { const a = await fetch(`http://127.0.0.1:${r.status.port}${path}`), s = await a.text(); try { return JSON.parse(s); } catch { return s; } };

try {
  let h = await host(at("state"));
  const how = await h.ask("sandbox");
  check("this system holds apps", how.state === "on" && (!linux || (how.programs && how.house)), JSON.stringify(how));

  const dir = app("app");
  let r = await h.start(dir), said = await get(r);
  check("an app works in there: what it keeps, an address in the house and the host", said.n === 1 && said.near === "near" && said.windows === "[]", JSON.stringify([r, said]));
  if (linux) check("and its workerd is held", walls(r.status.pid));
  check("its files are there", (await get(r, "/page.txt")) === "one");
  rmSync(join(dir, "dist"), { recursive: true });
  put(dir, { "dist/page.txt": "two" });
  check("also when what builds them made the folder again", (await until(async () => (await get(r, "/page.txt").catch(() => "")) === "two", 20)) === true);
  await h.stop("dev.test.app");
  r = await h.start(dir);
  check("its data is there at the next start", (await get(r)).n === 2);

  r = await h.start(app("wide", { worker: { network: "all" } }));
  check("one that may reach the house does", (await get(r, `/?to=http://127.0.0.1:${other.address().port}/`)) === "other");
  r = await h.start(app("names", { worker: { network: "public" } }));
  check("one that may not is told so by workerd, as before", /^error/.test(await get(r, `/?to=http://127.0.0.1:${other.address().port}/`)) && /^error/.test(await get(r, `/?to=http://localhost:${other.address().port}/`)));
  if (process.env.CELL_TEST_ONLINE) check("and it reaches the internet, with certificates", /Example Domain/.test(await get(r, "/?to=https://example.com/")));
  await h.quit();

  // While Cell tries it, and a little before and after.
  const room = at("left");
  mkdirSync(room);
  for (const ms of [5, 15, 25, 40, 60]) {
    const one = await host(at(`killed${ms}`), { TMPDIR: room });
    await sleep(ms);
    one.p.kill("SIGKILL");
    await one.exited;
  }
  check("a Cell that's killed meanwhile leaves nothing of that behind", await until(() => readdirSync(room).length === 0, 50), readdirSync(room).join());

  console.log("# Where it can't");
  // Nothing else may start in there, so a script in front of workerd doesn't get to it.
  const script = at("workerd");
  writeFileSync(script, `#!/bin/sh\nexec "${workerd}" "$@"\n`);
  chmodSync(script, 0o755);
  const c = cell("without", { CELL_WORKERD: script });
  const id = "dev.test.app";
  await c.start(dir);
  r = await until(async () => { const a = (await c.ask("apps")).find((a) => a.id === id); return a?.status.state === "running" && a; });
  check("an app starts all the same", (await get(r))?.n === 1);
  const sandbox = await c.ask("sandbox");
  check("and Cell knows why it isn't held", sandbox.state === "unable" && /workerd/.test(sandbox.why), JSON.stringify(sandbox));
  check("the app's log says it", (await c.ask("logs", { id })).some((l) => /isn't held in a sandbox/.test(l.text)));
  const status = await c.cli("status");
  check("so does `cell status`", /can't hold apps in a sandbox/.test(status.out), status.out);
  await c.stop();

  console.log("# A choice");
  const d = cell("chosen");
  await d.start(dir);
  const one = () => until(async () => { const a = (await d.ask("apps")).find((a) => a.id === id); return a?.status.state === "running" && a; });
  r = await one();
  if (linux) check("it's on unless someone says otherwise", walls(r.status.pid));
  await d.ask("set_sandbox", { on: false });
  check("switched off, that's what Cell says", (await d.ask("sandbox")).state === "off" && /sandbox is switched off/.test((await d.cli("status")).out));
  await d.ask("restart", { id });
  r = await one();
  if (linux) check("and an app starts without from then on", !walls(r.status.pid));
  await d.stop();
  await d.start();
  check("Cell remembers that", (await d.ask("sandbox")).state === "off");
  await d.ask("set_sandbox", { on: true });
  // It's only just starting again, as it ran before.
  const again = await d.ask("restart", { id });
  r = await one();
  check("an app that's still starting can be started again", again.failed?.length === 0 && !!r, JSON.stringify(again));
  check("switched on again, it holds again", (await d.ask("sandbox")).state === "on" && (!linux || walls(r.status.pid)));
  await d.stop();
} catch (e) {
  check("the test ran to its end", false, e.stack);
}
near.close();
other.close();
finish();

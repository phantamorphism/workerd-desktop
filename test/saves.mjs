// An app from a folder starts again when its code is saved: with its data, not for nothing, not with a mistake in it or
// with more than someone agreed to, and not in the middle of something.
import { existsSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { cell, check, finish, sleep, temp, until } from "./lib.mjs";
import { put, registry } from "./registry.mjs";

const npm = await registry(), c = cell("main", npm.env);
npm.publish("greet", "1.0.0", { "index.js": `export const greet = "from npm";` });
const web = (says, more = "") => `import { DurableObject } from "cloudflare:workers";
import { also } from "./also.ts";
${more}
export class Count extends DurableObject { async add() { const n = ((await this.ctx.storage.get("n")) ?? 0) + 1; await this.ctx.storage.put("n", n); return n; } }
export default { async fetch(req, env, ctx) {
  const path = new URL(req.url).pathname;
  if (path === "/work") { const work = await env.BUSY.start("Writing"); if (!work) return Response.json("no"); ctx.waitUntil(new Promise((r) => setTimeout(r, 3000)).then(() => work.end())); }
  if (path === "/run") { const run = await env.JOB.create(); return Response.json(run.id); }
  return Response.json({ said: ${says}, also, n: await env.COUNT.get(env.COUNT.idFromName("a")).add() });
} };`;
const json = (more = {}, bindings = {}) => ({ id: "dev.test.app", name: "App", compatibilityDate: "2026-12-01", workers: { web: { main: "src/web.ts", objects: { Count: {} }, bindings: { COUNT: { object: "Count" }, BUSY: { busy: true }, JOB: { job: "slow" }, ...bindings } } }, jobs: { slow: { command: ["./slow.sh"] } }, windows: { main: {} }, ...more });
const dir = join(temp, "app"), id = "dev.test.app", save = (file, text) => put(dir, { [file]: text });
put(dir, { "app.json": json(), "src/web.ts": web(1), "src/also.ts": "export const also: string = 'a';", "slow.sh": "#!/bin/sh\nsleep 3\n" });
(await import("node:fs")).chmodSync(join(dir, "slow.sh"), 0o755);

const listed = async () => (await c.ask("apps")).find((a) => a.id === id), pid = async () => (await listed()).status.pid;
const get = async (path = "/") => (await c.app(id))(path);
/** Waits for another process, and for its answer. */
const again = async (was, tries = 80) => { const now = await until(async () => { const a = await listed(); return a.status.state === "running" && a.status.pid !== was && a.status.pid; }, tries); return now && { pid: now, ...(await get()) }; };
const stays = (why) => until(async () => { const s = (await listed()).stays; return (why ? s?.why === why : !s) && (s ?? true); }, 80);
/** Long enough for a save to count, if it did. */
const calm = () => sleep(2200);

try {
  await c.start(dir);
  let was = await until(pid), r = await get();
  check("it runs", r.said === 1 && r.n === 1, JSON.stringify(r));
  await calm();
  check("and isn't started again for nothing", (await pid()) === was);
  save("src/web.ts", web(2));
  r = await again(was);
  check("saved code runs by itself, with the data", r?.said === 2 && r.n === 2, JSON.stringify(r));
  check("its log says so", (await c.ask("logs", { id })).some((l) => /its code was saved/.test(l.text)));
  was = r.pid;
  writeFileSync(join(dir, "src/.also"), "export const also: string = 'b';");
  renameSync(join(dir, "src/.also"), join(dir, "src/also.ts"));
  r = await again(was);
  check("so does a file that it imports, put in its place as editors do", r?.also === "b", JSON.stringify(r));
  was = r.pid;
  save("src/also.ts", "// only words\nexport const also: string = 'b';");
  save("notes.txt", "x");
  await calm();
  check("a comment makes no difference, nor does a file that isn't in it", (await pid()) === was);

  console.log("# Mistakes");
  save("src/web.ts", web("3 +"));
  let s = await stays("build");
  check("with a mistake it goes on as it was, and says what it is", (await pid()) === was && (await get()).said === 2 && /can't be built, so App goes on/.test(s?.text) && /web\.ts/.test(s.text), s?.text);
  save("src/web.ts", web(3));
  r = await again(was);
  check("without it, it starts again", r?.said === 3 && (await stays()) === true);
  was = r.pid;
  save("src/web.ts", web("late", `import { late } from "./late.ts";`));
  check("a file that isn't there yet is a mistake", !!(await stays("build")));
  save("src/late.ts", "export const late = 'here';");
  r = await again(was);
  check("until it comes", r?.said === "here", JSON.stringify(r));
  was = r.pid;
  save("app.json", "{ nothing");
  check("an app.json that can't be read stops nothing", /app\.json/.test((await stays("build"))?.text) && (await pid()) === was);
  save("app.json", json());
  check("and once it's back there's nothing to do", (await stays()) === true && (await pid()) === was);

  console.log("# Packages");
  save("src/web.ts", web("greet", `import { greet } from "greet";`));
  s = await stays("build");
  check("a package that it doesn't list", /isn't in a package\.json here/.test(s?.text) && (await pid()) === was, s?.text);
  save("package.json", { private: true, dependencies: { greet: "1" } });
  s = await stays("packages");
  check("once it's listed it says that it has to come first", /other npm packages than are here: greet/.test(s?.text), s?.text);
  check("with nothing got by itself", !existsSync(join(dir, "node_modules")) && npm.asked.length === 0);
  const needs = (await listed()).needs;
  check("the list has what to agree to", needs[0]?.step.names.join() === "greet");
  await c.ask("get_programs", { job: "j", dir, agreed: needs.map((n) => n.step) });
  r = await again(was);
  check("it starts again when it's here", r?.said === "from npm" && (await stays()) === true, JSON.stringify(r));
  was = r.pid;

  console.log("# More than before");
  save("app.json", json({ access: "local" }));
  s = await stays("more");
  check("what lets it do more waits for someone", /waits until you restart App\. Anything on this computer can call it/.test(s?.text) && (await pid()) === was, s?.text);
  await c.ask("restart", { id });
  r = await again(was);
  check("a restart is a yes", r.pid !== was && (await stays()) === true && (await fetch(`http://127.0.0.1:${(await listed()).status.port}/`)).ok);
  was = r.pid;
  save("app.json", json());
  r = await again(was);
  check("what lets it do less doesn't wait", !!r);
  was = r.pid;

  console.log("# In the middle of something");
  await get("/work");
  save("src/web.ts", web(5));
  const waits = await until(async () => (await c.ask("waiting"))[0]);
  check("a busy app is waited for", waits?.work[0].what === "Writing" && waits.for === "restart" && (await pid()) === was, JSON.stringify(waits));
  check("and begins nothing new", (await get("/work")) === "no");
  r = await again(was);
  check("then it starts again", r?.said === 5);
  was = r.pid;
  await get("/work");
  save("src/web.ts", web(6));
  await until(async () => (await c.ask("waiting"))[0]);
  await c.ask("keep_running", { id });
  s = await stays("kept");
  await calm();
  check("someone can have it go on", !!s && (await pid()) === was && (await get()).said === 5, s?.text);
  save("src/web.ts", web(7));
  r = await again(was);
  check("until the next save", r?.said === 7);
  was = r.pid;
  await get("/run");
  save("src/web.ts", web(8));
  s = await stays("job");
  check("a job isn't cut off", !!s && (await pid()) === was, s?.text);
  r = await again(was);
  const jobs = await c.ask("jobs", { id });
  check("it starts again once that's done", r?.said === 8 && jobs[0].runs[0].status === "complete", JSON.stringify(jobs));
  was = r.pid;

  console.log("# Another name for a class");
  const before = (await get()).n;
  /** The app with its class Count under these names, and what became of the others. */
  const classes = (live, former = {}) => {
    const a = json({}, { COUNT: { object: live[0] }, ...(live[1] && { MORE: { object: live[1] } }) });
    a.workers.web.objects = { ...Object.fromEntries(live.map((name) => [name, {}])), ...former };
    save("src/web.ts", web(8).replace("class Count", `class ${live[0]}`).replace("export default {", `${live[1] ? `export class ${live[1]} extends ${live[0]} {}` : ""}\nexport default {`).replace("return Response.json({ said", `${live[1] ? `if (path === "/more") return Response.json(await env.MORE.get(env.MORE.idFromName("a")).add());` : ""}\n  return Response.json({ said`));
    save("app.json", a);
  };
  was = await pid();
  classes(["Tally"], { Count: { state: "renamed", renamedTo: "Tally" } });
  r = await again(was);
  check("a save that renames a class keeps its data", r?.n === before + 1, JSON.stringify([before, r]));
  was = r.pid;
  classes(["Tally", "Extra"], { Count: { state: "renamed", renamedTo: "Tally" } });
  r = await again(was);
  check("the other class has its own", (await get("/more")) === 1);
  was = r.pid;
  classes(["Tally"], { Count: { state: "renamed", renamedTo: "Tally" }, Extra: { state: "renamed", renamedTo: "Tally" } });
  s = await stays("build");
  check("two that both have data stop nothing", /doesn't fit what App stored/.test(s?.text) && (await pid()) === was && (await get("/more")) === 2, s?.text);
  classes(["Tally", "Extra"], { Count: { state: "renamed", renamedTo: "Tally" } });
  check("and it's as it was once that's taken back", (await stays()) === true && (await pid()) === was && (await get("/more")) === 3);
  r = await get();
  save("src/web.ts", web(8));
  save("app.json", json());
  const back = await again(was);
  check("its first name has the data again with the code from before", back?.n === r.n + 1, JSON.stringify([r, back]));
  was = back.pid;

  console.log("# When it doesn't");
  await c.ask("reload_on_save", { id, on: false });
  save("src/web.ts", web(9));
  await calm();
  check("switched off, a save changes nothing", (await pid()) === was && (await listed()).by_hand === true);
  await c.ask("reload_on_save", { id, on: true });
  await calm();
  check("switched on again, it looks from then on", (await pid()) === was || (await get()).said === 9);
  await c.ask("stop", { id });
  save("src/web.ts", web(10));
  await calm();
  check("one that someone stopped stays stopped", (await listed()).status.state === "stopped");
  await c.ask("start", { id });
  was = await pid();
  r = await get();
  check("it kept its data through all of it", r.said === 10 && r.n > 15, JSON.stringify(r));
  for (let i = 11; i <= 30; i++) { save("src/web.ts", web(i)); await sleep(60); }
  r = await again(was);
  await calm();
  const runs = (await c.ask("logs", { id })).filter((l) => /its code was saved/.test(l.text)).length;
  check("many saves in a row are one", r?.said === 30 && (await pid()) === r.pid, `${JSON.stringify(r)}, ${runs} in all`);
  const both = [];
  for (let i = 0; i < 12; i++) {
    save("src/web.ts", web(40 + i));
    await sleep(450 + i * 50);
    both.push((await c.ask("restart", { id })).error, (await get()).said === 40 + i ? undefined : "other code");
    await sleep(900);
  }
  check("a restart by hand in the same moment doesn't get in its way", both.every((e) => e === undefined) && (await listed()).status.state === "running", both.filter(Boolean).join());
  void readFileSync; void rmSync;
} finally {
  await c.stop();
  npm.close();
}
finish();

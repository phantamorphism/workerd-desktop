// The command, with the real programs: an app opened in a new manager, in one that's open, and by
// itself. Run it with test/ui.sh.
import { execFileSync, spawn } from "node:child_process";
import { cpSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { launch, ownWindows, shot, stopCore, windowNamed, x } from "./driver.mjs";
import { alive, check, corePid, coreTree, esbuild, finish, gone, sleep, temp, tree, workerd } from "./lib.mjs";

const env = { CELL_DATA: join(temp, "data") }, manager = resolve("target/debug/Cell");
const cli = (...args) => {
  const p = spawn("node", ["packages/sdk/cli.mjs", ...args], { env: { ...process.env, ...env }, stdio: ["ignore", "pipe", "pipe"] });
  p.log = "";
  for (const s of [p.stdout, p.stderr]) s.on("data", (d) => (p.log += d));
  p.code = new Promise((r) => p.on("exit", r));
  return p;
};
const managers = () => tree(process.pid).filter((t) => t.args.startsWith(manager) && !t.args.includes("supervise")).length;
const until = async (test) => { for (let i = 0; i < 100 && !(await test()); i++) await sleep(100); return test(); };
const windows = (name) => { try { return x("search", "--onlyvisible", "--name", `^${name}$`).split("\n").length; } catch { return 0; } };
const hello = join(temp, "hello.ts"), copy = join(temp, "copy");
writeFileSync(hello, `const name: string = "one file";\nexport default { fetch: () => new Response("<title>Hello</title>From " + name, { headers: { "content-type": "text/html" } }) };\n`);
cpSync("examples/chat", copy, { recursive: true });

let p;
/** The manager shows this app's page inside it. */
const inside = (name) => p.until(name, () => p.run((name) => document.querySelector("main h2")?.textContent === name && [...document.querySelectorAll("#bar button")].some((b) => b.title === "Open in new window") && document.querySelector("#stage")?.childElementCount === 0, name), 15000);
try {
  p = await launch(manager, [resolve("examples/chat")], env);
  check("the manager opens with the app running", await p.sees("1 running", 15000) && await inside("Chat") && windows("Chat: lobby") === 0);
  shot("open-new");

  let c = cli("examples/notes");
  check("an app given later goes to the same manager", (await c.code) === 0 && await p.sees("2 running") && managers() === 1, c.log.trim().split("\n").at(-1));
  check("which shows it", await inside("Notes") || (await p.text()));
  shot("open-second");
  c = cli("examples/notes");
  check("given again, it stays as it is", (await c.code) === 0 && await inside("Notes") && await p.sees("2 running"), c.log.trim().split("\n").at(-1));
  await p.click("Open in new window");
  await windowNamed("Notes");
  c = cli("examples/notes");
  check("also in a window of its own", (await c.code) === 0 && windows("Notes") === 1 && x("getactivewindow") === (await windowNamed("Notes")), c.log.trim().split("\n").at(-1));

  c = cli(hello);
  check("a single file runs", (await c.code) === 0 && await p.sees("3 running") && await inside("hello"), c.log.trim().split("\n").at(-1));
  await sleep(700);
  shot("open-file");
  c = cli(copy);
  check("a failure reaches the terminal", (await c.code) === 1 && /has the same id/.test(c.log), c.log.trim().split("\n").at(-1));
  c = cli();
  check("with no app, the open manager comes to the front", (await c.code) === 0 && managers() === 1);

  // The window can go, and the apps go on.
  const data = env.CELL_DATA, before = coreTree(data).map((t) => t.pid);
  check("the window closes", await p.close("Cell"));
  await sleep(500);
  check("and the apps go on without it", before.length >= 5 && before.every(alive) && managers() === 0, `${before.length} processes`);
  c = cli("status");
  check("the command says what runs", (await c.code) === 0 && /with no window[^]*3 apps running:[^]*Chat[^]*hello/.test(c.log), c.log);
  p = await launch(manager, [resolve("examples/chat")], env);
  check("a new window shows them as they were", await p.sees("3 running") && await inside("Chat") && coreTree(data).map((t) => t.pid).join() === before.join());
  process.kill(tree(process.pid).find((t) => t.args.startsWith(manager)).pid, "SIGKILL");
  await p.leave();
  await sleep(300);
  check("they survive a crash of the window too", before.every(alive));
  c = cli("examples/chat");
  check("and one opens right after it", (await windowNamed("Cell", 15000)) !== null && await until(() => managers() === 1));
  c.kill("SIGINT");
  await c.code;
  check("ending the command that opened it stops everything", await gone(before) && managers() === 0);

  // Nothing is left behind by an app-less window, and a changed core takes the place of the old one.
  Object.assign(env, { CELL_DATA: join(temp, "empty") });
  p = await launch(manager, [], env);
  await p.sees("No apps yet");
  const idle = coreTree(env.CELL_DATA).map((t) => t.pid);
  check("closing a window with nothing running ends the core as well", await p.close("Cell") && idle.length >= 2 && await gone(idle));
  // Another copy of Cell, in a folder of its own, runs these apps. This one asks before it takes its place.
  const bin = join(temp, "bin");
  cpSync("target/debug/cell-core", join(bin, "cell-core"));
  const tools = { CELL_WORKERD: workerd, CELL_ESBUILD: esbuild };
  execFileSync(join(bin, "cell-core"), ["start", copy], { env: { ...process.env, ...env, ...tools, CELL_PORT: "4477" } });
  const old = coreTree(env.CELL_DATA).map((t) => t.pid);
  c = cli();
  check("with another copy of Cell running, this one asks", (await windowNamed("Cell runs already", 15000)) !== null);
  shot("another-copy");
  x("windowactivate", await windowNamed("Cell runs already"));
  await sleep(300);
  x("key", "Escape");
  check("told to leave it, it goes, and the other one stays", (await c.code) === 1 && corePid(env.CELL_DATA) === old[0], c.log.trim().split("\n").at(-1));
  // One that says it can start, and then doesn't.
  const bad = join(temp, "bad");
  cpSync(manager, join(bad, "Cell"));
  writeFileSync(join(bad, "cell-core"), '#!/bin/sh\n[ "$1" = check ]\n', { mode: 0o755 });
  const agree = async () => { x("windowactivate", await windowNamed("Cell runs already", 15000)); await sleep(300); x("key", "Return"); };
  const failing = spawn(join(bad, "Cell"), [], { env: { ...process.env, ...env, ...tools }, stdio: ["ignore", "ignore", "pipe"] });
  let problem = "";
  failing.stderr.on("data", (d) => (problem += d));
  await agree();
  check("one that fails after all puts the other back, with its apps", (await windowNamed("Cell can't start", 15000)) !== null && problem.includes("The one before runs again") && await until(() => coreTree(env.CELL_DATA).length === old.length) && await gone(old), problem.trim().split("\n").at(-1));
  x("key", "Return");
  await new Promise((r) => failing.on("exit", r));
  const again = coreTree(env.CELL_DATA).map((t) => t.pid);
  const started = launch(manager, [], env);
  await agree();
  p = await started;
  check("told to take over, it does, and starts the same apps", await p.sees("1 running", 15000) && await gone(again) && corePid(env.CELL_DATA) !== again[0]);
  check("at the same port for a browser", (await fetch("http://127.0.0.1:4477/", { redirect: "manual" })).status === 302);
  check("stop ends the window too", stopCore(env.CELL_DATA).includes("Cell has stopped") && await until(() => managers() === 0));
  await p.leave();
  p = await launch(manager, [], env);
  await p.sees("1 running", 15000);
  process.kill(corePid(env.CELL_DATA), "SIGKILL");
  check("a core that crashes says so in the window", (await windowNamed("Cell stopped")) !== null);
  shot("core-crash");
  x("key", "Return");
  check("and nothing is left", await until(() => managers() === 0) && !coreTree(env.CELL_DATA).some((t) => alive(t.pid)));
  await p.leave();
  Object.assign(env, { CELL_DATA: data });

  c = cli("--standalone", "examples/chat");
  const w = await windowNamed("Chat: lobby", 20000);
  check("--standalone opens it without the manager", w !== null && managers() === 0, w ? "" : c.log);
  let all = tree(c.pid).map((t) => t.pid);
  x("windowactivate", w);
  await sleep(300);
  x("key", "alt+F4");
  const code = await c.code;
  check("closing it ends the command, and leaves nothing", code === 0 && all.length >= 3 && await gone(all), `code ${code}, ${all.length} processes`);

  Object.assign(env, ownWindows(join(temp, "own")));
  for (const args of [[hello, "--standalone"], [hello]]) {
    c = cli(...args);
    check(`${args.length > 1 ? "a file runs by itself" : "or in a new manager"}`, (await windowNamed("hello", 20000)) !== null, "");
    all = [...tree(c.pid), ...coreTree(env.CELL_DATA)].map((t) => t.pid);
    c.kill("SIGTERM");
    await c.code;
    check("and ending the command leaves nothing", all.length >= 3 && await gone(all));
  }
} catch (e) {
  shot("failure");
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
  await p?.quit("Cell").catch(() => {});
}
finish();

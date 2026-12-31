// The command, with the real programs: an app opened in a new manager, in one that's open, and by
// itself. Run it with test/ui.sh.
import { spawn } from "node:child_process";
import { cpSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { launch, ownWindows, shot, windowNamed, x } from "./driver.mjs";
import { check, finish, gone, sleep, temp, tree } from "./lib.mjs";

const env = { WORKERD_DESKTOP_DATA: join(temp, "data") }, manager = resolve("target/debug/manager");
const cli = (...args) => {
  const p = spawn("node", ["packages/sdk/cli.mjs", ...args], { env: { ...process.env, ...env }, stdio: ["ignore", "pipe", "pipe"] });
  p.log = "";
  for (const s of [p.stdout, p.stderr]) s.on("data", (d) => (p.log += d));
  p.code = new Promise((r) => p.on("exit", r));
  return p;
};
const managers = () => tree(process.pid).filter((t) => t.args.startsWith(manager) && !t.args.includes("supervise")).length;
const windows = (name) => { try { return x("search", "--onlyvisible", "--name", `^${name}$`).split("\n").length; } catch { return 0; } };
const hello = join(temp, "hello.ts"), copy = join(temp, "copy");
writeFileSync(hello, `const name: string = "one file";\nexport default { fetch: () => new Response("<title>Hello</title>From " + name, { headers: { "content-type": "text/html" } }) };\n`);
cpSync("examples/chat", copy, { recursive: true });

let p;
/** The manager shows this app's page inside it. */
const inside = (name) => p.until(name, () => p.run((name) => document.querySelector("main h2")?.textContent === name && [...document.querySelectorAll("#head button")].some((b) => b.textContent === "Open in new window") && document.querySelector("#stage")?.childElementCount === 0, name), 15000);
try {
  p = await launch(manager, [resolve("examples/chat")], env);
  check("the manager opens with the app running", await p.sees("Running on port", 15000) && await inside("Chat") && windows("Chat: lobby") === 0);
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
  check("closing the manager stops everything", await p.quit("Workerd Manager"));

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
    all = tree(c.pid).map((t) => t.pid);
    c.kill("SIGTERM");
    await c.code;
    check("and ending the command leaves nothing", all.length >= 3 && await gone(all));
  }
} catch (e) {
  shot("failure");
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
  await p?.quit("Workerd Manager").catch(() => {});
}
finish();

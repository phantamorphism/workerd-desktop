// Milestone 1 in a window: one app as its own program. Run it with test/ui.sh.
import { spawn } from "node:child_process";
import { cpSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { shot, typeInto, windowNamed, x } from "./driver.mjs";
import { check, finish, gone, sleep, temp, tree } from "./lib.mjs";

const run = (dir) => {
  const p = spawn("target/debug/shell", [dir], { env: { ...process.env, CELL_DATA: join(temp, "data") }, stdio: ["ignore", "ignore", "pipe"] });
  p.log = "";
  p.stderr.on("data", (d) => (p.log += d));
  p.exited = new Promise((r) => p.on("exit", r));
  return p;
};
const until = async (test) => { for (let i = 0; i < 80 && !test(); i++) await sleep(100); return test(); };

let p = run("examples/notes");
let w = await windowNamed("Notes");
check("the app opens in its own window", w !== null, w ? "" : p.log);
await sleep(700);
await typeInto(w, "one");
check("typing reaches its worker", await until(() => p.log.includes("saving a note of 3 characters")));
shot("shell");
let kids = tree(p.pid).map((t) => t.pid);
x("windowclose", w); // Destroys the window outright, which the app has to survive cleanly.
await p.exited;
check("closing its last window stops everything", await gone(kids));

p = run("examples/notes");
w = await windowNamed("Notes");
await sleep(1200);
shot("shell-again");
kids = tree(p.pid).map((t) => t.pid);
process.kill(tree(p.pid).find((t) => t.args.includes("--control-fd")).pid, "SIGKILL");
check("a crash is shown to the user", (await windowNamed("This app can't run")) !== null);
await sleep(400);
shot("shell-crash");
await until(() => /starts again in 1 s/.test(p.log) && tree(p.pid).some((t) => t.args.includes("--control-fd")));
check("and the app comes back by itself", (await windowNamed("Notes")) !== null);
p.kill("SIGKILL");
await p.exited;
check("killing the shell stops everything", await gone(kids));

const broken = join(temp, "broken");
cpSync("examples/chat", broken, { recursive: true });
writeFileSync(join(broken, "app.json"), "{}");
p = run(resolve(broken));
check("so is a mistake in app.json", (await windowNamed("This app can't run")) !== null && /app\.json: missing field `id`/.test(p.log), p.log.trim());
p.kill();
finish();

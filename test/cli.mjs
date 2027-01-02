// The command, as npm installs it, with small scripts in place of the desktop programs.
import { spawn, spawnSync } from "node:child_process";
import { cpSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { alive, check, finish, gone, temp } from "./lib.mjs";

const modules = join(realpathSync(temp), "node_modules"), system = `${process.platform}-${process.arch}`;
const write = (file, text, mode) => { mkdirSync(join(file, ".."), { recursive: true }); writeFileSync(file, text, { mode }); };
cpSync("packages/sdk", join(modules, "@phantamorphism/cell"), { recursive: true });
write(join(modules, "workerd/package.json"), `{"main":"main.js"}`);
write(join(modules, "workerd/main.js"), `exports.default = "/the/workerd";`);
write(join(modules, "esbuild/package.json"), `{"main":"main.js"}`);
write(join(modules, "esbuild/main.js"), "");
write(join(modules, `@esbuild/${system}/package.json`), "{}");
const cli = join(modules, "@phantamorphism/cell/cli.mjs"), data = join(temp, "data"), work = join(realpathSync(temp), "work");
const env = { ...process.env, CELL_DATA: data, DISPLAY: ":0" };
mkdirSync(work);
const run = (...args) => { const r = spawnSync("node", [cli, ...args], { cwd: work, env, encoding: "utf8" }); return { code: r.status, out: r.stdout.trim(), err: r.stderr.trim() }; };

let r = run();
check("a system without programs is told so", r.code === 1 && r.err.includes(`no Cell for ${system}`), r.err);
write(join(modules, `@phantamorphism/cell-${system}/package.json`), "{}");
for (const name of ["Cell", "shell", "cell-core"]) {
  write(join(modules, `@phantamorphism/cell-${system}/bin/${name}`), `#!/bin/sh
if [ -n "$HANG" ] && [ ${name} != cell-core ]; then echo $$; exec sleep 60; fi
echo "${name}|$*|$CELL_WORKERD|$CELL_ESBUILD"
[ -z "$SAY" ] || echo "$CELL_DATA|$CELL_PORT|$CELL_LISTEN|$CELL_NAME"
exit \${CODE:-0}
`, 0o755);
}
const tools = `/the/workerd|${join(modules, `@esbuild/${system}/bin/esbuild`)}`;
write(join(work, "app/app.json"), "{}");

check("with no app, the manager opens", run().out === `Cell||${tools}`, run().out);
r = run("app");
check("a folder opens in the manager", r.out === `Cell|${work}/app|${tools}`, r.out + r.err);
check("so does its app.json", run("app/app.json").out === r.out);
r = run("app", "--standalone");
check("--standalone runs it by itself", r.out === `shell|${work}/app|${tools}` && run("--standalone", "app").out === r.out, r.out);

for (const c of ["status", "stop", "start"]) check(`cell ${c} asks the core`, run(c).out === `cell-core|${c}|${tools}`, run(c).out);
check("install and update hand on what they were given", run("install", "a/b", "--yes").out === `cell-core|install a/b --yes|${tools}` && run("update").out === `cell-core|update|${tools}` && run("update", "Chat").out === `cell-core|update Chat|${tools}`, run("install", "a/b").out);
check("start takes an app too", run("start", "app").out === `cell-core|start ${work}/app|${tools}`);
check("--headless needs no window", run("--headless").out === `cell-core|open|${tools}` && run("app", "--headless").out === `cell-core|open ${work}/app|${tools}`);
check("also for one app by itself", run("app", "--headless", "--standalone").out === `cell-core|run ${work}/app|${tools}`);
check("backup names an app as Cell does, and passes on what it's told", run("backup", "notes", "--to", "/there", "--every", "6").out === `cell-core|backup notes --to /there --every 6|${tools}` && run("backup").out === `cell-core|backup|${tools}`, run("backup", "notes", "--to", "/there").out);
check("so do copies and restore", run("copies", "notes").out === `cell-core|copies notes|${tools}` && run("restore", "notes", "abcd").out === `cell-core|restore notes abcd|${tools}`);
check("and restart", run("restart", "notes").out === `cell-core|restart notes|${tools}`);
check("and secret", run("secret", "notes", "KEY", "--delete").out === `cell-core|secret notes KEY --delete|${tools}` && run("secret", "notes").out === `cell-core|secret notes|${tools}`);
check("and set", run("set", "notes", "most", "50").out === `cell-core|set notes most 50|${tools}` && run("set", "notes", "most", "--default").out === `cell-core|set notes most --default|${tools}`);
r = run("secret", "notes", "KEY", "hush");
check("which takes no value there, and doesn't say it", r.code === 2 && r.err.includes("isn't part of the command") && !r.err.includes("hush"), r.err);
env.DISPLAY = ""; env.WAYLAND_DISPLAY = "";
if (process.platform === "linux") check("a machine without a screen gets that by itself", run("app").out === `cell-core|open ${work}/app|${tools}` && run("app", "--standalone").out === `cell-core|run ${work}/app|${tools}`);
env.DISPLAY = ":0";
env.SAY = "1";
check("options reach the core", run("--headless", "--port", "4500", "--listen", "0.0.0.0", "--data", "here", "--name", "a").out.endsWith(`\n${work}/here|4500|0.0.0.0|a`));
delete env.SAY;

write(join(work, "Hello World.ts"), "export default {}");
write(join(work, "other/Hello World.ts"), "export default {}");
r = run("Hello World.ts");
const dir = r.out.split("|")[1], made = JSON.parse(readFileSync(join(dir, "app.json")));
check("a file gets an app of its own", dir.startsWith(join(data, "files/file.hello-world-")) && made.name === "Hello World" && made.workers.web.main === join(work, "Hello World.ts"), JSON.stringify(made));
writeFileSync(join(dir, "app.json"), JSON.stringify({ ...made, name: "Renamed" }));
check("which is the same one next time, with what was changed", run("Hello World.ts", "--standalone").out.split("|")[1] === dir && readFileSync(join(dir, "app.json"), "utf8").includes("Renamed"));
check("and another's for a file elsewhere", run("other/Hello World.ts").out.split("|")[1] !== dir);

write(join(work, "notes.txt"), "");
for (const [args, says] of [
  [["nowhere"], "there is no such file or folder"], [["other"], "other has no app.json"], [["notes.txt"], "isn't an app.json or a worker"],
  [["app", "other"], "one app at a time"], [["--standalone"], "Name the app to run"], [["--wat"], "Unknown option '--wat'"],
  [["status", "app"], "takes no app"], [["start", "app", "--standalone"], "is for the manager's apps"], [["--headless", "--port", "x"], "give a number"],
  [["install"], "Give the address of a Git repository"], [["app", "--yes"], "--yes is for cell install"],
  [["copies"], "Name the app"], [["restore", "notes"], "Name the app and the backup"], [["app", "--to", "x"], "goes with cell backup"],
]) {
  r = run(...args);
  check(`${args.join(" ")}: ${says}`, r.code === 2 && r.err.includes(says) && !r.out, r.err.split("\n")[0]);
}
env.CODE = "3";
check("the program's exit code is the command's", run("app").code === 3);
env.HANG = "1";
for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) {
  const p = spawn("node", [cli, "app"], { cwd: work, env, stdio: ["ignore", "pipe", "inherit"] });
  const pid = +(await new Promise((r) => p.stdout.once("data", r)));
  const up = alive(pid);
  p.kill(signal);
  check(`${signal} ends the program too`, up && (await gone([pid, p.pid])));
}
finish();

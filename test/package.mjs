// Milestone 6: a published app, taken out of its package and run with none of this repo around it.
// Run it with test/ui.sh. Linux only.
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { shot, typeInto, windowNamed, x } from "./driver.mjs";
import { buckets, check, finish, gone, queues, site, sleep, temp, tree } from "./lib.mjs";

const make = (dir) => /^Made (.+)$/m.exec(execFileSync("node", ["scripts/package.mjs", dir], { stdio: ["ignore", "pipe", "ignore"] }).toString())[1];
const made = make("examples/notes");
const root = join(temp, "installed"), home = join(temp, "home");
mkdirSync(home);
execFileSync("dpkg-deb", ["-x", made, root]);
const files = readdirSync(root, { recursive: true }).map(String);
check("it has its own name", files.includes("usr/bin/notes") && files.some((f) => f.endsWith(".desktop")));
check("it holds no source and no esbuild", !files.some((f) => /\.ts$|esbuild/.test(f)), files.filter((f) => f.startsWith("usr/lib/")).join(" "));
const app = files.find((f) => f.endsWith("app/app.json"));
check("and names nothing outside it", !readFileSync(join(root, app), "utf8").includes("target/"));

const run = (...args) => start("notes", args);
const start = (program, args = []) => {
  const p = spawn(join(root, "usr/bin", program), args, { cwd: home, env: { ...process.env, HOME: home }, stdio: ["ignore", "ignore", "pipe"] });
  p.log = "";
  p.stderr.on("data", (d) => (p.log += d));
  p.exited = new Promise((r) => p.on("exit", r));
  return p;
};
let p = run();
try {
  let w = await windowNamed("Notes", 15000);
  check("it opens in its own window", w !== null, w ? "" : p.log);
  await sleep(700);
  await typeInto(w, "from a package");
  await sleep(500);
  check("its worker and its vault answer", p.log.includes("saving a note of 14 characters") && !/web: .*rror/.test(p.log), p.log.trim());
  shot("package");
  const all = tree(p.pid), outside = all.filter((t) => t.args.includes(resolve("."))).map((t) => t.args);
  check("nothing it runs is from the repo", all.length >= 3 && !outside.length, outside.join(" | "));
  x("windowactivate", w);
  await sleep(300);
  x("key", "alt+F4");
  await p.exited;
  check("closing it stops everything", await gone(all.map((t) => t.pid)));
  p = run(resolve("examples/chat"));
  w = await windowNamed("Notes", 15000);
  check("it only ever runs its own app", w !== null);
  await sleep(1000);
  shot("package-again");
  const { DatabaseSync } = await import("node:sqlite");
  const stored = readdirSync(process.env.XDG_DATA_HOME, { recursive: true }).map(String).find((f) => /web\.Notes\/[0-9a-f]{64}\.sqlite$/.test(f));
  const rows = new DatabaseSync(join(process.env.XDG_DATA_HOME, stored), { readOnly: true }).prepare("SELECT text FROM notes").all();
  check("its note is there after a restart", rows.length === 1 && rows[0].text === "from a package", stored);

  // Another one, with buckets.
  p.kill();
  await p.exited;
  execFileSync("dpkg-deb", ["-x", make("test/bucket"), root]);
  p = start("bucket");
  check("a published app with buckets opens", (await windowNamed("Bucket", 15000)) !== null, p.log);
  const kept = readdirSync(process.env.XDG_DATA_HOME, { recursive: true }).map(String), port = kept.find((f) => /dev\.example\.bucket\/port$/.test(f));
  const wrong = await buckets(`http://127.0.0.1:${readFileSync(join(process.env.XDG_DATA_HOME, port), "utf8")}`);
  check("and they do what R2 does", wrong.length === 0, wrong.join("\n"));

  // And one with queues.
  p.kill();
  await p.exited;
  execFileSync("dpkg-deb", ["-x", make("test/queue"), root]);
  p = start("queue");
  check("a published app with queues opens", (await windowNamed("Queue", 15000)) !== null, p.log);
  const at = readdirSync(process.env.XDG_DATA_HOME, { recursive: true }).map(String).find((f) => /dev\.example\.queue\/port$/.test(f));
  const origin = `http://127.0.0.1:${readFileSync(join(process.env.XDG_DATA_HOME, at), "utf8")}`, got = await queues((path, opts) => fetch(origin + path, opts)), right = JSON.parse(readFileSync("test/queue/expected.json"));
  const not = Object.keys(right).filter((k) => JSON.stringify(got[k]) !== JSON.stringify(right[k]));
  check("and they work as on Cloudflare", not.length === 0, not.join());

  // And one with menus, notifications and an icon in the tray, whose pictures it has to bring along.
  p.kill();
  await p.exited;
  execFileSync("dpkg-deb", ["-x", make("examples/timer"), root]);
  const tray = spawn(resolve("target/debug/examples/tray"), [], { stdio: ["pipe", "pipe", "ignore"] });
  let icons = "";
  tray.stdout.on("data", (d) => { icons += d; });
  p = start("timer");
  check("a published app with an icon in the tray opens", (await windowNamed("Timer", 15000)) !== null, p.log);
  await sleep(1500);
  check("and its menu and its icon are there", icons.includes("Start 25 minutes") && icons.includes("Quit Timer") && !/can't|doesn't show|No such file/.test(p.log) && readdirSync(root, { recursive: true }).some((f) => String(f).endsWith("app/tray.png")), icons + p.log);
  shot("package-timer");
  tray.stdin.write("Quit Timer\n");
  await Promise.race([p.exited, sleep(8000)]);
  check("from where it can be quit", p.exitCode !== null);
  tray.kill();

  // And one with folders of files.
  p.kill();
  await p.exited;
  execFileSync("dpkg-deb", ["-x", make("test/site"), root]);
  p = start("site");
  check("a published app with files of its own opens", (await windowNamed("Files", 15000)) !== null || (await windowNamed("Site", 1000)) !== null, p.log);
  const file = readdirSync(process.env.XDG_DATA_HOME, { recursive: true }).map(String).find((f) => /dev\.example\.site\/port$/.test(f));
  const served = await site(`http://127.0.0.1:${readFileSync(join(process.env.XDG_DATA_HOME, file), "utf8")}`), want = JSON.parse(readFileSync("test/site/expected.json"));
  const differs = Object.keys(want).filter((k) => JSON.stringify(served[k]) !== JSON.stringify(want[k]));
  check("and it serves them as on Cloudflare", differs.length === 0, differs.join());

  // And one that loads code.
  p.kill();
  await p.exited;
  execFileSync("dpkg-deb", ["-x", make("test/loader"), root]);
  p = start("loader");
  check("a published app that loads code opens", (await windowNamed("Loader", 15000)) !== null, p.log);
  const where = readdirSync(process.env.XDG_DATA_HOME, { recursive: true }).map(String).find((f) => /dev\.example\.loader\/port$/.test(f));
  const calls = await (await fetch(`http://127.0.0.1:${readFileSync(join(process.env.XDG_DATA_HOME, where), "utf8")}/calls`)).json(), known = JSON.parse(readFileSync("test/loader/expected.json"));
  const unlike = Object.keys(known).filter((k) => JSON.stringify(calls[k]) !== JSON.stringify(known[k]));
  check("and loads it as on Cloudflare", unlike.length === 0, unlike.join());

  // And one whose job needs another program and data, each from a folder of its own.
  p.kill();
  await p.exited;
  const needy = join(temp, "needy");
  for (const [file, text] of Object.entries({
    "app.json": JSON.stringify({ id: "dev.example.needy", name: "Needy", version: "0.1.0", access: "local", compatibilityDate: "2026-12-01", workers: { web: { main: "web.js", bindings: { J: { job: "say" } } } }, windows: { main: { title: "Needy" } },
      jobs: { say: { command: ["./start.sh", "{program:reader}", "{file:words}"] } }, programs: { reader: [{ file: "tools/reader.sh" }] }, files: { words: [{ file: "data" }] } }),
    "web.js": "export default { async fetch(req, env) { const run = await env.J.create(); let s; do { await new Promise((r) => setTimeout(r, 100)); s = await run.status(); } while (!['complete', 'errored'].includes(s.status)); return Response.json(s); } };",
    "start.sh": '#!/bin/sh\n"$1" "$2/a model.txt"\n', "tools/reader.sh": '#!/bin/sh\ncat "$1"\n', "data/a model.txt": "what the model knows",
  })) {
    mkdirSync(dirname(join(needy, file)), { recursive: true });
    writeFileSync(join(needy, file), text, { mode: 0o755 });
  }
  execFileSync("dpkg-deb", ["-x", make(needy), root]);
  rmSync(needy, { recursive: true });
  p = start("needy");
  check("a published app that came with data opens", (await windowNamed("Needy", 15000)) !== null, p.log);
  const told = readdirSync(process.env.XDG_DATA_HOME, { recursive: true }).map(String).find((f) => /dev\.example\.needy\/port$/.test(f));
  const answer = await (await fetch(`http://127.0.0.1:${readFileSync(join(process.env.XDG_DATA_HOME, told), "utf8")}/`)).text();
  check("and its job finds the program and the data that it took along", answer.includes("what the model knows"), answer);
} catch (e) {
  check("the test ran to its end", false, e.stack);
}
p.kill();
await p.exited;
finish();

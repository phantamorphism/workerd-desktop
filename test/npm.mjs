// The npm packages, installed in an empty project and run with none of this repo around them. Run
// `npm run npm` first, and this with test/ui.sh.
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { ownWindows, shot, windowNamed, x } from "./driver.mjs";
import { check, coreTree, finish, gone, sleep, temp, tree } from "./lib.mjs";

const home = join(temp, "home"), project = join(temp, "project");
mkdirSync(home);
mkdirSync(project);
writeFileSync(join(project, "package.json"), "{}");
writeFileSync(join(project, "hello.ts"), `export default { fetch: () => new Response("<h1>From npm</h1>", { headers: { "content-type": "text/html" } }) };`);
writeFileSync(join(project, "app.json"), JSON.stringify({ id: "dev.example.npm", name: "Npm", compatibilityDate: "2026-12-01", workers: { web: { main: "hello.ts" } }, windows: { main: {} } }));
const packed = readdirSync("dist/npm").filter((f) => f.endsWith(".tgz")).map((f) => resolve("dist/npm", f));
// The other systems' packages aren't published, and npm goes on without an optional one.
execFileSync("npm", ["install", "--no-audit", "--no-fund", "--loglevel", "error", ...packed], { cwd: project, stdio: "inherit" });

for (const [args, title, manager] of [[["."], "Npm", true], [["hello.ts"], "hello", true], [[".", "--standalone"], "Npm", false]]) {
  const p = spawn("npx", ["--no-install", "@phantamorphism/cell", ...args], { cwd: project, env: { ...process.env, ...ownWindows(join(home, "data")), HOME: home }, stdio: ["ignore", "ignore", "pipe"] });
  p.log = "";
  p.stderr.on("data", (d) => (p.log += d));
  const code = new Promise((r) => p.on("exit", r));
  const w = await windowNamed(title, 20000), main = await windowNamed("Cell", manager ? 8000 : 500);
  await sleep(500);
  shot(`npm-${args.length}-${title}`);
  const all = [...tree(p.pid), ...coreTree(join(home, "data"))], repo = all.filter((t) => t.args.includes(resolve("."))).map((t) => t.args);
  check(`npx @phantamorphism/cell ${args.join(" ")}`, w !== null && (main !== null) === manager, w ? "" : p.log);
  check("  runs nothing from the repo", all.length >= 4 && !repo.length, repo.join(" | "));
  x("windowactivate", main ?? w);
  await sleep(300);
  x("key", "alt+F4");
  const closed = (await code) === 0;
  if (manager) execFileSync("npx", ["--no-install", "@phantamorphism/cell", "stop"], { cwd: project, env: { ...process.env, CELL_DATA: join(home, "data"), HOME: home } });
  check(`  and leaves nothing when it's ${manager ? "stopped" : "closed"}`, closed && await gone(all.map((t) => t.pid)));
}
finish();

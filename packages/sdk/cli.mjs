#!/usr/bin/env node
// Runs apps from a terminal: cell [folder or file] [--standalone]
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, realpathSync, statSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { homedir } from "node:os";
import { basename, dirname, extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

const HELP = `Runs apps made of Workers and Durable Objects as desktop apps.

  cell                         opens the manager
  cell <folder>                opens the app in the manager
  cell <file>                  the same, for one worker with no app.json
  cell <folder> --standalone   runs it by itself, without the manager

The command ends when the window closes, or at once if the manager was open already.`;

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url)), repo = resolve(here, "../..");

function stop(message, code = 2) {
  console.error(message);
  process.exit(code);
}

/** The folder of the app that someone named. */
function appFolder(named) {
  if (!existsSync(named)) stop(`${named}: there is no such file or folder`);
  const path = realpathSync(named);
  if (statSync(path).isDirectory()) {
    if (!existsSync(join(path, "app.json"))) stop(`${named} has no app.json. To run a single worker, name its file.`);
    return path;
  }
  if (basename(path) === "app.json") return dirname(path);
  if (!/^\.[cm]?[jt]sx?$/.test(extname(path))) stop(`${named} isn't an app.json or a worker in JavaScript or TypeScript`);
  return folderFor(path);
}

/** A lone worker gets a folder with an app.json of its own. It's kept, so what's changed there stays. */
function folderFor(file) {
  const name = basename(file, extname(file));
  const slug = name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 40) || "worker";
  // The file's path is part of the id, so two files with one name don't share their data.
  const id = `file.${slug}-${createHash("sha256").update(file).digest("hex").slice(0, 8)}`;
  const dir = join(dataFolder(), "files", id), before = join(dataFolder(), "../workerd-desktop/files", id);
  // Cell's name before. The manager knows that folder, so the app stays there.
  if (!process.env.CELL_DATA && existsSync(before)) return before;
  mkdirSync(dir, { recursive: true });
  const app = { id, name, compatibilityDate: "2026-12-01", workers: { web: { main: file } }, windows: { main: {} } };
  try {
    writeFileSync(join(dir, "app.json"), JSON.stringify(app, null, 2) + "\n", { flag: "wx" });
  } catch (e) { if (e.code !== "EEXIST") throw e; }
  return dir;
}

function dataFolder() {
  if (process.env.CELL_DATA) return resolve(process.env.CELL_DATA);
  const mac = process.platform === "darwin";
  return join(mac ? join(homedir(), "Library/Application Support") : process.env.XDG_DATA_HOME || join(homedir(), ".local/share"), "cell");
}

/** The folder with the desktop programs, and what they need to know. */
function programs() {
  return existsSync(join(repo, "crates/manager/Cargo.toml")) ? built() : installed();
}

/** In a copy of the repo, builds them. */
function built() {
  if (spawnSync("cargo", ["--version"]).error) stop("Building Cell needs Rust 1.92 or later: https://rustup.rs", 1);
  // Cargo says what it does on stderr, so stdout stays the app's.
  for (const [cmd, ...args] of [[process.execPath, "scripts/prepare.mjs"], ["cargo", "build", "--workspace", "--bins"]]) {
    const { status } = spawnSync(cmd, args, { cwd: repo, stdio: "inherit" });
    if (status !== 0) process.exit(status ?? 1);
  }
  return { bin: join(repo, "target/debug"), env: {} };
}

/** From npm, they come ready-made, and workerd and esbuild from their own packages. */
function installed() {
  const system = `${process.platform}-${process.arch}`;
  let bin;
  try { bin = join(dirname(require.resolve(`@phantamorphism/cell-${system}/package.json`)), "bin"); } catch {
    stop(`There is no Cell for ${system} here. If your system is a Mac or Linux, install it again without leaving out optional packages.`, 1);
  }
  const esbuild = createRequire(require.resolve("esbuild")).resolve(`@esbuild/${system}/package.json`);
  return { bin, env: { CELL_WORKERD: require("workerd").default, CELL_ESBUILD: join(dirname(esbuild), "bin/esbuild") } };
}

let args;
try {
  args = parseArgs({ allowPositionals: true, options: { standalone: { type: "boolean" }, help: { type: "boolean", short: "h" }, version: { type: "boolean", short: "v" } } });
} catch (e) { stop(`${e.message}\n\n${HELP}`); }
const { values, positionals } = args;
if (values.help) { console.log(HELP); process.exit(0); }
if (values.version) { console.log(JSON.parse(readFileSync(join(here, "package.json"), "utf8")).version); process.exit(0); }
if (positionals.length > 1) stop("Name one app at a time.");
if (values.standalone && !positionals.length) stop("Name the app to run, for example: cell examples/notes --standalone");

const app = positionals.map(appFolder);
const { bin, env } = programs();
const child = spawn(join(bin, values.standalone ? "shell" : "manager"), app, { stdio: "inherit", env: { ...process.env, ...env } });
child.on("error", (e) => stop(e.message, 1));
child.on("exit", (code) => process.exit(code ?? 1));
// Ending this command ends the program too, which then stops all that it started.
for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) process.on(signal, () => child.kill(signal));

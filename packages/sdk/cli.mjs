#!/usr/bin/env node
// Runs apps from a terminal: cell [folder or file] [--standalone] [--headless]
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

Apps in the manager go on when its window closes.

  cell status                  says what runs, and its address for a browser
  cell stop                    stops all of it
  cell restart <app>           starts an app again with the code it has now, and the extensions
                               of it that run
  cell start [folder]          starts it in the background, with no window

  cell install <address>       adds an app from a Git repository, and runs it
  cell update [app]            gets new versions of the apps that came from Git
  cell get <app or folder>     gets the npm packages and the programs that an app needs on this
                               computer, once you agree to how
  cell secret <app>            lists the passwords and keys that an app asks for
  cell secret <app> <name>     sets one. It asks for the value without showing it, or reads
                               it from another program: cell secret notes KEY < key.txt
  cell set <app>               lists the settings of an app that aren't secret, such as an address
  cell set <app> <name> <value>    fills one in, for this computer. With --default in place of the
                               value, it's the app's own again
  cell backup [app]            copies the data of one app, or of all, to the place for backups
  cell backup --to <place>     says where that is from now on: a folder, s3://<bucket>,
                               r2://<account>/<bucket>, or off
  cell copies <app>            lists an app's backups
  cell restore <app> <backup>  puts its data back to how it was then
  cell data <app>              says what an app stores, also of classes that it doesn't have any more
  cell data <app> <class> --delete    deletes what one of them stored, for good

Your accounts, for the apps that you let use them:

  cell connect                 says which are linked, and which apps ask for them
  cell connect github          links one: github or cloudflare. A token comes from another program:
                               cell connect cloudflare < token.txt
  cell disconnect github       takes it away from every app, and forgets it
  cell allow <app> github      lets an app use it. With --no it can't any more

On the internet, for whoever has a pass:

  cell share <app>             puts an app on the internet, through Tailscale
  cell share                   says what's shared, and where
  cell unshare <app>           takes it off again
  cell pass <app> <who> [days] makes a pass for it. It's shown once
  cell pass <app>              lists its passes
  cell end-pass <app> <who>    ends one
  cell tunnel cloudflare <tunnel>    uses a tunnel of yours at Cloudflare instead, and then
  cell share <app> <name>      takes the name that leads to it, such as notes.example.com

With no window, for a container or a machine without a screen:

  cell [folder] --headless                the manager, for a browser, until Ctrl-C
  cell <folder> --standalone --headless   one app by itself, until Ctrl-C

  --port <number>     where a browser finds it. The usual one is the first that's free from 4400
  --listen <address>  who can reach that port: 127.0.0.1, or 0.0.0.0 in a container
  --data <folder>     another set of apps and data, which can run beside the usual one
  --name <name>       what to call it, when there are several
  --now               with stop, restart, update and restore: doesn't wait for an app that says
                      it's in the middle of something
  --yes               with install, update, get and data, or an app that runs with no window: go ahead
                      without asking
  --delete            with secret and data: deletes it
  --scripts           with get: also runs the install scripts that npm packages come with
  --region <name>     with backup: where an S3 bucket is, such as eu-west-1
  --endpoint <url>    with backup: the address of another server that speaks S3
  --every <hours>     with backup: how long from one to the next. The usual is 1
  --days <number>     with backup: how long they're kept. The usual is 30`;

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

/** The folder with the programs, and what they need to know. */
function programs(build) {
  return existsSync(join(repo, "crates/manager/Cargo.toml")) ? built(build) : installed();
}

/** The version that Cell put in place when it updated itself, for as long as the clone is as it was then. */
function kept() {
  if (process.env.CELL_DATA) return null;
  let current;
  try { current = JSON.parse(readFileSync(join(dataFolder(), "versions/current.json"), "utf8")); } catch { return null; }
  const git = (...args) => { const r = spawnSync("git", ["-C", repo, ...args], { encoding: "utf8" }); return r.status === 0 ? r.stdout.trim() : null; };
  const same = current.repo === realpathSync(repo) && current.head === git("rev-parse", "HEAD") && git("status", "--porcelain", "--untracked-files=no") === "";
  return same && existsSync(join(current.dir, "cell-core")) ? { bin: current.dir, env: {} } : null;
}

/** In a copy of the repo, builds them. The core alone needs no webview. */
function built(build) {
  const ready = kept();
  if (ready) return ready;
  const bin = join(repo, "target/debug"), prepare = [process.execPath, "scripts/prepare.mjs"], cargo = (...what) => ["cargo", "build", ...what, "--bins"];
  const steps = { all: [prepare, cargo("--workspace")], core: [cargo("-p", "cell-core")], nothing: [] }[build === "nothing" && !existsSync(join(bin, "cell-core")) ? "core" : build];
  if (steps.length && spawnSync("cargo", ["--version"]).error) stop("Building Cell needs Rust 1.92 or later: https://rustup.rs", 1);
  // Cargo says what it does on stderr, so stdout stays the app's.
  for (const [cmd, ...args] of steps) {
    const { status } = spawnSync(cmd, args, { cwd: repo, stdio: "inherit" });
    if (status !== 0) process.exit(status ?? 1);
  }
  return { bin, env: tools() };
}

/** workerd and esbuild, from their own packages. */
function tools() {
  const esbuild = createRequire(require.resolve("esbuild")).resolve(`@esbuild/${process.platform}-${process.arch}/package.json`);
  return { CELL_WORKERD: require("workerd").default, CELL_ESBUILD: join(dirname(esbuild), "bin/esbuild") };
}

/** From npm, they come ready-made. */
function installed() {
  const system = `${process.platform}-${process.arch}`;
  let bin;
  try { bin = join(dirname(require.resolve(`@phantamorphism/cell-${system}/package.json`)), "bin"); } catch {
    stop(`There is no Cell for ${system} here. If your system is a Mac or Linux, install it again without leaving out optional packages.`, 1);
  }
  return { bin, env: tools() };
}

const flag = { type: "boolean" }, text = { type: "string" };
let args;
try {
  args = parseArgs({ allowPositionals: true, options: { standalone: flag, headless: flag, yes: flag, now: flag, scripts: flag, delete: flag, no: flag, default: flag, port: text, listen: text, data: text, name: text, to: text, endpoint: text, region: text, every: text, days: text, help: { ...flag, short: "h" }, version: { ...flag, short: "v" } } });
} catch (e) { stop(`${e.message}\n\n${HELP}`); }
const { values, positionals } = args;
if (values.help) { console.log(HELP); process.exit(0); }
if (values.version) { console.log(JSON.parse(readFileSync(join(here, "package.json"), "utf8")).version); process.exit(0); }
if (values.port && !/^\d{1,5}$/.test(values.port)) stop("--port: give a number, such as 4400");
for (const [option, variable] of [["port", "CELL_PORT"], ["listen", "CELL_LISTEN"], ["name", "CELL_NAME"]]) if (values[option]) process.env[variable] = values[option];
if (values.data) process.env.CELL_DATA = resolve(values.data);

if (values.no && positionals[0] !== "allow") stop("--no goes with cell allow <app> <service>.");
if (values.default && positionals[0] !== "set") stop("--default goes with cell set <app> <name>.");

// What's on the internet has commands of its own, and so do accounts and an app's settings. They name an app in Cell's list.
if (["set", "connect", "disconnect", "allow", "share", "unshare", "pass", "end-pass", "tunnel"].includes(positionals[0])) {
  if (positionals.length > 4) stop("That's more than it takes. `cell --help` shows how.");
  if (values.standalone || values.headless) stop(`cell ${positionals[0]} is for the manager's apps.`);
  const { bin, env } = programs("nothing"), { status, error } = spawnSync(join(bin, "cell-core"), [...positionals, ...(values.no ? ["--no"] : []), ...(values.default ? ["--default"] : [])], { stdio: "inherit", env: { ...process.env, ...env } });
  if (error) stop(error.message, 1);
  process.exit(status ?? 1);
}

// A folder with one of these names still opens as ./start
const command = ["start", "status", "stop", "restart", "install", "update", "get", "secret", "backup", "copies", "restore", "data"].includes(positionals[0]) ? positionals.shift() : null;
const [least, most, wrong] = { status: [0, 0, "cell status takes no app."], stop: [0, 0, "cell stop takes no app."], restart: [1, 1, "Name the app, for example: cell restart notes"], install: [1, 1, "Give the address of a Git repository, for example: cell install https://github.com/someone/app"], get: [1, 1, "Name the app or its folder, for example: cell get notes"], secret: [1, 2, "Name the app, or the app and the secret: cell secret notes API_KEY. The value isn't part of the command, where the shell would keep it: Cell asks for it."], copies: [1, 1, "Name the app, for example: cell copies notes"], restore: [2, 2, "Name the app and the backup. `cell copies <app>` lists them."], data: [1, 2, "Name the app, for example: cell data notes"] }[command] ?? [0, 1, "Name one app at a time."];
if (positionals.length < least || positionals.length > most) stop(wrong);
const about = ["to", "endpoint", "region", "every", "days"].filter((o) => values[o] !== undefined), git = ["install", "update"].includes(command);
if (about.length && command !== "backup") stop(`--${about[0]} goes with cell backup.`);
if (values.yes && !git && !["get", "start", "data"].includes(command) && !(values.headless && positionals.length)) stop("--yes is for cell install, update, get, start and data, and for an app with --headless.");
if (values.now && !["stop", "restart", "update", "restore"].includes(command)) stop("--now is for cell stop, restart, update and restore.");
if (values.scripts && command !== "get") stop("--scripts is for cell get.");
if (values.delete && (!["secret", "data"].includes(command) || positionals.length !== 2)) stop("--delete is for one secret, or what one class stored: cell secret <app> <name> --delete");
if (command === "data" && positionals.length === 2 && !values.delete) stop("With a class, this only deletes what it stored: cell data <app> <class> --delete");
if (command && (values.standalone || values.headless)) stop(`cell ${command} is for the manager's apps. An app that runs by itself ends with its own window or command.`);
if (values.standalone && !positionals.length) stop("Name the app to run, for example: cell examples/notes --standalone");

// These name an app in Cell's list, by its id or its name, or an address.
const named = git || ["get", "restart", "secret", "backup", "copies", "restore", "data"].includes(command);
const app = [...(values.now ? ["--now"] : []), ...(named ? [...positionals, ...about.flatMap((o) => [`--${o}`, values[o]]), ...(values.delete ? ["--delete"] : [])] : positionals.map(appFolder)), ...(values.yes ? ["--yes"] : []), ...(values.scripts ? ["--scripts"] : [])];
const screen = process.platform === "darwin" || !!(process.env.DISPLAY || process.env.WAYLAND_DISPLAY);
const headless = values.headless || !screen;
const [program, ...first] = command ? ["cell-core", command] : !headless ? [values.standalone ? "shell" : "Cell"] : ["cell-core", values.standalone ? "run" : "open"];
const { bin, env } = programs(program !== "cell-core" ? "all" : command && command !== "start" ? "nothing" : "core");
const child = spawn(join(bin, program), [...first, ...app], { stdio: "inherit", env: { ...process.env, ...env } });
let ended = null;
child.on("error", (e) => stop(e.message, 1));
child.on("exit", (code) => {
  // The window is another program than what runs the apps, and ending this command ends both. Whoever pressed Ctrl-C can
  // wait for an app that's in the middle of something. The system can't.
  if (ended && program === "Cell") spawnSync(join(bin, "cell-core"), ["stop", ...(ended === "SIGINT" ? [] : ["--now"])], { stdio: ["ignore", "ignore", "inherit"], env: { ...process.env, ...env } });
  process.exit(code ?? 1);
});
// Ending this command ends the program too, which then stops all that it started.
for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) process.on(signal, () => { ended ??= signal; child.kill(signal); });

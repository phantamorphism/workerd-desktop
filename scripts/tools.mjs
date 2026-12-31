// What package.mjs and cloudflare.mjs share.
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { join, resolve } from "node:path";

export const triple = execFileSync("rustc", ["--print", "host-tuple"]).toString().trim();

export function run(cmd, args, opts) {
  const { status } = spawnSync(cmd, args, { stdio: "inherit", ...opts });
  if (status) process.exit(status);
}

export function appFolder(command) {
  const dir = process.argv[2];
  if (dir && existsSync(join(dir, "app.json"))) return resolve(dir);
  console.error(dir ? `${dir} has no app.json` : `Name an app's folder, for example: npm run ${command} examples/chat`);
  process.exit(2);
}

/** Runs the library's own tool, and gives back what it made. */
export function appTool(command, dir, out) {
  run("node", ["scripts/prepare.mjs"]);
  run("cargo", ["build", "--quiet", "-p", "workerd-host", "--bin", "app-tool"]);
  const { status, stdout } = spawnSync("target/debug/app-tool", [command, dir, resolve(out), resolve(`binaries/esbuild-${triple}`)], { stdio: ["ignore", "pipe", "inherit"] });
  if (status) process.exit(status);
  return JSON.parse(stdout);
}

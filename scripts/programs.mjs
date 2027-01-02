// Builds Cell's programs and puts them in one folder: node scripts/programs.mjs <folder> [--no-window]
// An update runs this in the new version. The version that runs it is an older one, so neither this file's name
// nor what it's given can change.
import { chmodSync, constants, copyFileSync, mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { run } from "./tools.mjs";

const [to, ...flags] = process.argv.slice(2), window = !flags.includes("--no-window");
if (!to) throw new Error("name the folder for the programs");
run("npm", ["ci", "--omit=dev", "--no-audit", "--no-fund"]);
run("node", ["scripts/prepare.mjs"]);
run("cargo", ["build", ...(window ? ["--workspace"] : ["-p", "cell-core"]), "--bins"]);

const built = join(resolve(process.env.CARGO_TARGET_DIR ?? "target"), "debug");
const { tools } = await import("./prepare.mjs");
mkdirSync(to, { recursive: true });
for (const [name, from] of Object.entries({ ...tools, "cell-core": join(built, "cell-core"), ...(window && { Cell: join(built, "Cell"), shell: join(built, "shell") }) })) {
  // On a Mac's disk, a clone: it takes no room, and the signature stays as it is.
  copyFileSync(from, join(to, name), constants.COPYFILE_FICLONE);
  chmodSync(join(to, name), 0o755);
}

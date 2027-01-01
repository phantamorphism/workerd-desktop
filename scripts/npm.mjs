// Makes the npm packages in dist/npm: the command, and the programs built for this system. It
// publishes nothing.
import { chmodSync, copyFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { run } from "./tools.mjs";

// Each system's programs are a package of their own, and npm installs only the one that fits.
const SYSTEMS = ["darwin-arm64", "darwin-x64", "linux-arm64", "linux-x64"];
const system = `${process.platform}-${process.arch}`;
if (!SYSTEMS.includes(system)) throw new Error(`no package is made for ${system}`);

const { private: _, ...sdk } = JSON.parse(readFileSync("packages/sdk/package.json", "utf8"));
const out = "dist/npm";
rmSync(out, { recursive: true, force: true });

function pack(name, json, files) {
  const dir = join(out, name);
  for (const [to, from] of Object.entries(files)) {
    mkdirSync(join(dir, to, ".."), { recursive: true });
    copyFileSync(from, join(dir, to));
    if (to.startsWith("bin/")) chmodSync(join(dir, to), 0o755);
  }
  writeFileSync(join(dir, "package.json"), JSON.stringify({ name, version: sdk.version, ...json }, null, 2) + "\n");
  run("npm", ["pack", `./${dir}`, "--pack-destination", out, "--loglevel", "error"]);
}

run("node", ["scripts/prepare.mjs"]);
// The feature is what `tauri build` turns on: the pages come out of the program itself.
run("cargo", ["build", "--release", "-p", "manager", "-p", "shell", "-p", "cell-core", "--features", "tauri/custom-protocol"]);
const [os, cpu] = system.split("-");
pack(`${sdk.name}-${system}`, {
  description: `The desktop programs of ${sdk.name} for ${system}`,
  repository: sdk.repository, os: [os], cpu: [cpu], ...(os === "linux" && { libc: ["glibc"] }), preferUnplugged: true,
}, { "bin/Cell": "target/release/Cell", "bin/cell-core": "target/release/cell-core", "bin/shell": "target/release/shell" });
pack(sdk.name, { ...sdk, optionalDependencies: Object.fromEntries(SYSTEMS.map((s) => [`${sdk.name}-${s}`, sdk.version])) },
  { "cli.mjs": "packages/sdk/cli.mjs", "index.d.ts": "packages/sdk/index.d.ts", "README.md": "packages/sdk/README.md" });

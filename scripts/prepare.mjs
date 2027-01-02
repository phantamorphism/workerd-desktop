// Puts the programs that every app ships with in binaries/, under the names that Tauri expects.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, statSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";

const require = createRequire(import.meta.url);
const triple = execFileSync("rustc", ["--print", "host-tuple"]).toString().trim();
export const tools = {
  workerd: require("workerd").default,
  esbuild: join(dirname(require.resolve(`@esbuild/${process.platform}-${process.arch}/package.json`)), "bin/esbuild"),
};
mkdirSync("binaries", { recursive: true });
for (const [name, from] of Object.entries(tools)) {
  const to = `binaries/${name}-${triple}`;
  // Copying only what changed spares Tauri a rebuild.
  const old = statSync(to, { throwIfNoEntry: false }), now = statSync(from);
  if (old?.size !== now.size || old.mtimeMs < now.mtimeMs) copyFileSync(from, to);
}

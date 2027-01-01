// Writes Cell's version wherever it is said: VERSION=0.2.0 node scripts/version.mjs. package.json has the one that counts.
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";

const version = process.env.VERSION ?? "";
if (!/^\d+\.\d+\.\d+$/.test(version)) throw new Error("VERSION has to be like 0.2.0.");
const change = (file, line) => {
  const text = readFileSync(file, "utf8"), to = text.replace(line, `$1${version}$2`);
  if (!line.test(text)) throw new Error(`${file} doesn't say a version where it did.`);
  writeFileSync(file, to);
};
for (const file of ["package.json", "packages/sdk/package.json", "crates/manager/tauri.conf.json"]) change(file, /^( {2}"version": ")[^"]*(")/m);
change("Cargo.toml", /^(version = ")[^"]*(")$/m);
execFileSync("npm", ["install", "--package-lock-only", "--ignore-scripts", "--no-audit", "--no-fund"], { stdio: "inherit" });
execFileSync("cargo", ["update", "--workspace", "--quiet"], { stdio: "inherit" }); // only these crates, in Cargo.lock

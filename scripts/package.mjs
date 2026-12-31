// Publishes one app as a desktop app of its own: npm run package <app folder>
import { copyFileSync, mkdirSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { appFolder, appTool, run, triple } from "./tools.mjs";

const dir = appFolder("package");
const stage = resolve("target/package", basename(dir));
rmSync(stage, { recursive: true, force: true });
mkdirSync(join(stage, "bin"), { recursive: true });
const app = appTool("package", dir, join(stage, "app"));

const mac = process.platform === "darwin";
const programs = { workerd: `binaries/workerd-${triple}`, ...app.programs };
const slug = app.name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "app";
const config = {
  productName: app.name,
  mainBinaryName: slug,
  version: app.version,
  identifier: app.id,
  bundle: { externalBin: [], resources: { [`${stage}/app/`]: "app/" }, macOS: {} },
};
for (const [name, from] of Object.entries(programs)) {
  // On a Mac each program is signed, so it goes where Tauri signs. On Linux it's a resource, which
  // keeps two published apps from installing the same /usr/bin/workerd.
  const to = join(stage, "bin", mac ? `${name}-${triple}` : name);
  copyFileSync(from, to);
  if (mac) config.bundle.externalBin.push(join(stage, "bin", name));
  else config.bundle.resources[to] = `bin/${name}`;
}
// Apple silicon runs nothing unsigned. Without your certificate, this signs it for this Mac only.
if (mac && !process.env.APPLE_SIGNING_IDENTITY) config.bundle.macOS.signingIdentity = "-";
if (app.icon) {
  run("npx", ["tauri", "icon", app.icon, "-o", join(stage, "icons")], { stdio: ["ignore", "ignore", "inherit"] });
  config.bundle.icon = ["32x32.png", "128x128.png", "icon.icns"].map((f) => join(stage, "icons", f));
}
writeFileSync(join(stage, "tauri.json"), JSON.stringify(config, null, 2));
run(resolve("node_modules/.bin/tauri"), ["build", "--config", join(stage, "tauri.json"), "--bundles", mac ? "app" : "deb"], { cwd: "crates/shell" });

const made = join("target/release/bundle", mac ? "macos" : "deb");
const newest = readdirSync(made).filter((f) => f.endsWith(mac ? ".app" : ".deb")).map((f) => join(made, f)).sort((a, b) => statSync(b).mtimeMs - statSync(a).mtimeMs)[0];
console.log(`\nMade ${newest}`);
if (config.bundle.macOS.signingIdentity) console.log("It runs on this Mac. To give it to others, sign it: set APPLE_SIGNING_IDENTITY and run this again.");

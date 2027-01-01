// Makes the Wrangler projects of an app: npm run cloudflare <app folder>. It deploys nothing.
import { existsSync, readdirSync, rmSync } from "node:fs";
import { basename, join } from "node:path";
import { appFolder, appTool } from "./tools.mjs";

const dir = appFolder("cloudflare");
const out = join("dist/cloudflare", basename(dir));
// Only what this made before. A .dev.vars there is yours.
if (existsSync(out)) for (const f of readdirSync(out)) if (/\.(js|jsonc)$/.test(f)) rmSync(join(out, f));
const { configs, entry, secrets, buckets, queues, notes } = appTool("cloudflare", dir, out);

console.log(`Made ${configs.length === 1 ? "a Worker" : `${configs.length} Workers`} in ${out}. Nothing is deployed yet.\n`);
for (const note of notes) console.log(`- ${note}`);
const first = [`${entry}.jsonc`, ...configs.filter((c) => c !== `${entry}.jsonc`)];
console.log(`\nTo try it on this computer${Object.keys(secrets).length ? ", with the secrets in a .dev.vars file there" : ""}:\n`);
console.log(`  cd ${out}\n  npx wrangler dev ${first.map((c) => `-c ${c}`).join(" ")}`);
console.log("\nTo deploy it, in this order:\n");
for (const b of buckets) console.log(`  npx wrangler r2 bucket create ${b}   # the first time`);
for (const q of queues) console.log(`  npx wrangler queues create ${q}   # the first time`);
for (const c of configs) {
  console.log(`  npx wrangler deploy -c ${c}${secrets[c] ? " --secrets-file <file>" : ""}`);
}
if (Object.keys(secrets).length) console.log("\nA secrets file has NAME=value lines. Each Worker needs its own:\n");
for (const [c, names] of Object.entries(secrets)) console.log(`  ${c}: ${names.join(", ")}`);

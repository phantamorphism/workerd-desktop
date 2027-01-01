// Can one version of workerd use what another one stored, and can the first still use it after that?
//   node trials/update/storage.mjs [version of workerd]...
import { spawn, spawnSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const versions = process.argv.length > 2 ? process.argv.slice(2) : ["1.20251225.0", "1.20260425.1", "1.20260906.1", "1.20261202.1", "1.20261229.1"];
const temp = mkdtempSync(join(tmpdir(), "cell-storage-")), cpu = process.arch === "x64" ? "64" : "arm64", short = (v) => v.split(".")[1];
const got = spawnSync("npm", ["i", "--prefix", temp, "--silent", "--no-audit", "--no-fund", ...versions.map((v) => `w${short(v)}@npm:@cloudflare/workerd-${process.platform}-${cpu}@${v}`)], { stdio: "inherit" });
if (got.status !== 0) process.exit(1);

let port = 18700;
async function ask(version, data, path) {
  const at = `127.0.0.1:${++port}`;
  const p = spawn(join(temp, `node_modules/w${short(version)}/bin/workerd`), ["serve", "trials/update/storage.capnp", "--socket-addr", `main=${at}`, "--directory-path", `objects=${data}`], { stdio: ["ignore", "ignore", "pipe"] });
  let said = "", ended = false;
  p.stderr.on("data", (d) => (said += d));
  const end = new Promise((r) => p.on("exit", () => r((ended = true))));
  let answer;
  for (let i = 0; i < 200 && !ended && !answer; i++) answer = await fetch(`http://${at}${path}`).then(async (r) => (r.ok ? r.json() : { failed: r.status }), () => sleep(50));
  p.kill();
  await end;
  return answer && !answer.failed ? answer : { failed: /dbErrorMessage\([^)]*\) = ([^:]*)/.exec(said)?.[1] ?? said.slice(0, 200) };
}
const whole = (x, ...of) => x.t?.join() === of.join() && x.f === of.length && x.k.length === new Set(of).size && x.alarm;

await Promise.all(versions.map(async (a) => {
  const base = join(temp, "data", short(a));
  mkdirSync(base, { recursive: true });
  await ask(a, base, `/put?v=${a}`);
  for (const b of versions) {
    const data = `${base}-${short(b)}`;
    cpSync(base, data, { recursive: true });
    const there = await ask(b, data, `/put?v=${b}`), back = await ask(a, data, "/get");
    const how = (x) => (whole(x, a, b) ? "works" : x.failed ?? "differs");
    console.log(`stored by ${a}, used by ${b}: ${how(there)}${whole(there, a, b) ? `; then by ${a} again: ${how(back)}` : ""}`);
  }
}));
rmSync(temp, { recursive: true, force: true });

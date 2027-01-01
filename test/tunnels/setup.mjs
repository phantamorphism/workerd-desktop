// For the tests: a folder for the stand-ins, and what they have open.
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { alive, temp } from "../lib.mjs";

export const HOST = "mac.tail1234.ts.net", fake = join(temp, "fake");
mkdirSync(fake);
execFileSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", join(fake, "key.pem"), "-out", join(fake, "cert.pem"), "-days", "2", "-subj", `/CN=${HOST}`, "-addext", `subjectAltName=DNS:${HOST}`], { stdio: "ignore" });
/** The only certificate that a call from the internet trusts here. */
export const ca = readFileSync(join(fake, "cert.pem"));
export const programs = { FAKE: fake, CELL_TAILSCALE: resolve("test/tunnels/tailscale.mjs"), CELL_CLOUDFLARED: resolve("test/tunnels/cloudflared.mjs") };
/** How they behave from now on. */
export const set = (mode) => writeFileSync(join(fake, "mode"), mode);
/** A tunnel that's up, such as tailscale-443: the port it takes calls on, and the door it leads to. */
export const way = (name) => { try { const it = JSON.parse(readFileSync(join(fake, name))); return alive(it.pid) ? it : null; } catch { return null; } };

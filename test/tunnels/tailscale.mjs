#!/usr/bin/env node
// A stand-in for the `tailscale` command, with what it says and does as in Tailscale 1.106. No account, no network.
import { spawn } from "node:child_process";
import { parseArgs } from "node:util";
import { listen, mode } from "./lib.mjs";

const { values, positionals } = parseArgs({ allowPositionals: true, options: { json: { type: "boolean" }, peers: { type: "string" }, https: { type: "string" } } });
const now = mode();
if (now === "hangs") {
  // With a program of its own that keeps what it prints to open.
  spawn("sleep", ["300"], { stdio: "inherit" });
  setInterval(() => {}, 1000);
} else if (positionals[0] === "status") {
  console.log(JSON.stringify({ BackendState: now === "off" ? "Stopped" : now === "out" ? "NeedsLogin" : "Running", Self: { DNSName: "Mac.tail1234.ts.net." } }));
} else if (positionals[0] === "funnel") {
  const port = +values.https, door = +new URL(positionals[1]).port;
  if (now === "busy") { console.error(`error: listener already exists for port ${port}`); process.exit(1); }
  if (now === "asks") { console.log("\nFunnel is not enabled on your tailnet.\nTo enable, visit:\n\n         https://login.tailscale.com/f/funnel?node=abc\n"); process.exit(0); }
  // It finds the door by the name in TLS, and passes on the one that the caller says as it is.
  listen(`tailscale-${port}`, (req) => ({ port: door, headers: { host: req.headers.host, "x-forwarded-host": req.headers.host, "x-forwarded-proto": "https", "x-forwarded-for": "203.0.113.7", "tailscale-funnel-request": "?1" } }), { door },
    `Available on the internet:\n\nhttps://mac.tail1234.ts.net${port === 443 ? "" : `:${port}`}/\n|-- proxy http://127.0.0.1:${door}\n\nPress Ctrl+C to exit.`);
} else {
  process.exit(2);
}

// A server that knows nothing of Cell: it takes an address and a folder, says nothing, and hears nothing.
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { readdirSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";

const [at, folder] = process.argv.slice(2), { SERVER_KEY, SERVER_MODE: mode } = process.env;
if (mode === "broken") { console.error("no good"); process.exit(3); }
if (mode === "stubborn") process.on("SIGTERM", () => console.log("no"));
const child = mode === "stubborn" ? spawn("sleep", ["1000"]).pid : null;
if (mode !== "silent") createServer((req, res) => {
  if (req.url === "/write") writeFileSync(`${folder}/written`, "x");
  res.writeHead(req.headers.key === SERVER_KEY ? 200 : 403).end(JSON.stringify({ pid: process.pid, child, at, key: SERVER_KEY?.length > 20 && createHash("sha256").update(SERVER_KEY).digest("hex"), folder, files: readdirSync(folder), env: Object.keys(process.env).sort(), cwd: process.cwd() }));
}).listen(...(/^\d+$/.test(at) ? [+at, "127.0.0.1"] : [at]));
else setInterval(() => {}, 1000);

// What runs in the containers of test/containers.mjs: it does what it's asked, and says how that went.
const { createHash } = require("node:crypto");
const { spawnSync, execFileSync } = require("node:child_process");
const { openSync, readSync, writeFileSync, readFileSync } = require("node:fs");
const { createServer } = require("node:http");
const dgram = require("node:dgram"), net = require("node:net"), os = require("node:os");

const why = (e) => e.cause?.code ?? e.cause?.message ?? e.code ?? e.message;
const body = async (q) => { let s = ""; for await (const d of q) s += d; return s; };
const can = {
  who: () => ({ id: os.hostname(), pid: process.pid, memory: os.totalmem(), note: (() => { try { return readFileSync("/note", "utf8"); } catch { return null; } })() }),
  note: (text) => writeFileSync("/note", text),
  get: async ({ url, headers }) => { const r = await fetch(url, { headers, signal: AbortSignal.timeout(4000) }); return { status: r.status, text: (await r.text()).slice(0, 200) }; },
  /** Whether a TCP connection opens, and what comes back. */
  tcp: ({ host, port, say = "" }) => new Promise((done, no) => {
    let got = "";
    const s = net.connect({ host, port, timeout: 2500 }, () => s.write(say));
    s.on("data", (d) => { got += d; }).on("error", no).on("timeout", () => s.destroy(new Error("timeout"))).on("close", () => done({ got: got.slice(0, 200) }));
  }),
  /** Whether an answer comes to a UDP packet. */
  udp: ({ host, port }) => new Promise((done, no) => {
    const s = dgram.createSocket("udp4");
    s.on("message", (m) => { s.close(); done({ got: String(m) }); }).on("error", no);
    s.send("hello", port, host, (e) => e && no(e));
    setTimeout(() => no(new Error("timeout")), 2000);
  }),
  sh: (command) => { const r = spawnSync("sh", ["-c", command], { encoding: "utf8" }); return { code: r.status, text: (r.stdout + r.stderr).trim().slice(0, 2000) }; },
  /** Mounts a folder with FUSE, and hears the kernel's first word about it. */
  fuse: () => {
    const fd = openSync("/dev/fuse", "r+");
    execFileSync("mount", ["-t", "fuse", "-o", "fd=3,rootmode=40000,user_id=0,group_id=0", "test", "/mnt"], { stdio: ["ignore", "pipe", "pipe", fd] });
    const first = Buffer.alloc(8192), n = readSync(fd, first);
    execFileSync("umount", ["-l", "/mnt"]);
    return { opcode: first.readUInt32LE(4), n };
  },
  wait: (ms) => new Promise((done) => setTimeout(() => done({ waited: ms }), ms)),
};
const answer = (port) => async (q, r) => {
  const { pathname } = new URL(q.url, "http://x"), what = pathname.slice(1) || "who";
  let said;
  try { const given = await body(q); said = await can[what](given ? JSON.parse(given) : undefined) ?? {}; } catch (e) { said = { error: String(why(e)) }; }
  r.setHeader("content-type", "application/json");
  r.end(JSON.stringify({ ...said, port }));
};
const server = createServer(answer(8080)).listen(8080);
createServer(answer(8081)).listen(8081);

// A WebSocket that says everything back, in capitals. Short messages only.
server.on("upgrade", (q, s) => {
  const key = createHash("sha1").update(`${q.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
  s.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${key}\r\n\r\n`);
  s.on("error", () => {}).on("data", (d) => {
    if ((d[0] & 15) !== 1) return s.end();
    const mask = d.subarray(2, 6), text = Buffer.from(d.subarray(6, 6 + (d[1] & 127)).map((b, i) => b ^ mask[i % 4])).toString().toUpperCase();
    s.write(Buffer.concat([Buffer.from([0x81, text.length]), Buffer.from(text)]));
  });
});

// Told to stop, it takes a moment to finish and says so.
let busy = 0;
can.busy = (ms) => { busy = ms; };
process.on("SIGTERM", async () => {
  if (busy) { await can.wait(busy); await fetch("http://notes.internal/finished", { method: "POST" }).catch(() => {}); }
  process.exit(0);
});

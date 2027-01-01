// What the containers of test/standing.mjs run. It keeps a count in a folder of its own, and says what it can reach.
const { appendFileSync, existsSync, readFileSync, writeFileSync } = require("node:fs");
const { createServer } = require("node:http");
const dgram = require("node:dgram"), net = require("node:net"), os = require("node:os");

const FILE = "/data/lines.txt", born = Date.now();
const can = {
  who: () => ({ born, host: os.hostname(), greeting: process.env.GREETING, key: process.env.KEY }),
  add: () => { appendFileSync(FILE, "x\n"); return can.count(); },
  count: () => ({ count: existsSync(FILE) ? readFileSync(FILE, "utf8").split("\n").length - 1 : 0, ended: existsSync("/data/ended") }),
  tcp: ({ host, port, say = "" }) => new Promise((done, no) => {
    let got = "";
    const s = net.connect({ host, port, timeout: 2500 }, () => s.write(say));
    s.on("data", (d) => { got += d; }).on("error", no).on("timeout", () => s.destroy(new Error("timeout"))).on("close", () => done({ got: got.slice(0, 200) }));
  }),
  udp: ({ host, port }) => new Promise((done, no) => {
    const s = dgram.createSocket("udp4");
    s.on("message", (m) => { s.close(); done({ got: String(m) }); }).on("error", no);
    s.send("hello", port, host, (e) => e && no(e));
    setTimeout(() => no(new Error("timeout")), 2000);
  }),
  sh: (command) => { const r = require("node:child_process").spawnSync("sh", ["-c", command], { encoding: "utf8" }); return { code: r.status, text: (r.stdout + r.stderr).trim() }; },
  end: () => { setTimeout(() => process.exit(3), 50); console.log("told to end"); return {}; },
};
process.on("SIGTERM", () => setTimeout(() => { if (existsSync("/data")) writeFileSync("/data/ended", "well"); process.exit(0); }, 500));

// It takes a moment to start, as a database does.
setTimeout(() => {
  if (process.argv[2] === "lines") return net.createServer((s) => s.on("data", (d) => s.write(String(d).toUpperCase())).on("error", () => {})).listen(7000);
  const answer = async (q, r) => {
    let body = "", said;
    for await (const d of q) body += d;
    try { said = await can[new URL(q.url, "http://x").pathname.slice(1)](body ? JSON.parse(body) : undefined); } catch (e) { said = { error: e.code ?? e.message }; }
    r.setHeader("content-type", "application/json");
    r.end(JSON.stringify(said));
  };
  createServer(answer).listen(8080);
  createServer(answer).listen(8081);
}, 700);

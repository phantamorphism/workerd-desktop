// What both stand-ins for a tunnel's program have in common: they take https calls on a free port, and pass them on
// as the real one does. FAKE is a folder where they say what they do and read how to behave.
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { createServer } from "node:https";
import { join } from "node:path";

const folder = process.env.FAKE;
export const mode = () => { try { return readFileSync(join(folder, "mode"), "utf8"); } catch { return ""; } };

/** `to` says which door a call goes to, and with which headers. `says` is what the program prints once it's up. */
export function listen(name, to, about, says) {
  const pass = (req) => {
    const go = to(req);
    return go && request({ host: "127.0.0.1", port: go.port, method: req.method, path: req.url, headers: { ...req.headers, ...go.headers } });
  };
  const server = createServer({ key: readFileSync(join(folder, "key.pem")), cert: readFileSync(join(folder, "cert.pem")) }, (req, res) => {
    const on = pass(req);
    if (!on) return res.writeHead(404).end();
    on.on("response", (r) => { res.writeHead(r.statusCode, r.headers); res.flushHeaders(); r.pipe(res); r.on("error", () => res.destroy()); });
    on.on("error", () => (res.headersSent ? res.destroy() : res.writeHead(502).end()));
    res.on("close", () => on.destroy());
    req.pipe(on);
  });
  server.on("upgrade", (req, socket, head) => {
    const on = pass(req);
    if (!on) return socket.destroy();
    const lines = (r) => `HTTP/1.1 ${r.statusCode} ${r.statusMessage}\r\n${Object.entries(r.headers).map(([k, v]) => `${k}: ${v}\r\n`).join("")}\r\n`;
    on.on("upgrade", (r, s, first) => { socket.write(lines(r)); socket.write(first); s.write(head); s.pipe(socket).pipe(s); s.on("error", () => socket.destroy()); socket.on("error", () => s.destroy()); });
    on.on("response", (r) => { socket.write(lines(r)); r.pipe(socket); });
    on.on("error", () => socket.destroy());
    on.end();
  });
  server.listen(0, "127.0.0.1", () => {
    writeFileSync(join(folder, name), JSON.stringify({ at: server.address().port, pid: process.pid, ...about }));
    console.log(says);
  });
  process.on("SIGTERM", () => { rmSync(join(folder, name), { force: true }); process.exit(0); });
}

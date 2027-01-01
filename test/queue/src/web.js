// Sends what the test asks for, and gives back what the consumer wrote down.
import { DurableObject } from "cloudflare:workers";

export class Log extends DurableObject {
  add(entry) { this.ctx.storage.kv.put("log", [...this.all(), entry]); }
  all() { return this.ctx.storage.kv.get("log") ?? []; }
  clear() { this.ctx.storage.kv.delete("log"); }
}

const odd = () => ({ when: new Date(5), map: new Map([["a", 1n]]) });
export default {
  async fetch(req, env) {
    const log = env.LOG.getByName("log"), { pathname } = new URL(req.url);
    if (req.method === "GET") return Response.json(await log.all());
    if (pathname === "/clear") { await log.clear(); return Response.json(null); }
    const { to, body, all, options } = await req.json(), queue = env[to];
    try {
      const made = (m) => (m.body === "odd" ? { ...m, body: odd() } : m.contentType === "bytes" ? { ...m, body: new TextEncoder().encode(m.body) } : m);
      const said = all ? await queue.sendBatch(all.map(made), options) : await queue.send(made({ body, ...options }).body, options);
      return Response.json({ sent: true, count: said?.metadata?.metrics?.backlogCount, metrics: Object.keys(await queue.metrics()).sort() });
    } catch (e) { return Response.json({ error: String(e) }); }
  },
};

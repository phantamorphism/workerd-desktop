// Writes whose halves have to stay together, so that a copy caught between them shows.
import { DurableObject } from "cloudflare:workers";

export class Ledger extends DurableObject {
  #sql = this.ctx.storage.sql;
  constructor(ctx, env) {
    super(ctx, env);
    this.#sql.exec(`CREATE TABLE IF NOT EXISTS entries (n INTEGER PRIMARY KEY, amount INTEGER NOT NULL, pad BLOB);
      CREATE TABLE IF NOT EXISTS totals (name TEXT PRIMARY KEY, count INTEGER NOT NULL, sum INTEGER NOT NULL);
      INSERT OR IGNORE INTO totals VALUES ('all', 0, 0);`);
  }
  add(amount, pad = 0) {
    return this.ctx.storage.transactionSync(() => {
      const { n } = this.#sql.exec("SELECT coalesce(max(n), 0) + 1 AS n FROM entries").one();
      this.#sql.exec("INSERT INTO entries VALUES (?, ?, zeroblob(?))", n, amount, pad);
      this.#sql.exec("UPDATE totals SET count = count + 1, sum = sum + ?", amount);
      return n;
    });
  }
  state() {
    const a = this.#sql.exec("SELECT count(*) AS count, coalesce(sum(amount), 0) AS sum, coalesce(max(n), 0) AS last FROM entries").one();
    const b = this.#sql.exec("SELECT count, sum FROM totals").one();
    return { ...a, fits: a.count === b.count && a.sum === b.sum && a.last === a.count };
  }
}

const hex = async (bytes) => [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))].map((b) => b.toString(16).padStart(2, "0")).join("");

export default {
  async fetch(req, env) {
    const { pathname, searchParams: q } = new URL(req.url), ledger = env.LEDGER.getByName(q.get("of") ?? "main");
    switch (pathname) {
      case "/add": return Response.json(await ledger.add(Number(q.get("amount") ?? 1), Number(q.get("pad") ?? 0)));
      case "/state": return Response.json(await ledger.state());
      // Named by what's in it, and noted in the ledger of files once it's there.
      case "/put": {
        const body = new Uint8Array(Number(q.get("size") ?? 1000));
        for (let at = 0; at < body.length; at += 65536) crypto.getRandomValues(body.subarray(at, at + 65536));
        const name = await hex(body);
        await env.FILES.put(name, body);
        await env.LEDGER.getByName("files").add(1);
        return Response.json(name);
      }
      case "/files": {
        const all = [];
        for (let cursor; ;) { const r = await env.FILES.list({ cursor }); all.push(...r.objects.map((o) => o.key)); if (!r.truncated) break; cursor = r.cursor; }
        const broken = [];
        for (const name of all) { const o = await env.FILES.get(name); if (!o || (await hex(await o.arrayBuffer())) !== name) broken.push(name); }
        return Response.json({ count: all.length, noted: (await env.LEDGER.getByName("files").state()).count, broken });
      }
      case "/drop": await env.FILES.delete(q.get("name")); return Response.json(null);
      case "/send": await env.LATER.send(q.get("n")); await env.NEWS.send(q.get("n")); return Response.json(null);
    }
    return new Response(null, { status: 404 });
  },
  async queue(batch, env) { for (const m of batch.messages) await env.LEDGER.getByName("heard").add(Number(m.body)); },
};

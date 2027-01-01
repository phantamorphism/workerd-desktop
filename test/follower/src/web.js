// Follows a topic of another app.
import { DurableObject } from "cloudflare:workers";

export class Log extends DurableObject {
  add(all) { this.ctx.storage.kv.put("log", [...this.all(), ...all]); }
  all() { return this.ctx.storage.kv.get("log") ?? []; }
}

export default {
  fetch: async (_, env) => Response.json(await env.LOG.getByName("log").all()),
  queue: (batch, env) => env.LOG.getByName("log").add(batch.messages.map((m) => ({ queue: batch.queue, id: m.id, body: m.body }))),
};

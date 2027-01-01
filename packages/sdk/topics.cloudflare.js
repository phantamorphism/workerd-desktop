// What a topic is on Cloudflare: each event goes to every queue that follows it. A worker calls this like a queue.
import { WorkerEntrypoint } from "cloudflare:workers";

class Topic extends WorkerEntrypoint {
  to = [];
  async #all(send) {
    await Promise.all(this.to.map((name) => send(this.env[name])));
    return { metadata: { metrics: this.metrics() } };
  }
  send(body, options) { return this.#all((queue) => queue.send(body, options)); }
  sendBatch(messages, options) {
    const all = [...messages];
    return this.#all((queue) => queue.sendBatch(all, options));
  }
  metrics() { return { backlogCount: 0, backlogBytes: 0 }; }
}

export default { fetch: () => new Response(null, { status: 404 }) };

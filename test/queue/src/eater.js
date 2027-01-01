// Writes down each batch, and does with each message what that says.
const plain = (b) => (b instanceof ArrayBuffer || ArrayBuffer.isView(b) ? { bytes: new TextDecoder().decode(b) } : b?.map instanceof Map ? { date: b.when.getTime(), a: String(b.map.get("a")) } : b);

export default {
  fetch: () => new Response("nothing here"),
  async queue(batch, env) {
    const log = env.LOG.getByName("log"), at = Date.now();
    await log.add({ queue: batch.queue.replace("dev-example-queue-", ""), at, messages: batch.messages.map((m) => ({ id: m.id, body: plain(m.body), attempts: m.attempts, old: at - m.timestamp })) });
    if (batch.queue.endsWith("lost")) return;
    for (const m of batch.messages) {
      if (m.body?.wait) await scheduler.wait(m.body.wait);
      if (m.body?.wait) await log.add({ done: m.body.n, at: Date.now() });
      if (m.body?.do === "ack") m.ack();
      if (m.body?.do === "retry" && m.attempts === 1) m.retry({ delaySeconds: m.body.delay });
      if (m.body?.do === "never") m.retry();
    }
    if (batch.messages.some((m) => m.body?.do === "throw")) throw new Error("as the test asked");
  },
};

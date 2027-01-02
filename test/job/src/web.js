// Passes on what the test asks of a job.
import { DurableObject } from "cloudflare:workers";

export class Heard extends DurableObject {
  add(all) { this.ctx.storage.kv.put("all", [...this.all(), ...all]); }
  all() { return this.ctx.storage.kv.get("all") ?? []; }
}

export default {
  async fetch(req, env) {
    const url = new URL(req.url), [, job, call, id, ...name] = url.pathname.split("/"), file = name.join("/");
    if (job === "") return new Response("ready");
    if (job === "heard") return Response.json(await env.HEARD.getByName("all").all());
    try {
      if (call === "create") {
        const { stream, broken, ...what } = await req.json();
        if (stream) what.files = { [stream.name]: new Blob(Array.from({ length: stream.chunks }, () => new Uint8Array(1024 * 1024))).stream() };
        // A download, say, that stops halfway. After a good one, and of which some came already.
        if (broken) what.files = { "good.txt": "all of it", "half.txt": new ReadableStream({ start: (c) => c.enqueue(new TextEncoder().encode("half")), pull: async (c) => { await scheduler.wait(50); c.error(new Error("the download stopped")); } }) };
        return Response.json((await env[job].create(what)).id);
      }
      const run = await env[job].get(id);
      if (call === "file") {
        const r = await run.file(file);
        return r ? new Response(r.body) : Response.json(null);
      }
      return Response.json((await run[call]()) ?? null);
    } catch (e) { return Response.json({ threw: String(e) }); }
  },
  queue: (batch, env) => env.HEARD.getByName("all").add(batch.messages.map((m) => m.body)),
};

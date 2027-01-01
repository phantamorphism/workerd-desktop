// Says what it's busy with in each way that a worker can.
import { DurableObject } from "cloudflare:workers";

const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const page = `<!doctype html><meta charset="utf-8"><title>Busy</title><body style="font: 15px system-ui; margin: 40px"><h1>Busy</h1><p id="said">Nothing to do</p><script>if (location.search) fetch("/begin").then((r) => r.json()).then((on) => { said.textContent = on ? "Writing the report" : "Not now"; });</script>`;

/** Work that no request waits for. */
export class Desk extends DurableObject {
  async begin(what) {
    this.work = await this.env.BUSY.start(what);
    return this.work !== null;
  }
  say(what) { return this.work.say(what); }
  async end() { await this.work.end(); }
  done() { return this.ctx.storage.get("done"); }
  /** Begins nothing that it can't finish, and leaves the rest for later. */
  async write(ms) {
    using work = await this.env.BUSY.start("Writing the report");
    if (!work) return "later";
    await wait(ms);
    await this.ctx.storage.put("done", Date.now());
    return "written";
  }
  fall() { this.ctx.abort("it fell over"); }
}

export default {
  async fetch(req, env, ctx) {
    const { pathname, searchParams } = new URL(req.url), what = searchParams.get("what") ?? "Writing the report", ms = +searchParams.get("ms");
    const desk = env.DESK.get(env.DESK.idFromName(searchParams.get("desk") ?? "one"));
    switch (pathname) {
      case "/begin": return Response.json(await desk.begin(what));
      case "/say": return Response.json((await desk.say(what)) ?? null);
      case "/end": return Response.json((await desk.end()) ?? null);
      case "/done": return Response.json((await desk.done()) ?? null);
      case "/write": return Response.json(await desk.write(ms));
      case "/fall": return Response.json(await desk.fall().catch((e) => e.message));
      case "/stopping": return Response.json(await env.BUSY.stopping());
      case "/hold": {
        // The work is over with the request, also when whoever asked has gone.
        const work = await env.BUSY.start(what);
        const { readable, writable } = new TransformStream();
        ctx.waitUntil((async () => {
          const to = writable.getWriter();
          try { for (;;) { await to.write(new TextEncoder().encode(".")); await wait(50); } } catch {} finally { await work?.end(); }
        })());
        return new Response(readable);
      }
      // Answers nobody any more, this page's own host included.
      case "/hang": for (;;);
      default: return new Response(page, { headers: { "content-type": "text/html" } });
    }
  },
};

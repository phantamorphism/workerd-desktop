import { DurableObject } from "cloudflare:workers";

export class Heard extends DurableObject {
  add(it) { const all = this.ctx.storage.kv.get("all") ?? []; this.ctx.storage.kv.put("all", [...all, it]); }
  all() { return this.ctx.storage.kv.get("all") ?? []; }
  clear() { this.ctx.storage.kv.delete("all"); }
}
const heard = (env) => env.HEARD.get(env.HEARD.idFromName("one"));

export default {
  async fetch(req, env) {
    const url = new URL(req.url), [, binding, call] = url.pathname.split("/");
    try {
      if (binding === "heard") return Response.json(await heard(env).all());
      if (binding === "clear") return Response.json(await heard(env).clear() ?? null);
      // A file by what someone picked before.
      if (binding === "file") {
        const file = env.FILES.get({ id: url.searchParams.get("id"), name: "x" });
        if (call === "read") return (await file.read({ range: req.headers })) ?? Response.json(null);
        if (call === "write") return Response.json(await file.write(req.body));
        return Response.json(await file[call]());
      }
      if (env[binding]) {
        const said = await env[binding][call](...await req.json());
        return Response.json(JSON.parse(JSON.stringify(said ?? null)));
      }
      return new Response("<!doctype html><title>Desk</title><h1>Desk</h1>", { headers: { "content-type": "text/html" } });
    } catch (e) { return Response.json({ threw: e.message }); }
  },
  async pressed(press, env, ctx) {
    await heard(env).add({ ...press, waits: typeof ctx?.waitUntil });
    if (press.id === "deep") throw new Error("too deep");
  },
};

// An app as they were before an app could name its sites: a network in one word, a secret by its name, and an offer to extensions.
import { DurableObject } from "cloudflare:workers";
import { send } from "./sends.js";

export class Count extends DurableObject {
  async add() { const n = ((await this.ctx.storage.get("n")) ?? 0) + 1; await this.ctx.storage.put("n", n); return n; }
}
/** What it counted so far, and what each worker gets of each of these addresses. */
export default {
  async fetch(req, env) {
    const said = { count: await env.COUNT.getByName("one").add(), key: env.KEY };
    for (const url of new URL(req.url).searchParams.getAll("to")) {
      said[url] = { web: await send(url, env.KEY) };
      for (const other of ["PUBLIC", "ALL", "NONE"]) said[url][other.toLowerCase()] = await (await env[other].fetch(`http://x/?${new URLSearchParams({ url, key: env.KEY })}`)).text();
    }
    return Response.json(said);
  },
};

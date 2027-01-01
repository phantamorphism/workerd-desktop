// Loads code while it runs, in each of the ways that Cloudflare's Worker Loader has.
import { DurableObject, WorkerEntrypoint } from "cloudflare:workers";
import tried from "./tried.txt";

const code = (main, more = {}) => ({ compatibilityDate: "2026-12-01", compatibilityFlags: ["nodejs_compat"], mainModule: "main.js", modules: { "main.js": main }, ...more });
const OUT = { none: { globalOutbound: null } };

/** What stands between loaded code and the network, when the app wants that. */
export class Out extends WorkerEntrypoint {
  fetch(req) { return new Response(`the app answers for ${req.url}, asked by ${this.ctx.props.by}`); }
}

export class Box extends DurableObject {
  async add() {
    this.ctx.storage.sql.exec("CREATE TABLE IF NOT EXISTS mine (n)");
    const loaded = this.env.LOADER.get("kept", () => code(tried, OUT.none));
    return this.ctx.facets.get("kept", () => ({ class: loaded.getDurableObjectClass("Kept") })).add();
  }
}

const asks = {
  /** Cloudflare's own calls. The same everywhere, and test/loader/expected.json is what `wrangler dev` said. */
  async calls(env, ctx) {
    const got = {}, run = async (loaded, path = "/") => (await loaded.getEntrypoint().fetch(`http://x${path}`)).text();
    const say = (text) => code(`export default { fetch: () => new Response(${JSON.stringify(text)}) }`);
    got.load = await run(env.LOADER.load(say("one")));
    let made = 0;
    const get = (name, text) => run(env.LOADER.get(name, async () => { made++; return say(text); }));
    got.get = [await get("a", "first"), await get("a", "second"), await get("b", "third"), made];
    got.env = await run(env.LOADER.load(code("export default { fetch: (r, env) => Response.json(env) }", { env: { a: 1, b: { c: [true] } } })));
    got.named = await env.LOADER.load(code(`import { WorkerEntrypoint } from "cloudflare:workers"; export class Tool extends WorkerEntrypoint { twice(n) { return n * 2 + this.ctx.props.more; } }`)).getEntrypoint("Tool", { props: { more: 1 } }).twice(4);
    got.modules = await run(env.LOADER.load(code(`import { a } from "./lib/a.js"; import t from "./t.txt"; import j from "./j.json"; export default { fetch: () => Response.json([a, t, j.x]) }`, {
      modules: { "main.js": `import { a } from "./lib/a.js"; import t from "./t.txt"; import j from "./j.json"; export default { fetch: () => Response.json([a, t, j.x]) }`, "lib/a.js": "export const a = 1", "t.txt": { text: "words" }, "j.json": { json: { x: 2 } } },
    })));
    const asksOut = "export default { fetch: async () => new Response(await fetch('http://made-up.example/x').then((r) => r.text(), (e) => 'refused')) }";
    got.out = await run(env.LOADER.load(code(asksOut, { globalOutbound: ctx.exports.Out({ props: { by: "a tool" } }) })));
    got.none = await run(env.LOADER.load(code(asksOut, OUT.none)));
    got.passed = await run(env.LOADER.load(code("export default { fetch: async (r, env) => new Response(await env.OUT.fetch('http://y/').then((r) => r.text())) }", { env: { OUT: ctx.exports.Out({ props: { by: "a binding" } }) }, ...OUT.none })));
    got.thrown = await run(env.LOADER.load(code("export default { fetch() { throw new Error('from in there'); } }"))).catch((e) => e.message);
    got.mistake = await run(env.LOADER.load(code("export default {"))).then(() => "ran", () => "refused");
    got.kept = [await env.BOX.getByName("one").add(), await env.BOX.getByName("one").add(), await env.BOX.getByName("two").add()];
    return got;
  },
  add: (env) => env.BOX.getByName("one").add(),
  /** How far the code gets that tries everything. */
  async reach(env, ctx, url, req) {
    const loaded = env.LOADER.load(code(tried, { ...OUT[url.searchParams.get("out")], ...(url.searchParams.has("flags") && { allowExperimental: true }) }));
    return (await loaded.getEntrypoint().fetch(req)).json();
  },
  /** Code with a limit that it goes far past. */
  async busy(env, _, url) {
    const from = Date.now();
    const said = await env.LOADER.load(code("export default { fetch(r) { const end = Date.now(); let n = 0; while (n < 4e9) n++; return new Response('went on'); } }", { limits: { cpuMs: 10 } })).getEntrypoint().fetch(url).then((r) => r.text(), (e) => `stopped: ${e.message}`);
    return { said, ms: Date.now() - from };
  },
  /** Whether what one worker loaded under a name is there for another. */
  name: async (env, _, url) => (await env.LOADER.get("same", () => code(`export default { fetch: () => new Response(${JSON.stringify(url.searchParams.get("by"))}) }`)).getEntrypoint().fetch(url)).text(),
};

export default {
  async fetch(req, env, ctx) {
    const url = new URL(req.url), [, first, ...rest] = url.pathname.split("/");
    if (first === "quiet" || first === "wide") return env[first.toUpperCase()].fetch(new Request(`http://x/${rest.join("/")}${url.search}`, req));
    if (!asks[first]) return new Response("ready");
    try { return Response.json(await asks[first](env, ctx, url, req)); } catch (e) { return Response.json({ threw: e.stack }); }
  },
};

// Sends what it's told to, and says what came back and what it can see.
import { connect } from "cloudflare:sockets";

export default {
  async fetch(req, env) {
    const q = new URL(req.url).searchParams, put = (s) => s.replace("KEY", env.KEY ?? env.OTHER), init = {};
    if (q.has("env")) return Response.json(Object.fromEntries(Object.entries(env).filter(([, v]) => v === null || typeof v !== "object")));
    if (q.has("tcp")) {
      try { return new Response(await new Response(connect(q.get("tcp")).readable).text()); } catch (e) { return new Response(`! ${e.message}`); }
    }
    // Code that comes while it runs, and says what it gets from there.
    if (q.has("loads")) {
      const code = `import { connect } from "cloudflare:sockets";
        export default { async fetch() {
          const res = await fetch(${JSON.stringify(q.get("loads"))}), raw = await new Response(connect("localhost:8805").readable).text().catch((e) => e.message);
          return Response.json({ status: res.status, refused: res.headers.get("cell-refused"), raw });
        } };`;
      return env.LOADER.load({ compatibilityDate: "2026-12-01", mainModule: "a.js", modules: { "a.js": code } }).getEntrypoint().fetch("http://x/");
    }
    if (q.has("auth")) init.headers = { authorization: put(q.get("auth")) };
    if (q.has("basic")) init.headers = { authorization: `Basic ${btoa(put(q.get("basic")))}` };
    if (q.has("ws")) init.headers = { upgrade: "websocket" };
    if (q.has("body")) Object.assign(init, { method: "POST", body: put(q.get("body")) });
    if (q.has("manual")) init.redirect = "manual";
    if (q.has("ms")) init.signal = AbortSignal.timeout(+q.get("ms"));
    try {
      const res = await (q.has("to") ? env[q.get("to")] : globalThis).fetch(put(q.get("url")), init);
      if (res.webSocket) {
        res.webSocket.accept();
        res.webSocket.send("hi");
        return Response.json({ status: res.status, text: await new Promise((done) => res.webSocket.addEventListener("message", (e) => done(e.data))) });
      }
      return Response.json({ status: res.status, text: await res.text(), at: res.url, location: res.headers.get("location"), refused: res.headers.get("cell-refused") });
    } catch (e) { return Response.json({ error: `${e.name}: ${e.message}` }); }
  },
};

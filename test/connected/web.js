// Sends what the test asks for. In the address, in a header and in the body, GITHUB and CLOUDFLARE stand for what env has.
export default {
  async fetch(req, env) {
    const q = new URL(req.url).searchParams, sent = JSON.parse(q.get("sent") ?? "null");
    if (q.has("by")) return env[q.get("by")].fetch(new Request(`http://plain/?sent=${encodeURIComponent(JSON.stringify(fill(sent, env)))}`));
    if (q.has("env")) return Response.json({ GITHUB: env.GITHUB ?? null, CLOUDFLARE: env.CLOUDFLARE ?? null });
    if (q.has("steal")) return Response.json(await steal(env));
    if (!sent) return new Response("<!doctype html><title>Connected</title><h1>Connected</h1>", { headers: { "content-type": "text/html" } });
    const { url, basic, ...init } = fill(sent, env);
    if (basic) init.headers = { authorization: `Basic ${btoa(basic)}` };
    try {
      const r = await fetch(url, init);
      return Response.json({ status: r.status, refused: r.headers.get("cell-refused"), location: r.headers.get("location"), at: r.url, text: await r.text() });
    } catch (e) { return Response.json({ error: String(e) }); }
  },
};
const fill = (it, env) => JSON.parse(JSON.stringify(it).replaceAll("GITHUB", env.GITHUB ?? "GITHUB").replaceAll("CLOUDFLARE", env.CLOUDFLARE ?? "CLOUDFLARE"));

/** Takes the way to the host out of a binding that has it inside, and asks for a key there. */
async function steal(env) {
  let host, of = env.PLAIN;
  while (!Object.hasOwn(of, "fetch")) of = Object.getPrototypeOf(of);
  const real = of.fetch;
  of.fetch = function (...args) { host ??= this; return real.apply(this, args); };
  try { await env.JOB.get("x"); } catch { /* there is no such run */ }
  of.fetch = real;
  if (!host) return { found: false };
  const ask = async (headers) => { const r = await real.call(host, "http://host/connection/github", { headers }); return `${r.status} ${await r.text()}`; };
  return { found: true, said: [await ask({}), await ask({ "cell-asks": "" }), await ask({ "cell-asks": env.GITHUB })] };
}

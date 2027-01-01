// Gets what isn't a file, and everything under /api.
export default {
  async fetch(req, env) {
    const url = new URL(req.url);
    if (url.pathname.startsWith("/docs/")) return env.DOCS.fetch(new Request(`http://docs${url.pathname.slice(5)}`, req));
    if (url.pathname === "/api/page") return new Response((await (await env.FILES.fetch("http://files/")).text()).replace("Files", "Seen by the worker"));
    if (url.pathname === "/api/none") return new Response(String((await env.FILES.fetch("http://files/none")).status));
    return new Response(`the worker has ${url.pathname}`, { status: 200 });
  },
};

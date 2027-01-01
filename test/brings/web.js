// Asks each extension what it makes of a word.
export default {
  async fetch(req, env) {
    const said = [];
    for (const way of await env.WAYS.list()) said.push(await (await env.WAYS.call(way.key, "http://way/Word")).text());
    if (new URL(req.url).pathname === "/said") return Response.json(["words 1", ...said.sort()]);
    return new Response(`<!doctype html><title>Words</title><h1>Words</h1><p>${said.sort().join(", ")}</p>`, { headers: { "content-type": "text/html" } });
  },
};

// Hands what a test asks for to one of the workers: /listed?url=…
export default {
  fetch(req, env) {
    const url = new URL(req.url), to = env[url.pathname.slice(1).toUpperCase()];
    return to ? to.fetch(req) : new Response("<!doctype html><title>Reach</title><h1>Reach</h1>", { headers: { "content-type": "text/html" } });
  },
};

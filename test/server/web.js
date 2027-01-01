// Asks the app's server, and says what it knows of it.
export default {
  async fetch(req, env) {
    const r = await env.SERVER.fetch(new Request(req, { headers: { key: env.KEY } }));
    return Response.json({ ...(await r.json()), same: r.status === 200 });
  },
};

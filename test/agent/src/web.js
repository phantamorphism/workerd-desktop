export { Agent, ContainerProxy, Mounts, Online } from "./containers.js";

/** /<class>/<name>/<what>[/<port>], with what it's given as the body. */
export default {
  async fetch(req, env) {
    const [, kind, name, what, port] = new URL(req.url).pathname.split("/");
    if (!env[kind]) return new Response("Agent");
    const agent = env[kind].getByName(name);
    if (req.headers.get("upgrade")) return agent.fetch(req);
    try {
      if (what === "told") return Response.json(await agent.told());
      if (what === "foreign") { await agent.foreign(); return Response.json({}); }
      const given = await req.text();
      return Response.json(await agent.ask(what, given ? JSON.parse(given) : undefined, port && +port));
    } catch (e) { return Response.json({ failed: String(e) }); }
  },
};

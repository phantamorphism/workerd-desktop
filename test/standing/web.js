/** /<service>/<what>, with what it's given as the body. */
export default {
  async fetch(req, env) {
    const [, service, what] = new URL(req.url).pathname.split("/");
    if (!service) return new Response("Standing");
    try {
      if (service === "lines") {
        const socket = env.LINES.connect("lines:7000"), writer = socket.writable.getWriter();
        await writer.write(new TextEncoder().encode(await req.text()));
        const { value } = await socket.readable.getReader().read();
        await socket.close();
        return Response.json({ got: new TextDecoder().decode(value) });
      }
      return await env[service.toUpperCase()].fetch(`http://${service}/${what}`, { method: "POST", body: await req.text() });
    } catch (e) { return Response.json({ failed: String(e) }); }
  },
};

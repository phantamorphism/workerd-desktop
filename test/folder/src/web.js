// Passes on what the test asks of a folder.
export default {
  async fetch(req, env) {
    const url = new URL(req.url), [, binding, call] = url.pathname.split("/"), path = url.searchParams.get("path") ?? "";
    if (!binding) return new Response("ready");
    try {
      const folder = env[binding];
      if (call === "read") return (await folder.read(path, { range: req.headers })) ?? Response.json(null);
      if (call === "put") return Response.json(await folder.write(path, req.body));
      // Something large that the worker makes itself, piece by piece.
      if (call === "fill") {
        let left = +url.searchParams.get("chunks");
        const wait = +(url.searchParams.get("wait") ?? 0), piece = new Uint8Array(1024 * 1024).fill(120);
        const body = new ReadableStream({ async pull(c) { if (wait) await scheduler.wait(wait); if (left-- > 0) c.enqueue(piece); else c.close(); } });
        return Response.json(await folder.write(path, body));
      }
      // Breaks off halfway, in each way that a stream can.
      if (call === "broken") {
        const how = url.searchParams.get("how"), from = url.searchParams.get("from");
        const body = how === "error" ? new ReadableStream({ start(c) { c.enqueue(new TextEncoder().encode("half")); }, pull(c) { c.error(new Error("no more")); } })
          : how === "fetch" ? (await fetch(from)).body
          : how === "through" ? (await fetch(from)).body.pipeThrough(new TransformStream()) : req.body.pipeThrough(new TransformStream());
        return Response.json(await folder.write(path, body));
      }
      return Response.json((await folder[call](...(await req.json()))) ?? null);
    } catch (e) { return Response.json({ threw: e.message }); }
  },
};

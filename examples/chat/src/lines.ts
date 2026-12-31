import type { Room } from "./web.ts";

// What this app offers its extensions: a room's lines, to read and not to change.
export default {
  async fetch(req, env) {
    const room = new URL(req.url).searchParams.get("room") ?? "lobby";
    console.log(`${req.headers.get("x-called-by")} reads ${room}`);
    return Response.json(await env.ROOMS.get(env.ROOMS.idFromName(room)).lines());
  },
} satisfies ExportedHandler<{ ROOMS: DurableObjectNamespace<Room> }>;

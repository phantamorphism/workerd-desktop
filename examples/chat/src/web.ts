import { DurableObject } from "cloudflare:workers";
import page from "./page.html";

interface Env { ROOMS: DurableObjectNamespace<Room> }

export class Room extends DurableObject<Env> {
  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    ctx.storage.sql.exec("CREATE TABLE IF NOT EXISTS lines (id INTEGER PRIMARY KEY, text TEXT NOT NULL)");
  }
  async fetch() {
    const { 0: client, 1: server } = new WebSocketPair();
    this.ctx.acceptWebSocket(server);
    for (const { text } of this.ctx.storage.sql.exec("SELECT text FROM lines ORDER BY id")) server.send(String(text));
    return new Response(null, { status: 101, webSocket: client });
  }
  webSocketMessage(_: WebSocket, text: string) {
    this.ctx.storage.sql.exec("INSERT INTO lines (text) VALUES (?)", text);
    for (const socket of this.ctx.getWebSockets()) socket.send(text);
  }
}

export default {
  fetch(req, env) {
    const { pathname } = new URL(req.url);
    if (pathname === "/") return new Response(page, { headers: { "content-type": "text/html; charset=utf-8" } });
    if (pathname === "/room" && req.headers.get("upgrade") === "websocket") {
      return env.ROOMS.get(env.ROOMS.idFromName("lobby")).fetch(req);
    }
    return new Response("not found", { status: 404 });
  },
} satisfies ExportedHandler<Env>;

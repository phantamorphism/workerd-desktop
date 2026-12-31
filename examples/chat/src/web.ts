import { DurableObject } from "cloudflare:workers";
import type { Extensions, Windows } from "@phantamorphism/cell";
import page from "./page.html";

interface Env {
  ROOMS: DurableObjectNamespace<Room>;
  WINDOWS: Windows;
  COMMANDS: Extensions;
}

export class Room extends DurableObject<Env> {
  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    ctx.storage.sql.exec("CREATE TABLE IF NOT EXISTS lines (id INTEGER PRIMARY KEY, text TEXT NOT NULL)");
  }
  async fetch() {
    const { 0: client, 1: server } = new WebSocketPair();
    this.ctx.acceptWebSocket(server);
    for (const text of this.lines()) server.send(text);
    return new Response(null, { status: 101, webSocket: client });
  }
  lines() {
    return this.ctx.storage.sql.exec<{ text: string }>("SELECT text FROM lines ORDER BY id").toArray().map((l) => l.text);
  }
  #say(text: string) {
    this.ctx.storage.sql.exec("INSERT INTO lines (text) VALUES (?)", text);
    for (const socket of this.ctx.getWebSockets()) socket.send(text);
  }
  async webSocketMessage(_: WebSocket, text: string) {
    this.#say(text);
    const command = /^\/(\w+)\s*(.*)$/.exec(text);
    if (command) this.#say(await this.#run(command[1], command[2]));
  }
  // Commands come from extensions, which can be installed and removed while the room is open.
  async #run(name: string, args: string) {
    const all = await this.env.COMMANDS.list();
    const info = (c: (typeof all)[number]) => c.info as { name?: string; help?: string } | null;
    const command = all.find((c) => info(c)?.name === name);
    if (!command) return all.length ? `Commands: ${all.map((c) => info(c)?.help).join(", ")}` : "No commands are installed.";
    const res = await this.env.COMMANDS.call(command.key, `http://command/${name}`, {
      method: "POST", body: JSON.stringify({ args, room: this.ctx.id.name }),
    });
    return res.ok ? await res.text() : `${command.name} didn't answer: ${await res.text()}`;
  }
}

const isRoom = (name: string | null): name is string => /^[a-z0-9-]{1,40}$/.test(name ?? "");

export default {
  async fetch(req, env) {
    const { pathname, searchParams } = new URL(req.url);
    const room = searchParams.get("room") ?? "lobby";
    if (!isRoom(room)) return new Response("a room's name has letters, digits and dashes", { status: 400 });

    if (pathname === "/") return new Response(page, { headers: { "content-type": "text/html; charset=utf-8" } });
    if (pathname === "/room" && req.headers.get("upgrade") === "websocket") {
      return env.ROOMS.get(env.ROOMS.idFromName(room)).fetch(req);
    }
    // Every room gets a window of its own. Where there are no windows, the page goes there itself.
    if (pathname === "/open" && req.method === "POST") {
      const path = `/?room=${room}`;
      const opened = await env.WINDOWS.open(room === "lobby" ? "main" : `room-${room}`, { path, title: `Chat: ${room}`, width: 460, height: 560 });
      return Response.json({ opened, path });
    }
    return new Response("not found", { status: 404 });
  },
} satisfies ExportedHandler<Env>;

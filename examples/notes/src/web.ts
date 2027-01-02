import { DurableObject } from "cloudflare:workers";
import page from "./page.html";

interface Env {
  NOTES: DurableObjectNamespace<Notes>;
  VAULT: Fetcher;
  UNBOUND: Fetcher;
  /** A secret that nobody set isn't there. */
  AUTHOR?: string;
}

export class Notes extends DurableObject<Env> {
  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    ctx.storage.sql.exec(
      "CREATE TABLE IF NOT EXISTS notes (id INTEGER PRIMARY KEY, text TEXT NOT NULL, sig TEXT NOT NULL, author TEXT, at INTEGER NOT NULL)",
    );
  }
  list() {
    return this.ctx.storage.sql.exec("SELECT * FROM notes ORDER BY id").toArray();
  }
  add(text: string, sig: string, author: string | null) {
    this.ctx.storage.sql.exec("INSERT INTO notes (text, sig, author, at) VALUES (?, ?, ?, ?)", text, sig, author, Date.now());
    return this.list();
  }
}

// The key comes from the native vault. On Cloudflare, vault.cloudflare.ts answers instead.
async function sign(env: Env, text: string) {
  const res = await env.VAULT.fetch("http://vault/v1/signing-key");
  if (!res.ok) throw new Error(`the vault answered ${res.status}`);
  const hmac = { name: "HMAC", hash: "SHA-256" };
  const key = await crypto.subtle.importKey("raw", await res.arrayBuffer(), hmac, false, ["sign"]);
  const mac = await crypto.subtle.sign("HMAC", key, new TextEncoder().encode(text));
  return [...new Uint8Array(mac)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

export default {
  async fetch(req, env) {
    const { pathname } = new URL(req.url);
    const notes = env.NOTES.get(env.NOTES.idFromName("main"));

    if (pathname === "/") {
      return new Response(page, {
        headers: {
          "content-type": "text/html; charset=utf-8",
          "content-security-policy": "default-src 'self'; style-src 'unsafe-inline'; script-src 'unsafe-inline'",
        },
      });
    }
    if (pathname === "/api/notes" && req.method === "GET") return Response.json(await notes.list());
    if (pathname === "/api/notes" && req.method === "POST") {
      const { text } = await req.json<{ text?: unknown }>();
      if (typeof text !== "string" || !text.trim()) return new Response("text is required", { status: 400 });
      console.log(`saving a note of ${text.length} characters`);
      return Response.json(await notes.add(text, await sign(env, text), env.AUTHOR ?? null));
    }
    // The other worker has no VAULT binding. This asks it to try to reach the vault anyway.
    if (pathname === "/api/unbound" && req.method === "POST") {
      return env.UNBOUND.fetch("http://unbound/", { method: "POST", body: await req.text() });
    }
    return new Response("not found", { status: 404 });
  },
} satisfies ExportedHandler<Env>;

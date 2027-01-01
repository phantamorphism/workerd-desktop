import type { Folder } from "@phantamorphism/cell";
import page from "./page.html";

interface Env {
  TEXTS: Folder;
}

const isText = (name: string) => /\.(txt|md|markdown|csv|json|ya?ml|toml|ini|log)$/i.test(name);

export default {
  async fetch(req, env) {
    const { pathname, searchParams } = new URL(req.url), path = searchParams.get("path") ?? "";
    if (pathname === "/") return new Response(page, { headers: { "content-type": "text/html; charset=utf-8" } });

    // Someone may choose a folder, or take it away, while this runs. So it asks each time.
    const folder = await env.TEXTS.info();
    if (pathname === "/folder") {
      if (!folder?.available) return Response.json({ folder, entries: [] });
      const entries = [];
      for (let cursor: string | undefined; ;) {
        const some = await env.TEXTS.list(path, { cursor });
        entries.push(...(some?.entries ?? []));
        if (!some?.cursor) break;
        cursor = some.cursor;
      }
      const shown = entries.filter((e) => !e.name.startsWith(".") && (e.kind === "folder" || (e.kind === "file" && isText(e.name))));
      return Response.json({ folder, entries: shown });
    }
    if (pathname !== "/text" || !isText(path)) return new Response("not found", { status: 404 });
    try {
      if (req.method === "PUT") {
        // Another program may have changed the file since it was opened here.
        const now = await env.TEXTS.stat(path), had = req.headers.get("if-match");
        if (now && now.etag !== had) return new Response("This file has changed since you opened it. Open it again to see how it is now.", { status: 409 });
        const { etag = "" } = await env.TEXTS.write(path, await req.text());
        return new Response(null, { status: 204, headers: { etag } });
      }
      const file = await env.TEXTS.read(path);
      if (!file) return new Response("This file isn't there any more.", { status: 404 });
      return new Response(file.body, { headers: { "content-type": "text/plain; charset=utf-8", etag: file.headers.get("etag") ?? "" } });
    } catch (e) {
      return new Response((e as Error).message, { status: 400 });
    }
  },
} satisfies ExportedHandler<Env>;

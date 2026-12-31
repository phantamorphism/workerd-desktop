import type { Windows } from "@phantamorphism/cell";
import page from "./page.html";

interface Env {
  FILES: R2Bucket;
  WINDOWS: Windows;
}

export default {
  async fetch(req, env) {
    const { pathname, searchParams } = new URL(req.url);
    if (pathname === "/") return new Response(page, { headers: { "content-type": "text/html; charset=utf-8" } });
    if (pathname === "/files") {
      const listed = await env.FILES.list({ include: ["httpMetadata"], cursor: searchParams.get("cursor") ?? undefined });
      return Response.json({ cursor: listed.truncated ? listed.cursor : null, files: listed.objects.map((o) => ({ name: o.key, size: o.size, uploaded: o.uploaded, type: o.httpMetadata?.contentType ?? "" })) });
    }
    if (!pathname.startsWith("/files/")) return new Response("not found", { status: 404 });

    const name = decodeURIComponent(pathname.slice("/files/".length));
    switch (req.method) {
      case "PUT":
        await env.FILES.put(name, req.body, { httpMetadata: { contentType: req.headers.get("content-type") ?? "application/octet-stream" } });
        return new Response(null, { status: 201 });
      case "DELETE":
        await env.FILES.delete(name);
        return new Response(null, { status: 204 });
      // A file gets a window of its own. Where there are no windows, the page goes there itself.
      case "POST":
        return Response.json({ opened: await env.WINDOWS.open(await windowFor(name), { path: pathname, title: name, width: 760, height: 600 }) });
      case "GET":
        return serve(req, env, name);
    }
    return new Response(null, { status: 405 });
  },
} satisfies ExportedHandler<Env>;

/** A window's name has only letters and digits, and a file's name can have anything. */
async function windowFor(name: string) {
  const hash = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(name));
  return `file-${[...new Uint8Array(hash, 0, 16)].map((b) => b.toString(16).padStart(2, "0")).join("")}`;
}

async function serve(req: Request, env: Env, name: string) {
  const file = await env.FILES.get(name, { range: req.headers, onlyIf: req.headers });
  if (!file) return new Response("there is no such file", { status: 404 });
  const headers = new Headers({
    etag: file.httpEtag, "accept-ranges": "bytes", "x-content-type-options": "nosniff",
    // A page that someone saved here can't act as this app.
    "content-security-policy": "sandbox; default-src 'none'; img-src 'self'; media-src 'self'; style-src 'unsafe-inline'",
  });
  file.writeHttpMetadata(headers);
  if (!("body" in file)) return new Response(null, { status: 304, headers });
  const part = req.headers.has("range") && file.range && "offset" in file.range ? file.range : null;
  if (!part) return new Response(file.body, { headers });
  const { offset = 0, length = file.size - offset } = part;
  headers.set("content-range", `bytes ${offset}-${offset + length - 1}/${file.size}`);
  return new Response(file.body, { status: 206, headers });
}

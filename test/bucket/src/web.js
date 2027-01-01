// What a bucket does, asked in ways that give the same answer each time. The tests compare it between
// the desktop and `wrangler dev`.
const text = (o) => o && o.text();
const failed = async (what) => { try { await what; return "it worked"; } catch (e) { return e.message.replace(/\s*\(.*$/, ""); } };
const about = (o) => o && ({ key: o.key, size: o.size, etag: o.etag, http: o.httpMetadata, custom: o.customMetadata, md5: o.checksums.toJSON().md5, dated: Date.now() - o.uploaded < 60_000, version: typeof o.version });

async function ask({ FILES: b, OTHER: other }, long) {
  for (const each of [b, other]) await each.delete((await each.list()).objects.map((o) => o.key));
  const got = { empty: (await b.list()).objects.length, missing: await b.get("nothing"), none: await b.head("nothing") };

  got.put = about(await b.put("notes/a.txt", "0123456789", { httpMetadata: { contentType: "text/plain", cacheControl: "no-store" }, customMetadata: { by: "Zoë" } }));
  got.head = about(await b.head("notes/a.txt"));
  got.get = await text(await b.get("notes/a.txt"));
  got.range = await text(await b.get("notes/a.txt", { range: { offset: 2, length: 3 } }));
  got.suffix = await text(await b.get("notes/a.txt", { range: { suffix: 4 } }));
  got.elsewhere = await other.get("notes/a.txt");

  // Only if it's the one that was read.
  const { etag } = got.put;
  got.same = await text(await b.get("notes/a.txt", { onlyIf: { etagMatches: etag } }));
  got.unchanged = "body" in await b.get("notes/a.txt", { onlyIf: { etagDoesNotMatch: etag } });
  got.lost = await b.put("notes/a.txt", "x", { onlyIf: { etagMatches: "0".repeat(32) } });
  got.taken = await b.put("notes/a.txt", "x", { onlyIf: { etagDoesNotMatch: "*" } });
  got.won = (await b.put("notes/a.txt", "changed", { onlyIf: { etagMatches: etag } })).size;
  got.checked = await failed(b.put("notes/bad.txt", "x", { md5: "0".repeat(32) }));
  got.unchecked = await b.head("notes/bad.txt");
  got.race = (await Promise.all(Array.from({ length: 8 }, (_, i) => b.put("race", `${i}`, { onlyIf: { etagDoesNotMatch: "*" } })))).filter(Boolean).length;

  // Names that a folder of files would mix up.
  const names = ["a", "a/b", "A", "a//b", "a/", " ", "é", "e\u0301", "%2F", "x".repeat(long), ".hidden", "con\\nul:*?", "日本/語.txt"];
  for (const name of names) await other.put(name, name);
  got.names = [];
  for (const name of names) got.names.push(await text(await other.get(name)) === name);
  got.order = (await other.list()).objects.map((o) => o.key.slice(0, 12));

  for (const day of ["01/a", "01/b", "02/a", "03"]) await b.put(`days/${day}`, day);
  const folders = await b.list({ prefix: "days/", delimiter: "/" });
  got.folders = [folders.objects.map((o) => o.key), folders.delimitedPrefixes, folders.truncated];
  got.pages = [];
  for (let cursor, more = true; more;) {
    const page = await b.list({ prefix: "days/", limit: 3, cursor });
    got.pages.push(page.objects.map((o) => o.key));
    [cursor, more] = [page.cursor, page.truncated];
  }

  // In parts, and one that's given up.
  const part = (n) => new Uint8Array(5 << 20).fill(n), upload = await b.createMultipartUpload("big", { httpMetadata: { contentType: "x/y" } });
  const end = await upload.uploadPart(2, "end"), parts = [await b.resumeMultipartUpload("big", upload.uploadId).uploadPart(1, part(7)), end];
  got.big = about(await upload.complete(parts));
  got.tail = await text(await b.get("big", { range: { suffix: 3 } }));
  const dropped = await b.createMultipartUpload("dropped");
  await dropped.uploadPart(1, "x");
  await dropped.abort();
  got.dropped = [await b.head("dropped"), await failed(dropped.complete([{ partNumber: 1, etag: "x" }]))];

  await b.delete(["days/01/a", "days/01/b", "was never here"]);
  got.left = (await b.list()).objects.map((o) => o.key);
  await b.delete("big");
  return got;
}

export default {
  async fetch(req, env) {
    const { pathname, searchParams } = new URL(req.url);
    if (pathname === "/ask") return Response.json(await ask(env, +(searchParams.get("long") ?? 1024)));
    if (pathname === "/unbound") return env.UNBOUND.fetch(req);
    const name = pathname.slice(1);
    if (req.method === "PUT") return Response.json({ size: (await env.FILES.put(name, req.body)).size });
    const file = await env.FILES.get(name);
    return file ? new Response(file.body) : new Response(null, { status: 404 });
  },
};

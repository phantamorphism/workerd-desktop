// Does the same with Cell's own bucket and with one from an extension, and says where they differ.
const NAMES = ["a", "a/", "a/b", "a//b", "a/b/c", "a.b", "a-b", "a b", "A", "A/b", "a.", "a~", "a0", "é", "e\u0301", "日本/語.txt", "日本", "\u{1F600}", "\uFFFD", "%2F", "a%2Fb", "meta", "meta/etag", "a/meta", ".sgwtmp", ".sgwtmp/x", "Trips/2026/Beach 1.JPG",
  `${"l".repeat(199)}`, `${"l".repeat(200)}`, `${"l".repeat(200)}/x`, `${"l".repeat(200)}.`, `${"l".repeat(200)}../y`, `${"l".repeat(210)}`, `${"l".repeat(210)}/x/y`, "<&>\"'", "a+b", "a=b&c", "a?b#c", "tab\there", "{}|\\^`[]"];
const text = (o) => o && ({ key: o.key, size: o.size, etag: o.etag, http: o.httpMetadata, custom: o.customMetadata, range: o.range });

export default {
  async fetch(req, { OWN, OTHER }) {
    const q = new URL(req.url).searchParams;
    let seed = +q.get("seed") || 1, n = 0;
    const r = (most) => { seed = (seed * 48271) % 2147483647; return seed % most; }, one = (list) => list[r(list.length)];
    const same = async (what, f) => {
      n++;
      const [a, b] = await Promise.all([OWN, OTHER].map((bucket) => f(bucket).then((v) => JSON.stringify(v), (e) => `failed: ${e.message}`)));
      if (a !== b) throw Response.json({ what, own: a, other: b, n });
    };
    const etags = {};
    try {
      for (const b of [OWN, OTHER]) for (let l; (l = await b.list()).objects.length;) await b.delete(l.objects.map((o) => o.key));
      for (let i = 0; i < +q.get("ops"); i++) {
        const key = one(NAMES), kind = r(10);
        if (kind < 4) {
          const body = "x".repeat(r(5)) + "y".repeat(r(3) * 1000), etag = etags[key];
          const options = {
            httpMetadata: one([{}, { contentType: "text/plain" }, { contentEncoding: "gzip", contentLanguage: "af" }, { cacheControl: "no-store", contentDisposition: 'attachment; filename="a  b.txt"' }]),
            customMetadata: one([{}, { by: "Zoë", two: "a  b" }, { long: "z".repeat(900) }]),
            onlyIf: one([undefined, undefined, { etagDoesNotMatch: "*" }, { etagMatches: etag ?? "0" }, { etagMatches: "0" }]),
          };
          await same(["put", key, body.length, options], async (b) => { const o = await b.put(key, body, options); if (o && b === OWN) etags[key] = o.etag; return text(o); });
        } else if (kind < 5) await same(["delete", key], (b) => b.delete(key));
        else if (kind < 7) {
          const range = one([undefined, { offset: r(4) }, { offset: r(3), length: 1 + r(9) }, { suffix: 1 + r(5) }]);
          await same(["get", key, range], async (b) => { const o = await b.get(key, { range }); return o && [text(o), await o.text()]; });
        } else if (kind < 8) await same(["head", key], async (b) => text(await b.head(key)));
        else {
          const options = { prefix: one([undefined, "", "a", "a/", "a.", "l", "A", "日", `${"l".repeat(200)}`, `${"l".repeat(200)}/`, key]), delimiter: one([undefined, "/", "/", "/", ".", "l", "//"]), limit: one([undefined, 1, 2, 3, 7]), startAfter: one([undefined, undefined, key, "a/", "b"]), include: one([[], ["httpMetadata", "customMetadata"]]) };
          // All pages together, because how full each of them is may differ.
          await same(["list", options], async (b) => {
            const all = [], pages = [];
            for (let cursor; pages.length < 200;) {
              const l = await b.list({ ...options, cursor });
              all.push(...l.objects.map(text), ...l.delimitedPrefixes);
              pages.push(l.objects.length + l.delimitedPrefixes.length);
              if (!l.truncated) break;
              cursor = l.cursor;
            }
            return [all.map((x) => JSON.stringify(x)).sort(), pages.every((p) => p <= (options.limit ?? 1000))];
          });
        }
      }
    } catch (e) { if (e instanceof Response) return e; throw e; }
    return Response.json({ n });
  },
};

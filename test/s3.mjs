// A small server that speaks S3, for the tests. It works out every signature itself and can misbehave on request.
import { createHash, createHmac } from "node:crypto";
import { createServer } from "node:http";

const hash = (data) => createHash("sha256").update(data).digest("hex"), sign = (key, text) => createHmac("sha256", key).update(text).digest();
const xml = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
const encode = (s) => encodeURIComponent(s).replace(/[!'()*]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`);

/** `misbehave` is asked before each answer: a status to fail with, "drop" to hang up, or nothing. */
export async function s3({ id = "AKIDEXAMPLE", secret = "se/cret+key", region = "auto", bucket = "backups", page = 1000 } = {}) {
  const it = { objects: new Map(), asked: [], misbehave: () => null, id, secret, region, bucket };
  const server = createServer(async (req, res) => {
    const chunks = [];
    for await (const c of req) chunks.push(c);
    const body = Buffer.concat(chunks), url = new URL(req.url, "http://x"), [, named, ...rest] = url.pathname.split("/"), key = decodeURIComponent(rest.join("/"));
    it.asked.push(`${req.method} ${key || url.searchParams.get("prefix")}`);
    const fail = (status, code) => { res.writeHead(status, { "content-type": "application/xml" }).end(`<?xml version="1.0"?><Error><Code>${code}</Code><Message>${code} &amp; so on</Message></Error>`); };
    const odd = it.misbehave(req.method, key);
    if (odd === "drop") return req.socket.destroy();
    if (odd) return fail(odd, "SlowDown");

    const said = /^AWS4-HMAC-SHA256 Credential=([^/]+)\/(\d{8})\/([^/]+)\/s3\/aws4_request, SignedHeaders=([^,]+), Signature=([0-9a-f]{64})$/.exec(req.headers.authorization ?? "");
    if (!said) return fail(400, "AuthorizationHeaderMalformed");
    const [, who, day, where, names, signature] = said, time = req.headers["x-amz-date"];
    if (who !== it.id) return fail(403, "InvalidAccessKeyId");
    if (where !== it.region) return fail(400, "AuthorizationHeaderMalformed");
    const query = [...url.searchParams].map(([n, v]) => `${encode(n)}=${encode(v)}`).sort().join("&");
    const canonical = [req.method, url.pathname, query, ...names.split(";").map((n) => `${n}:${req.headers[n]}`), "", names, hash(body)].join("\n");
    const text = ["AWS4-HMAC-SHA256", time, `${day}/${where}/s3/aws4_request`, hash(canonical)].join("\n");
    const right = ["s3", "aws4_request"].reduce(sign, sign(sign(`AWS4${it.secret}`, day), where));
    if (sign(right, text).toString("hex") !== signature || req.headers["x-amz-content-sha256"] !== hash(body) || !time.startsWith(day)) return fail(403, "SignatureDoesNotMatch");
    if (Math.abs(Date.parse(time.replace(/(....)(..)(..T..)(..)(..Z)/, "$1-$2-$3:$4:$5")) - Date.now()) > 15 * 60_000) return fail(403, "RequestTimeTooSkewed");
    if (named !== it.bucket) return fail(404, "NoSuchBucket");

    if (req.method === "PUT") { it.objects.set(key, body); return res.writeHead(200).end(); }
    if (req.method === "DELETE") { it.objects.delete(key); return res.writeHead(204).end(); }
    if (key) return it.objects.has(key) ? res.writeHead(200).end(it.objects.get(key)) : fail(404, "NoSuchKey");
    const prefix = url.searchParams.get("prefix") ?? "", cut = url.searchParams.get("delimiter"), after = url.searchParams.get("continuation-token") ?? "";
    const all = [...it.objects.keys()].filter((k) => k.startsWith(prefix)).sort();
    const found = [...new Set(all.map((k) => { const end = cut ? k.indexOf(cut, prefix.length) : -1; return end < 0 ? k : k.slice(0, end + 1); }))].filter((k) => k > after);
    const shown = found.slice(0, page), more = found.length > page;
    res.writeHead(200, { "content-type": "application/xml" }).end(`<?xml version="1.0"?><ListBucketResult><Name>${it.bucket}</Name><IsTruncated>${more}</IsTruncated>${more ? `<NextContinuationToken>${xml(shown.at(-1))}</NextContinuationToken>` : ""}${
      shown.map((k) => (it.objects.has(k) ? `<Contents><Key>${xml(k)}</Key><Size>${it.objects.get(k).length}</Size></Contents>` : `<CommonPrefixes><Prefix>${xml(k)}</Prefix></CommonPrefixes>`)).join("")}</ListBucketResult>`);
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  it.endpoint = `http://127.0.0.1:${server.address().port}`;
  it.close = () => { server.closeAllConnections(); server.close(); };
  return it;
}

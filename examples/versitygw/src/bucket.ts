// Answers what workerd's R2 asks of whatever keeps a bucket's files, from a server that speaks S3. What it asks is in
// workerd.capnp, at ClusterBucket.
import { S3, inside, text, type Ask } from "./s3.ts";
import { fits, isMore, key, place, start } from "./versitygw.ts";

interface Env { SERVER: Fetcher; KEY: string }
interface Entry { place: string; about?: { size: number; etag: string; modified: number } }

const KEPT = ["content-type", "content-language", "content-disposition", "content-encoding", "cache-control"];
const bare = (etag: string | null) => (etag ?? "").replace(/^(W\/)?"|"$/g, "");
const refuse = (status: number, code: string, message = code) => Response.json({ code, message }, { status });

/** What an object is stored with, as S3 wants it. */
function given(from: Headers): Record<string, string> {
  const to: Record<string, string> = {};
  for (const name of KEPT) if (from.has(name)) to[name] = from.get(name)!;
  for (const [name, value] of from) if (name.startsWith("x-meta-")) to[`x-amz-${name.slice(2)}`] = value;
  return to;
}

/** The same on the way back. */
function told(from: Headers): Headers {
  const to = new Headers({ "x-version": bare(from.get("etag")), "x-modified": String(Date.parse(from.get("last-modified") ?? "") || 0) });
  for (const name of [...KEPT, "etag", "content-length", "content-range"]) if (from.has(name)) to.set(name, from.get(name)!);
  for (const [name, value] of from) if (name.startsWith("x-amz-meta-")) to.set(`x-${name.slice(6)}`, value);
  return to;
}

/** What went wrong, as the server says it. */
async function failure(r: Response): Promise<Response> {
  const said = await r.text(), code = text(said, "Code") || { 404: "NoSuchKey", 412: "PreconditionFailed", 416: "InvalidRange" }[r.status] || "InternalError";
  if (r.status >= 500 || r.status === 403) console.error(`the storage server answered ${r.status} ${code}: ${text(said, "Message")}`);
  return refuse(r.ok ? 500 : r.status, code, text(said, "Message"));
}

class Failed extends Error {
  answer: Response;
  constructor(answer: Response) { super("the storage server refused"); this.answer = answer; }
}

/** The server's one bucket is made when it's first needed. */
let made = false;

async function ask(s3: S3, what: Ask): Promise<Response> {
  if (!made) {
    const r = await s3.ask({ method: "PUT" });
    if (!r.ok && r.status !== 409) throw new Failed(await failure(r));
    await r.body?.cancel();
    made = true;
  }
  return s3.ask(what);
}

async function read(s3: S3, what: Ask): Promise<string> {
  const r = await ask(s3, what);
  if (!r.ok) throw new Failed(await failure(r));
  const said = await r.text();
  // The server may find out only after it began to answer.
  if (said.includes("<Error>")) throw new Failed(refuse(500, text(said, "Code"), text(said, "Message")));
  return said;
}

/** What's there in order, from after a place on. With `folders`, each of them counts as one. */
async function* walk(s3: S3, prefix: string, after: string, folders: boolean, page: number): AsyncGenerator<Entry> {
  // From the middle of a name that goes on in a folder, that one first.
  const inner = folders && after.startsWith(prefix) ? after.slice(0, after.indexOf("/", prefix.length) + 1) : "";
  if (inner && isMore(inner)) {
    yield* walk(s3, inner, after, folders, page);
    after = `${inner}~`;
  }
  for (let more = true; more;) {
    const query: Record<string, string> = { "list-type": "2", prefix, "max-keys": String(page) };
    if (after) query["start-after"] = after;
    if (folders) query.delimiter = "/";
    const said = await read(s3, { method: "GET", query });
    const found: Entry[] = inside(said, "Contents").map((x) => ({ place: text(x, "Key"), about: { size: +text(x, "Size"), etag: bare(text(x, "ETag")), modified: Date.parse(text(x, "LastModified")) } }));
    found.push(...inside(said, "CommonPrefixes").map((x) => ({ place: text(x, "Prefix") })));
    found.sort((a, b) => (a.place < b.place ? -1 : 1));
    for (const entry of found) {
      const end = entry.about ? entry.place : `${entry.place}~`;
      if (end <= after) continue;
      if (!entry.about && isMore(entry.place)) yield* walk(s3, entry.place, after, folders, page);
      else yield entry;
      after = end;
    }
    more = found.length > 0 && text(said, "IsTruncated") === "true";
  }
}

async function list(s3: S3, q: URLSearchParams): Promise<Response> {
  const prefix = q.get("prefix") ?? "", cut = q.get("delimiter") ?? "", max = +(q.get("max") ?? 1000);
  const after = [place(q.get("start-after") ?? ""), q.get("token") ?? ""].sort()[1];
  const objects = [], prefixes: string[] = [];
  let last = "";
  for await (const { place: at, about } of walk(s3, start(prefix), after, cut === "/", Math.min(max + 1, 1000))) {
    const name = key(at);
    // Something else put it there, or "." found a folder.
    if (name === null || !name.startsWith(prefix)) continue;
    const end = about && cut && cut !== "/" ? name.indexOf(cut, prefix.length) : -1;
    const folder = !about ? name : end < 0 ? null : name.slice(0, end + cut.length);
    if (folder !== null && folder === prefixes.at(-1)) { last = at; continue; }
    if (objects.length + prefixes.length === max) return Response.json({ objects, prefixes, token: last });
    if (folder !== null) prefixes.push(folder);
    else objects.push({ key: name, version: about!.etag, ...about });
    last = about ? at : `${at}~`;
  }
  return Response.json({ objects, prefixes });
}

async function parts(s3: S3, at: string, uploadId: string): Promise<Response> {
  const all = [];
  for (let marker = "0"; marker;) {
    const said = await read(s3, { method: "GET", place: at, query: { uploadId, "part-number-marker": marker } });
    all.push(...inside(said, "Part").map((x) => ({ part: +text(x, "PartNumber"), etag: bare(text(x, "ETag")), size: +text(x, "Size") })));
    marker = text(said, "IsTruncated") === "true" ? text(said, "NextPartNumberMarker") : "";
  }
  return Response.json(all);
}

async function answer(req: Request, s3: S3): Promise<Response> {
  const url = new URL(req.url), q = url.searchParams, name = decodeURIComponent(url.pathname.slice(1)), { method, body } = req;
  if (!name) return q.has("list") ? list(s3, q) : refuse(405, "MethodNotAllowed");
  const at = place(name), uploadId = q.get("upload");
  if (!fits(at)) return refuse(400, "InvalidObjectName", "The name is too long for a file on this computer.");

  if (method === "POST" && q.has("uploads")) {
    const said = await read(s3, { method, place: at, query: { uploads: "" }, headers: given(req.headers) });
    return Response.json({ uploadId: text(said, "UploadId") });
  }
  if (uploadId !== null) {
    if (method === "GET") return parts(s3, at, uploadId);
    if (method === "POST") {
      const chosen: { part: number; etag: string }[] = await req.json();
      const xml = chosen.map((p) => `<Part><PartNumber>${+p.part}</PartNumber><ETag>"${bare(p.etag).replace(/[^\w-]/g, "")}"</ETag></Part>`).join("");
      await read(s3, { method, place: at, query: { uploadId }, body: `<CompleteMultipartUpload>${xml}</CompleteMultipartUpload>` });
      return Response.json({});
    }
    const r = await ask(s3, { method, place: at, query: { uploadId, ...(method === "PUT" && { partNumber: q.get("part") ?? "" }) }, body });
    if (!r.ok) return failure(r);
    return method === "PUT" ? Response.json({ etag: bare(r.headers.get("etag")) }) : new Response(null, { status: 204 });
  }

  const headers: Record<string, string> = {};
  if (method === "PUT") {
    Object.assign(headers, given(req.headers));
    const match = req.headers.get("if-match");
    if (match !== null) headers["if-match"] = `"${bare(match)}"`;
    if (req.headers.has("if-none-match")) headers["if-none-match"] = "*";
  } else if (req.headers.has("range")) headers.range = req.headers.get("range")!;
  const r = await ask(s3, { method, place: at, headers, body });
  if (method === "HEAD" && !r.ok) return new Response(null, { status: r.status });
  if (!r.ok) return failure(r);
  // As it was stored, whatever its encoding says.
  return new Response(r.body, { status: r.status, headers: told(r.headers), encodeBody: "manual" });
}

export default {
  async fetch(req, env) {
    try {
      return await answer(req, new S3(env.SERVER, env.KEY));
    } catch (e) {
      if (e instanceof Failed) return e.answer;
      throw e;
    }
  },
} satisfies ExportedHandler<Env>;

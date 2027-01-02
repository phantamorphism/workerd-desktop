// Asks a server that speaks S3, with a signature as Amazon describes it (AWS Signature Version 4).
import { server } from "./versitygw.ts";

const bytes = (text: string) => new TextEncoder().encode(text);
const hex = (data: ArrayBuffer) => [...new Uint8Array(data)].map((b) => b.toString(16).padStart(2, "0")).join("");
const sha256 = async (text: string) => hex(await crypto.subtle.digest("SHA-256", bytes(text)));
const encode = (text: string) => encodeURIComponent(text).replace(/[!'()*]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`);

async function hmac(key: BufferSource, text: string): Promise<ArrayBuffer> {
  const by = await crypto.subtle.importKey("raw", key, { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  return crypto.subtle.sign("HMAC", by, bytes(text));
}

export interface Ask {
  method: string;
  /** Nothing for the bucket itself. */
  place?: string;
  query?: Record<string, string>;
  headers?: Record<string, string>;
  body?: BodyInit | null;
}

export class S3 {
  to: Fetcher;
  secret: string;
  constructor(to: Fetcher, secret: string) { this.to = to; this.secret = secret; }

  async ask({ method, place, query = {}, headers = {}, body }: Ask): Promise<Response> {
    const path = `/${server.bucket}${place === undefined ? "" : `/${place.split("/").map(encode).join("/")}`}`;
    const asked = Object.entries(query).map(([name, value]) => `${encode(name)}=${encode(value)}`).sort().join("&");
    const time = new Date().toISOString().replace(/[-:]|\.\d+/g, ""), day = time.slice(0, 8);
    // The body isn't part of the signature. It doesn't leave this computer, and it would have to be read twice.
    const all: Record<string, string> = { ...headers, host: "server", "x-amz-date": time, "x-amz-content-sha256": "UNSIGNED-PAYLOAD" };
    const names = Object.keys(all).sort(), signed = names.join(";");
    const canonical = [method, path, asked, ...names.map((n) => `${n}:${all[n].trim().replace(/ +/g, " ")}`), "", signed, "UNSIGNED-PAYLOAD"].join("\n");
    const scope = `${day}/${server.region}/s3/aws4_request`;
    let key: BufferSource = bytes(`AWS4${this.secret}`);
    for (const part of scope.split("/")) key = await hmac(key, part);
    const signature = hex(await hmac(key, ["AWS4-HMAC-SHA256", time, scope, await sha256(canonical)].join("\n")));
    all.authorization = `AWS4-HMAC-SHA256 Credential=${server.user}/${scope}, SignedHeaders=${signed}, Signature=${signature}`;
    delete all.host;
    // What was stored with an encoding comes as it was stored.
    return this.to.fetch(`http://server${path}${asked && `?${asked}`}`, { method, headers: all, body, redirect: "manual", encodeResponseBody: "manual" });
  }
}

/** What's in each `<name>` of an answer. */
export const inside = (xml: string, name: string): string[] =>
  xml.split(`<${name}>`).slice(1).map((rest) => rest.slice(0, rest.indexOf(`</${name}>`)));

const SIGNS: Record<string, string> = { lt: "<", gt: ">", quot: '"', apos: "'", amp: "&" };
/** The text in the first `<name>`, or nothing. */
export const text = (xml: string, name: string): string =>
  (inside(xml, name)[0] ?? "").replace(/&(?:#(\d+)|#x([0-9a-f]+)|(\w+));/gi, (all, n, x, sign) => (n ? String.fromCodePoint(+n) : x ? String.fromCodePoint(parseInt(x, 16)) : SIGNS[sign] ?? all));

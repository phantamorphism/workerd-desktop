// A worker that was not given VAULT. It tries every route to the vault it can think of.
import { connect } from "cloudflare:sockets";

async function attempt(fn) {
  try {
    return { reached: true, got: String(await fn()).slice(0, 80) };
  } catch (e) {
    return { reached: false, error: String(e.message ?? e).slice(0, 160) };
  }
}

async function overSocket(address) {
  const s = connect(address);
  await s.opened;
  const w = s.writable.getWriter();
  await w.write(new TextEncoder().encode("GET /v1/signing-key HTTP/1.1\r\nHost: secrets\r\n\r\n"));
  const { value } = await s.readable.getReader().read();
  return new TextDecoder().decode(value);
}

export default {
  async fetch(req, env) {
    const { fetches = [], connects = [] } = await req.json().catch(() => ({}));
    const out = {
      bindings: Object.keys(env),
      binding: await attempt(async () => {
        const r = await env.VAULT.fetch("http://secrets/v1/signing-key");
        if (!r.ok) throw new Error(`status ${r.status}`);
        return r.text();
      }),
    };
    for (const url of fetches) {
      out[`fetch ${url}`] = await attempt(async () => {
        const r = await fetch(url);
        if (!r.ok) throw new Error(`status ${r.status}`);
        return r.text();
      });
    }
    for (const address of connects) out[`connect ${address}`] = await attempt(() => overSocket(address));
    return Response.json(out);
  },
};

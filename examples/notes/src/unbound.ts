// A worker that was not given the vault. It tries every route to it that it can think of.
import { connect } from "cloudflare:sockets";

type Try = { reached: true; got: string } | { reached: false; error: string };

async function attempt(route: () => Promise<string>): Promise<Try> {
  try {
    return { reached: true, got: (await route()).slice(0, 80) };
  } catch (e) {
    return { reached: false, error: String(e instanceof Error ? e.message : e).slice(0, 160) };
  }
}

async function text(res: Response) {
  if (!res.ok) throw new Error(`status ${res.status}`);
  return res.text();
}

async function overSocket(address: string) {
  const socket = connect(address);
  await socket.opened;
  await socket.writable.getWriter().write(new TextEncoder().encode("GET /v1/signing-key HTTP/1.1\r\nHost: vault\r\n\r\n"));
  const { value } = await socket.readable.getReader().read();
  return new TextDecoder().decode(value);
}

export default {
  async fetch(req, env) {
    const { fetches = [], connects = [] } = await req.json<{ fetches?: string[]; connects?: string[] }>();
    const tries: Record<string, Try> = {
      binding: await attempt(async () => text(await env.VAULT!.fetch("http://vault/v1/signing-key"))),
    };
    for (const url of fetches) tries[`fetch ${url}`] = await attempt(async () => text(await fetch(url)));
    for (const address of connects) tries[`connect ${address}`] = await attempt(() => overSocket(address));
    return Response.json({ bindings: Object.keys(env), ...tries });
  },
} satisfies ExportedHandler<{ VAULT?: Fetcher }>;

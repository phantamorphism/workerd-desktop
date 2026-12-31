// Takes the native vault's place on Cloudflare: the same GET /v1/<name>, from a secret of this Worker.
export default {
  fetch(req, env) {
    const { pathname } = new URL(req.url);
    return pathname === "/v1/signing-key" ? new Response(env.SIGNING_KEY) : new Response("not found", { status: 404 });
  },
} satisfies ExportedHandler<{ SIGNING_KEY: string }>;

/**
 * Sends a body to the host, all of it or nothing. A stream that breaks off looks to the host like one that's over. So
 * what comes last here is a word that only this call knows, and without it the host takes nothing in.
 */
export async function send(host, url, body) {
  const end = crypto.randomUUID(), from = new Response(body ?? "").body?.getReader(), { readable, writable } = new IdentityTransformStream(), to = writable.getWriter();
  let broke = null;
  const next = () => from.read().catch((e) => { broke = { e }; throw e; });
  (async () => {
    for (let part; from && !(part = await next()).done;) await to.write(part.value);
    await to.write(new TextEncoder().encode(end));
    await to.close();
  })().catch((e) => to.abort(e)).catch(() => {});
  try {
    const r = await host.fetch(url, { method: "PUT", body: readable, headers: { "cell-end": end } });
    // What broke the stream says more than what the host saw of it.
    if (broke && !r.ok) { await r.body?.cancel(); throw broke.e; }
    return r;
  } catch (e) { throw broke ? broke.e : e; } finally { from?.cancel().catch(() => {}); }
}

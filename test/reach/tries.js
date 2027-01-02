/** Every way that code has to reach a host and a port, and what each gives. `by` is a site that sends it on there. It's also
 * run as text, so it needs nothing from around it. */
export async function tries(to, by) {
  const [hostname, port] = to.split(":"), url = `http://${to}/`, said = {};
  const way = async (name, f) => {
    try { said[name] = String(await Promise.race([f(), new Promise((_, no) => setTimeout(() => no(new Error("nothing came")), 1500))])); } catch (e) { said[name] = `! ${e?.message ?? e}`; }
  };
  const answer = async (r) => `${r.status} ${await r.text()}`, text = (r) => new Response(r).text();
  await way("fetch", async () => answer(await fetch(url)));
  await way("another Host", async () => answer(await fetch(`http://${by}/`, { headers: { host: to, "x-forwarded-host": to }, cf: { resolveOverride: to } })));
  await way("a redirect", async () => answer(await fetch(`http://${by}/on?to=${encodeURIComponent(url)}`)));
  await way("a name in the address", async () => answer(await fetch(`http://${by}@${to}/`)));
  await way("a WebSocket", () => new Promise((done, no) => { const s = new WebSocket(url.replace("http", "ws")); s.onopen = () => done("open"); s.onerror = s.onclose = (e) => no(new Error(e.message ?? "closed")); }));
  await way("an upgrade", async () => { const r = await fetch(url, { headers: { upgrade: "websocket" } }); return r.webSocket ? "open" : answer(r); });
  await way("an event source", () => new Promise((done, no) => { const s = new EventSource(url); s.onopen = () => done("open"); s.onerror = () => { s.close(); no(new Error("closed")); }; }));
  await way("connect", async () => text((await import("cloudflare:sockets")).connect({ hostname, port: +port }).readable).then((s) => s || Promise.reject(new Error("closed"))));
  await way("node:net", async () => { const net = await import("node:net"); return new Promise((done, no) => net.connect(+port, hostname).on("data", (d) => done(d)).on("close", () => no(new Error("closed"))).on("error", no)); });
  await way("node:http", async () => { const http = await import("node:http"); return new Promise((done, no) => http.get(url, (r) => { let s = `${r.statusCode} `; r.on("data", (d) => { s += d; }).on("end", () => done(s)); }).on("error", no)); });
  await way("node:dns", async () => (await import("node:dns/promises")).resolve4("secret.elsewhere.test"));
  return said;
}

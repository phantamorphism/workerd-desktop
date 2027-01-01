/** Every way that code has to have a name looked up. Each asks for one of its own, below `from`. It's also run as text, so
 * it needs nothing from around it. */
export async function asks(from) {
  const said = {}, way = async (name, f) => {
    try { said[name] = String(await Promise.race([f(`${name}.${from}`), new Promise((_, no) => setTimeout(() => no(new Error("nothing came")), 3000))])); } catch (e) { said[name] = `! ${e?.message ?? e}`; }
  };
  await way("http", (to) => fetch(`http://${to}/`));
  await way("https", (to) => fetch(`https://${to}/`));
  await way("upgrade", (to) => fetch(`http://${to}/`, { headers: { upgrade: "websocket" } }));
  await way("socket", (to) => new Promise((done, no) => { const s = new WebSocket(`ws://${to}/`); s.onopen = () => done("open"); s.onerror = (e) => no(new Error(e.message)); }));
  await way("events", (to) => new Promise((done, no) => { const s = new EventSource(`http://${to}/`); s.onopen = () => done("open"); s.onerror = () => { s.close(); no(new Error("closed")); }; }));
  await way("connect", async (to) => (await import("cloudflare:sockets")).connect({ hostname: to, port: 80 }).opened);
  await way("net", async (to) => { const net = await import("node:net"); return new Promise((done, no) => net.connect(80, to).on("connect", () => done("open")).on("error", no).on("close", () => no(new Error("closed")))); });
  await way("get", async (to) => { const http = await import("node:http"); return new Promise((done, no) => http.get(`http://${to}/`, done).on("error", no)); });
  await way("resolve", async (to) => (await import("node:dns/promises")).resolve4(to));
  await way("lookup", async (to) => { const dns = await import("node:dns"); return new Promise((done, no) => dns.lookup(to, (e, at) => (e ? no(e) : done(at)))); });
  return said;
}

// Everything that one worker sends out goes through here, when app.json gives it a list of sites, or a secret or an
// account that it doesn't see the key of. Each step of a redirect comes by on its own.
const SITES = "SITES", KEYS = "KEYS", LINKS = "LINKS";

const fits = (url, { s, h, p }) =>
  url.protocol === s && url.port === p && (h[0] === "." ? url.hostname.endsWith(h) : url.hostname === h);

/** How often each thing was refused. One that's asked for again and again gets a line at 1, 10, 100 and so on. */
const refused = new Map();
function note(what, says) {
  const times = (refused.get(what) ?? 0) + 1;
  if (refused.size < 1000 || refused.has(what)) refused.set(what, times);
  if (/^10*$/.test(times)) console.warn(`${says}${times > 1 ? `. That was ${times} times now` : ""}`);
}
function refuse(url) {
  const site = `${url.protocol === "https:" ? "" : "http://"}${url.host}`;
  note(site, `refused ${site}, which isn't in the list of sites`);
  return new Response(`Cell refused this: ${site} isn't in this worker's list of sites.\n`, { status: 403, headers: { "cell-refused": site } });
}

/** A header with the secrets in it. Basic is a name and a password in base64. */
function filled(value, keys) {
  const put = (text) => keys.reduce((t, k) => t.replaceAll(k.stand, () => k.is), text);
  const basic = /^(basic\s+)([\w+/=]+)$/i.exec(value);
  if (!basic) return put(value);
  try {
    const was = atob(basic[2]), now = put(was);
    return was === now ? value : basic[1] + btoa(now);
  } catch { return value; }
}

/** The key of an account that someone linked with Cell, or why this app doesn't get it. */
async function linked(link, env) {
  const r = await env.HOST.fetch(`http://host/connection/${link.id}`, { headers: { "cell-asks": env.ASKS } });
  return r.ok ? { is: (await r.json()).key } : { why: await r.text() };
}

export default {
  // Only for a worker with a list. What it opens names an address, and no site that could be looked up there.
  connect(socket) {
    console.warn("refused a raw connection, because this worker has a list of sites");
    return socket.close();
  },
  async fetch(req, env) {
    let url = new URL(req.url);
    if (env[SITES] && !env[SITES].some((site) => fits(url, site))) return refuse(url);
    const keys = env[KEYS].filter((k) => env[`IS_${k.name}`] && k.sites.some((site) => fits(url, site)))
      .map((k) => ({ is: env[`IS_${k.name}`], stand: env[`STAND_${k.name}`] }));
    for (const link of env[LINKS] ?? []) {
      const stand = env[`LINK_${link.id}`], marked = [{ stand, is: "" }];
      // A request that doesn't use the account goes out as from anyone.
      if (!link.sites.some((site) => fits(url, site)) || !(url.href.includes(stand) || [...req.headers].some(([, value]) => filled(value, marked) !== value))) continue;
      const { is, why } = await linked(link, env);
      if (!is) {
        note(`@${link.id}`, `asked ${link.name} for something with an account that it doesn't get. ${why}`.replace(/\.$/, ""));
        return new Response(`Cell refused this: ${why}\n`, { status: 401, headers: { "cell-refused": link.id } });
      }
      keys.push({ is, stand });
    }
    if (!keys.length) return env.NET.fetch(req);
    const href = keys.reduce((t, k) => t.replaceAll(k.stand, () => encodeURIComponent(k.is)), url.href);
    const out = new Request(href, req);
    for (const [name, value] of req.headers) {
      const now = filled(value, keys);
      if (now !== value) out.headers.set(name, now);
    }
    const res = await env.NET.fetch(out);
    // A site may send someone on with the secret in the address. The worker isn't to see it there, and the next site
    // isn't to get it.
    const hidden = (text) => keys.reduce((t, k) => t.replaceAll(k.is, () => k.stand).replaceAll(encodeURIComponent(k.is), () => k.stand), text);
    const told = [...res.headers].filter(([, value]) => hidden(value) !== value);
    if (!told.length || res.webSocket) return res;
    const shown = new Response(res.body, res);
    for (const [name, value] of told) shown.headers.set(name, hidden(value));
    return shown;
  },
};

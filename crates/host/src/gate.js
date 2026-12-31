// The one worker on the app's port, unless app.json says "access": "local". Nothing gets past it
// without this launch's session. The host trades TOKEN for the session once, straight after start,
// so reading workerd's environment later gives nothing that works.
let session;

const same = (a, b) => {
  const enc = new TextEncoder(), x = enc.encode(a ?? ""), y = enc.encode(b ?? "");
  return y.byteLength > 0 && x.byteLength === y.byteLength && crypto.subtle.timingSafeEqual(x, y);
};
const refuse = () => new Response("This address only answers the app's own windows.", { status: 403 });

export default {
  async fetch(req, env) {
    const url = new URL(req.url);
    if (url.pathname === "/.host/session") {
      if (session || !same(url.searchParams.get("token"), env.TOKEN)) return refuse();
      session = (crypto.randomUUID() + crypto.randomUUID()).replaceAll("-", "");
      return new Response(session);
    }
    if (url.pathname === "/.host/open") {
      if (!same(url.searchParams.get("session"), session)) return refuse();
      const to = url.searchParams.get("to") ?? "/";
      return new Response(null, {
        status: 303,
        headers: {
          location: /^\/(?![/\\])/.test(to) ? to : "/",
          "set-cookie": `host-session=${session}; Path=/; HttpOnly; SameSite=Strict`,
          "referrer-policy": "no-referrer",
          "cache-control": "no-store",
        },
      });
    }
    const cookies = req.headers.get("cookie") ?? "";
    if (!same(/(?:^|;\s*)host-session=([^;]+)/.exec(cookies)?.[1], session)) return refuse();
    // The app never sees the session.
    const inner = new Request(req);
    const rest = cookies.split(/;\s*/).filter((c) => !c.startsWith("host-session=")).join("; ");
    if (rest) inner.headers.set("cookie", rest);
    else inner.headers.delete("cookie");
    return env.APP.fetch(inner);
  },
};

// The one worker on the app's port. Nothing gets past it without this launch's session, unless
// app.json says "access": "local", and then only the app's entry worker answers without one.
// The host trades TOKEN for the session once, straight after start, so reading workerd's
// environment later gives nothing that works.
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
    // A call from another app, which the host has checked and passes on.
    const call = /^\/\.host\/call\/([^/]+)(\/.*)$/.exec(url.pathname);
    if (call) {
      const to = same(req.headers.get("host-session"), session) ? env[`call/${call[1]}`] : null;
      if (!to) return refuse();
      const inner = new Request(`http://${call[1]}${call[2]}${url.search}`, req);
      inner.headers.delete("host-session");
      return to.fetch(inner);
    }
    // The host says that it's time for one of a worker's schedules.
    if (url.pathname === "/.host/scheduled") {
      if (!same(req.headers.get("host-session"), session)) return refuse();
      const [worker, cron, time] = ["worker", "cron", "time"].map((n) => url.searchParams.get(n));
      try {
        return Response.json(await env[`on/${worker}`].scheduled({ scheduledTime: new Date(+time), cron }));
      } catch (e) {
        console.error(e);
        return Response.json({ outcome: "exception" });
      }
    }
    // The host looks after the queues.
    if (url.pathname.startsWith("/.host/queues/")) {
      if (!same(req.headers.get("host-session"), session)) return refuse();
      return env.QUEUES.fetch(new Request(`http://queues${url.pathname.slice(13)}${url.search}`, { method: req.method, body: req.body }));
    }
    const cookies = req.headers.get("cookie") ?? "";
    if (!env.OPEN && !same(/(?:^|;\s*)host-session=([^;]+)/.exec(cookies)?.[1], session)) return refuse();
    // The app never sees the session.
    const inner = new Request(req);
    const rest = cookies.split(/;\s*/).filter((c) => !c.startsWith("host-session=")).join("; ");
    if (rest) inner.headers.set("cookie", rest);
    else inner.headers.delete("cookie");
    return env.APP.fetch(inner);
  },
};

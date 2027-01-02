// The one worker on the app's port. Nothing gets past it without this launch's session, unless
// app.json says "access": "local" or names a "public" folder, and then only the app's entry worker answers without one.
// The host trades TOKEN for the session once, straight after start, so reading workerd's
// environment later gives nothing that works.
let session;

const same = (a, b) => {
  const enc = new TextEncoder(), x = enc.encode(a ?? ""), y = enc.encode(b ?? "");
  return y.byteLength > 0 && x.byteLength === y.byteLength && crypto.subtle.timingSafeEqual(x, y);
};
const refuse = () => new Response("This address only answers the app's own windows.", { status: 403 });
// Only to read, and a live connection starts as a GET too. An app may decode a path before it looks at it, so one
// that could then lead out of its folder doesn't count as in it.
const isPublic = (req, { pathname }, folders = []) =>
  ["GET", "HEAD"].includes(req.method) && !req.headers.has("upgrade") &&
  !/\/\/|%(?:00|25|2f|5c)/i.test(pathname) && folders.some((folder) => pathname.startsWith(folder));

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
      inner.headers.delete("cell-caller");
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
    // Someone pressed something of the app's that isn't on one of its pages.
    if (url.pathname === "/.host/pressed") {
      if (!same(req.headers.get("host-session"), session)) return refuse();
      try {
        await env.PRESSED.pressed(await req.json());
        return Response.json(null);
      } catch (e) {
        const none = /does not implement the method "pressed"/.test(e?.message);
        return Response.json(none ? "it has no pressed(), so nothing came of it" : String(e?.stack ?? e));
      }
    }
    // The host looks after the queues.
    if (url.pathname.startsWith("/.host/queues/")) {
      if (!same(req.headers.get("host-session"), session)) return refuse();
      return env.QUEUES.fetch(new Request(`http://queues${url.pathname.slice(13)}${url.search}`, { method: req.method, body: req.body }));
    }
    // Someone outside, whom Cell's door has checked and names here. Nobody else can name themselves.
    if (req.headers.has("cell-caller") && same(req.headers.get("host-session"), session)) {
      const inner = new Request(req.url.replace(/^http:/, "https:"), req);
      inner.headers.delete("host-session");
      return env.APP.fetch(inner);
    }
    // The host asks what the app is in the middle of, before it stops it.
    if (url.pathname === "/.host/busy") {
      if (!same(req.headers.get("host-session"), session)) return refuse();
      return env.BUSY.fetch(`http://busy/${url.search}`);
    }
    const cookies = req.headers.get("cookie") ?? "";
    const [ours, rest] = [[], []];
    for (const c of cookies.split(/;\s*/)) (c.startsWith("host-session=") ? ours : rest).push(c);
    // Another app's page can set a cookie of this name for every app in the browser. That gets nobody in, and it
    // mustn't keep anyone out, so any of them may be the right one.
    const known = env.OPEN || ours.some((c) => same(c.slice("host-session=".length), session));
    if (!known && !isPublic(req, url, env.PUBLIC)) return refuse();
    // The app never sees the session, and only the host says who calls. Without a session, it also gets the
    // address as it was read here, so that both mean the same folder.
    const inner = known ? new Request(req) : new Request(url, req);
    if (rest.join("")) inner.headers.set("cookie", rest.join("; "));
    else inner.headers.delete("cookie");
    for (const name of ["host-session", "cell-caller", "x-called-by"]) inner.headers.delete(name);
    const answer = await env.APP.fetch(inner);
    if (known) return answer;
    // Another site can send someone here. Opened as a page, this gets an origin of its own and runs nothing, so it
    // can't act as the app. A picture or a script that a page asks for isn't touched by that.
    const shown = new Response(answer.body, answer);
    shown.headers.append("content-security-policy", "sandbox");
    shown.headers.set("x-content-type-options", "nosniff");
    return shown;
  },
};

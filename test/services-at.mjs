// Stands in for GitHub and Cloudflare: who a key is of, signing in with a code, repositories, and a page that says what it got.
import { execFileSync, spawn } from "node:child_process";
import { createServer } from "node:http";
import { join } from "node:path";

const listen = (answer) => new Promise((done) => { const s = createServer(answer).listen(0, "127.0.0.1", () => done(s)); });

/** `folder` has the bare repositories, which need a key. */
export async function services(folder) {
  const it = {
    /** The keys that are good, and whose they are. */
    hubKeys: { "hub-key-1": "octocat", "hub-key-2": "octocat", "hub-key-3": "someone-else" },
    cloudKeys: { "cf-key-1": ["Example Ltd", "Home"], "cf-key-narrow": null },
    /** What came in, and what the next look at a sign-in gets. */
    got: [], codes: [], answer: "authorization_pending", down: false,
    stop: () => servers.forEach((s) => { s.closeAllConnections(); s.close(); }),
  };
  const say = (r, status, what, headers = {}) => { r.writeHead(status, { "content-type": "application/json", ...headers }); r.end(typeof what === "string" ? what : JSON.stringify(what)); };
  const key = (q) => { const a = q.headers.authorization ?? ""; return /^basic /i.test(a) ? atob(a.slice(6)).split(":")[1] : a.replace(/^(bearer|token) /i, ""); };
  const note = (q, body) => it.got.push({ path: q.url, auth: q.headers.authorization ?? null, body });
  const read = async (q) => { const all = []; for await (const c of q) all.push(c); return Buffer.concat(all); };
  const servers = await Promise.all([
    listen(async (q, r) => {
      const body = await read(q), { pathname, searchParams } = new URL(q.url, "http://x"), who = it.hubKeys[key(q)];
      if (it.down) return say(r, 502, "no");
      if (pathname.startsWith("/someone/")) return repository(q, r, body, who);
      note(q, body.toString());
      if (pathname === "/on") return say(r, 302, "", { location: searchParams.get("to") });
      if (pathname === "/user") return who ? say(r, 200, { login: who }, { "github-authentication-token-expiration": "2031-03-01 10:00:00 UTC" }) : say(r, 401, { message: "Bad credentials" });
      if (pathname === "/login/device/code") {
        const form = new URLSearchParams(body.toString());
        if (form.get("client_id") !== "test-app") return say(r, 200, { error: "device_flow_disabled", error_description: "Device flow is not on" });
        it.codes.push(form.get("scope"));
        return say(r, 200, { device_code: `device-${it.codes.length}`, user_code: `ABCD-000${it.codes.length}`, verification_uri: it.page ?? `${it.hub}/login/device`, expires_in: 900, interval: 1 });
      }
      if (pathname === "/login/oauth/access_token") return say(r, 200, it.answer.startsWith("hub-key") ? { access_token: it.answer, token_type: "bearer", scope: "repo" } : { error: it.answer });
      say(r, 200, "hub", { "x-was": "here" });
    }),
    listen(async (q, r) => {
      note(q, (await read(q)).toString());
      const has = key(q) in it.cloudKeys, names = it.cloudKeys[key(q)], { pathname } = new URL(q.url, "http://x");
      if (pathname === "/client/v4/user/tokens/verify") return has ? say(r, 200, { success: true, result: { id: "0123456789abcdef", status: "active" } }) : say(r, 401, { success: false, errors: [{ code: 1000, message: "Invalid API Token" }] });
      if (pathname === "/client/v4/accounts") return names ? say(r, 200, { success: true, result: names.map((name) => ({ name })) }) : say(r, has ? 200 : 403, { success: has, result: [] });
      say(r, 200, "cloud");
    }),
    listen(async (q, r) => { note(q, (await read(q)).toString()); say(r, 200, "elsewhere"); }),
  ]);
  [it.hub, it.cloud, it.elsewhere] = servers.map((s) => `http://localhost:${s.address().port}`);
  /** What has Cell go to these. Only a build for tests listens to it. */
  it.env = { CELL_TEST_GITHUB: it.hub, CELL_TEST_CLOUDFLARE: it.cloud };
  const backend = join(execFileSync("git", ["--exec-path"], { encoding: "utf8" }).trim(), "git-http-backend");
  /** Git's own server, for whoever has a good key. */
  function repository(q, r, body, who) {
    it.got.push({ git: q.url, auth: q.headers.authorization ?? null });
    if (!who) return say(r, 401, "", { "www-authenticate": 'Basic realm="GitHub"' });
    const { pathname, search } = new URL(q.url, "http://x");
    const p = spawn(backend, { env: { PATH: process.env.PATH, GIT_PROJECT_ROOT: folder, GIT_HTTP_EXPORT_ALL: "1", GIT_CONFIG_NOSYSTEM: "1", REMOTE_USER: who, REQUEST_METHOD: q.method, PATH_INFO: pathname.replace("/someone", ""), QUERY_STRING: search.slice(1), CONTENT_TYPE: q.headers["content-type"] ?? "", CONTENT_LENGTH: String(body.length), HTTP_CONTENT_ENCODING: q.headers["content-encoding"] ?? "", GIT_PROTOCOL: q.headers["git-protocol"] ?? "" } });
    const out = [];
    p.stdout.on("data", (d) => out.push(d)).on("end", () => {
      const all = Buffer.concat(out), end = all.indexOf("\r\n\r\n");
      const head = Object.fromEntries(all.subarray(0, end).toString().split("\r\n").map((l) => l.split(/: (.*)/s).slice(0, 2)));
      r.writeHead(+(head.Status ?? "200").split(" ")[0], head);
      r.end(all.subarray(end + 4));
    });
    p.stdin.on("error", () => {}); // Git may be done before it has read everything.
    p.stdin.end(body);
  }
  return it;
}

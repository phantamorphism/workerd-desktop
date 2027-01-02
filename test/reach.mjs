// What an app may reach: a list of sites, a secret that only one site gets, another app, and one address in the house.
import { createHash } from "node:crypto";
import { chmodSync, cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { createServer as tcp } from "node:net";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { cell, check, finish, temp, until, workerd } from "./lib.mjs";

// No site on the internet is needed: these stand in for them. What "internet" means is changed in the config that workerd
// gets, and nowhere else, so that they can be on this computer.
const around = join(temp, "workerd");
writeFileSync(around, `#!/bin/sh
for a; do
  case "$a" in */workerd.capnp) to="\${a%workerd.capnp}test.capnp"; /usr/bin/env sed 's/"internet", network = (allow = \\["public"/&, "private"/' "$a" > "$to"; a=$to;; esac
  set -- "$@" "$a"; shift
done
exec ${workerd} "$@"
`);
chmodSync(around, 0o755);

let raw = 0;
const got = [], open = (q, s) => s.write(`HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\nconnection: Upgrade\r\nsec-websocket-accept: ${createHash("sha1").update(`${q.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64")}\r\n\r\n\x81\x05hello`, "latin1");
const site = (port, answer) => new Promise((done) => {
  const s = createServer((q, r) => {
    let body = "";
    q.on("data", (d) => { body += d; }).on("end", () => { got.push({ port, url: q.url, host: q.headers.host, auth: q.headers.authorization ?? null, body }); answer(q, r); });
    q.on("close", () => r.writableFinished || got.push({ port, left: q.url }));
  }).on("upgrade", (q, s) => { s.on("error", () => {}); got.push({ port, ws: q.url, auth: q.headers.authorization ?? null, host: q.headers.host }); open(q, s); }).listen(port, "127.0.0.1", () => done(s));
});
const servers = await Promise.all([
  site(8801, (q, r) => {
    const { pathname, searchParams } = new URL(q.url, "http://x");
    if (pathname === "/slow") return;
    if (pathname === "/on") { r.writeHead(302, { location: searchParams.get("to") + (searchParams.has("key") ? `?key=${encodeURIComponent(searchParams.get("key"))}` : "") }); return r.end(); }
    r.end("one");
  }),
  site(8802, (q, r) => r.end("two")),
  site(8803, (q, r) => { const own = /^(localhost|127\.0\.0\.1):8803$/.test(q.headers.host); r.statusCode = own ? 200 : 403; r.end(own ? "here" : "not my name"); }),
  site(8804, (q, r) => r.end("moved")),
  new Promise((done) => { const s = tcp((c) => { raw++; c.end("raw"); }).listen(8805, "127.0.0.1", () => done(s)); }),
]);

const R = "dev.example.reach", N = "dev.example.news", dir = join(temp, "reach"), news = join(temp, "news");
cpSync("test/reach", dir, { recursive: true }); cpSync("test/reach-news", news, { recursive: true });
const one = cell("one", { CELL_WORKERD: around }), SECRET = "s3cret/+ with=odd&bits", OTHER = "signs-with-this";
const change = (f) => { const file = join(dir, "app.json"), a = JSON.parse(readFileSync(file)); f(a); writeFileSync(file, JSON.stringify(a)); };
let app, p;
const send = async (worker, args) => { got.length = 0; return app(`/${worker}?${new URLSearchParams(args)}`); };
const last = () => got.at(-1);
const log = async (id = R) => (await one.ask("logs", { id })).map((l) => l.text).join("\n");

try {
  await one.start();
  for (const d of [dir, news]) {
    const id = await one.ask("add", { dir: d });
    if (d === dir) for (const [name, value] of [["KEY", SECRET], ["OTHER", OTHER]]) await one.ask("set_secret", { id, name, value });
    const r = await one.ask("start", { id }); if (r?.error) throw new Error(r.error);
  }
  app = await one.app(R);

  console.log("# A list of sites");
  let r = await send("listed", { url: "http://localhost:8801/a?b=1" });
  check("a site in the list answers", r.status === 200 && r.text === "one" && r.at === "http://localhost:8801/a?b=1" && last().url === "/a?b=1", JSON.stringify(r));
  r = await send("listed", { url: "http://localhost:8802/" });
  check("another port is another site, and the worker is told", r.status === 403 && r.refused === "http://localhost:8802" && /isn't in this worker's list/.test(r.text) && !got.length, JSON.stringify(r));
  for (const url of ["http://127.0.0.1:8801/", "https://localhost:8801/", "http://localhost/", "http://localhost.:8801/", "http://localhost:8801@127.0.0.1:8802/", "https://sites.test/", "https://badsites.test/"]) r = { ...r, [url]: (await send("listed", { url })).status === 403 && !got.length };
  check("nothing that only looks like it gets through", Object.entries(r).every(([k, v]) => !k.includes("://") || v), JSON.stringify(r));
  check("what's below a name with a star does", (await send("listed", { url: "https://a.sites.test/" })).status !== 403);
  r = await send("listed", { url: "http://localhost:8801/on?to=http://localhost:8802/" });
  check("a site in it can't send the worker on to another", r.status === 403 && got.length === 1, JSON.stringify(r));
  r = await send("listed", { url: "http://localhost:8801/on?to=/b" });
  check("but it can to itself", r.text === "one" && last().url === "/b");
  r = await send("listed", { url: "http://localhost:8801/", ws: 1 });
  check("a WebSocket works", r.status === 101 && r.text === "hello", JSON.stringify(r));
  check("a raw connection doesn't", !(await (await fetchText("listed", { tcp: "localhost:8805" })).includes("raw")));

  // By the worker itself and by code that it loads, with a list and with nothing at all.
  const by = "localhost:8801", ways = async (worker, how, to) => { raw = 0; return send(worker, { [how]: to, by }); };
  const passed = (said) => Object.entries(said).filter(([name, s]) => name !== "env" && name !== "another Host" && !/^(!|403 Cell refused)/.test(s)).map(([name, s]) => `${name}: ${s}`);
  for (const how of ["tries", "loads"]) {
    const who = how === "tries" ? "the worker" : "code that it loads";
    r = await ways("listed", how, "localhost:8801");
    check(`${who} reaches a site in the list`, ["fetch", "a WebSocket", "an upgrade", "node:http"].every((w) => /^(200 one|open)/.test(r[w])), JSON.stringify(r));
    for (const to of ["localhost:8802", "localhost:8805"]) {
      r = await ways("listed", how, to);
      check(`${who} finds no way to ${to}, which isn't in it`, !passed(r).length && Object.keys(r).length >= 11 && got.every((g) => g.port === 8801 && g.host === by) && !raw, `${passed(r).join()} ${JSON.stringify(got)} ${raw}\n${JSON.stringify(r)}`);
    }
    r = await ways("nothing", how, "localhost:8801");
    check(`with "none", ${who} finds no way to anything`, Object.entries(r).every(([name, s]) => name === "env" || s.startsWith("!")) && !got.length && !raw, JSON.stringify(r));
  }
  check("it starts with nothing of the app's", JSON.stringify((await ways("listed", "loads", "localhost:8802")).env) === "[]");
  r = await ways("keyed", "loads", "localhost:8805");
  check("without a list it can do what the worker can", r.connect === "raw" && raw > 0, JSON.stringify(r));

  r = await send("listed", { url: "http://localhost:8801/slow", ms: 300 });
  check("giving up reaches the site", /TimeoutError/.test(r.error) && await until(() => got.some((g) => g.left === "/slow"), 30), JSON.stringify(r));
  const refusals = (await log()).split("\n").filter((l) => l.includes("refused http://localhost:8802"));
  check("the log has a line for it, and another at the tenth time", refusals.length === 2 && refusals[1].includes("10 times"), refusals.join(" | "));

  console.log("# A secret for one site");
  const seen = await app("/keyed?env");
  check("the worker sees something else in its place", /^key_KEY_[0-9a-f]{16}$/.test(seen.KEY) && seen.UNSET === null, JSON.stringify(seen));
  r = await send("keyed", { url: "http://localhost:8801/", auth: "Bearer KEY" });
  check("its site gets it in a header", last().auth === `Bearer ${SECRET}`, last().auth);
  await send("keyed", { url: "http://localhost:8801/", basic: "me:KEY" });
  check("also in a name and password", last().auth === `Basic ${Buffer.from(`me:${SECRET}`).toString("base64")}`);
  r = await send("keyed", { url: "http://localhost:8801/q?key=KEY" });
  check("and in the address, which the worker doesn't see", new URL(last().url, "http://x").searchParams.get("key") === SECRET && r.at.includes(seen.KEY), `${last().url} ${r.at}`);
  await send("keyed", { url: "http://localhost:8801/", ws: 1, auth: "KEY" });
  check("a worker that can reach any site still does", (await send("keyed", { url: "http://localhost:8802/", auth: "Bearer KEY" })).text === "two" && last().auth === `Bearer ${seen.KEY}`, last().auth);
  r = await send("keyed", { url: "http://localhost:8801/on?to=http://localhost:8802/&key=KEY" });
  check("its own site can't pass it on", r.text === "two" && !JSON.stringify(got.at(-1)).includes("s3cret") && got.length === 2, JSON.stringify(got));
  r = await send("keyed", { url: "http://localhost:8801/on?to=http://localhost:8802/&key=KEY", manual: 1 });
  check("nor show it to the worker", r.status === 302 && r.location.includes(seen.KEY) && !r.location.includes("s3cret"), r.location);
  await send("keyed", { url: "http://localhost:8801/", body: "KEY" });
  check("a body goes as it is", last().body === seen.KEY);
  check("raw connections still work without a list", (await fetchText("keyed", { tcp: "localhost:8805" })).includes("raw"));
  check("one that signs sees its own, and reaches only that site", (await app("/signs?env")).OTHER === OTHER && (await send("signs", { url: "http://localhost:8802/" })).status === 403);
  const old = seen.KEY;
  await one.ask("restart", { id: R }); app = await one.app(R);
  check("it's another one after each start", (await app("/keyed?env")).KEY !== old);
  check("the log never has the secret", !(await log()).includes("s3cret"));

  console.log("# One app asks another");
  r = await send("keyed", { to: "NEWS", url: "http://content/items?q=a%20b", body: "hi" });
  check("it gets an answer, and the other app knows who asks", r.text === `${R} POST /items?q=a%20b hi`, JSON.stringify(r));
  r = await send("keyed", { to: "HIDDEN", url: "http://own/" });
  check("what is only for extensions isn't there", r.status === 403 && /doesn't offer own to other apps/.test(r.text), JSON.stringify(r));
  await one.ask("let_ask", { id: R, what: `${N}/content`, on: false });
  r = await send("keyed", { to: "NEWS", url: "http://content/" });
  check("switched off, it stops at once", r.status === 403 && /switched off/.test(r.text), JSON.stringify(r));
  await one.ask("restart", { id: R }); app = await one.app(R);
  check("and after a restart", (await send("keyed", { to: "NEWS", url: "http://content/" })).status === 403);
  await one.ask("let_ask", { id: R, what: `${N}/content`, on: true });
  check("on again, it works", (await send("keyed", { to: "NEWS", url: "http://content/" })).status === 200);
  await one.ask("stop", { id: N });
  r = await send("keyed", { to: "NEWS", url: "http://content/" });
  check("while the other is off, it says so", r.status === 503 && /isn't running/.test(r.text));
  const began = one.ask("start", { id: N });
  await until(async () => (await one.status(N)) === "starting", 20);
  check("while it starts, it waits", (await send("keyed", { to: "NEWS", url: "http://content/" })).status === 200);
  await began;

  console.log("# One address");
  r = await send("keyed", { to: "HERE", url: "http://whatever/a?b" });
  check("whatever host it asks for, it gets that one", r.text === "here" && last().port === 8803 && last().url === "/a?b" && last().host === "localhost:8803", JSON.stringify(r));
  r = await send("keyed", { to: "HERE", url: "http://whatever/", ws: 1 });
  check("a WebSocket works there", r.status === 101 && last().ws === "/");
  check("one that isn't in the house is refused", /isn't on this computer/.test((await one.ask("move_address", { id: R, from: "http://localhost:8803", to: "http://example.com" })).error));
  const page = `http://localhost:${new URL(one.p.address).port}`;
  check("and so is Cell's own page", /Cell's own page/.test((await one.ask("move_address", { id: R, from: "http://localhost:8803", to: page })).error));
  change((a) => { a.workers.keyed.bindings.HERE.local = page; });
  r = await one.ask("restart", { id: R });
  check("also in app.json", /Cell's own page/.test(JSON.stringify(r)), JSON.stringify(r));
  change((a) => { a.workers.keyed.bindings.HERE.local = "http://localhost:8803"; });
  await one.ask("move_address", { id: R, from: "http://localhost:8803", to: "http://127.0.0.1:8804" });
  await one.ask("restart", { id: R }); app = await one.app(R);
  check("someone can give it another", (await send("keyed", { to: "HERE", url: "http://whatever/" })).text === "moved");

  console.log("# An app from before all this");
  await before();

  console.log("# What someone sees");
  await one.ask("forget", { id: R });
  p = await browse(one.p.address);
  await p.click("css:[aria-label='Add app']");
  await p.fill("dialog .pick input", dir); await p.click("css:dialog footer .ui-main");
  await p.sees("Add Reach?"); await p.picture("reach-add");
  check("adding it says who gets its secrets, whom it asks and where it goes", await p.sees("Add Reach?") && await p.run(() => {
    const t = document.querySelector("dialog").innerText;
    return [/KEY: only http:\/\/localhost:8801 gets it/, /OTHER: its code can read it.*could be handed it/,  /News, for content and own/, /http:\/\/localhost:8803, on this computer/].every((r) => r.test(t)) || t;
  }) === true, await p.run(() => document.querySelector("dialog").innerText));
  await p.picture("reach-add");
  await p.click("css:dialog footer .ui-main");
  await p.until("added", () => p.run(() => !document.querySelector("dialog")));
  const to = async (id, tab) => { await p.click(`css:#side [data-app="${id}"]`); await p.until("its page", () => p.run(() => !document.querySelector("#head"))); await p.tab(tab); };
  await to(R, "reach");
  check("its settings say all of it again, and whom each worker reaches", await p.sees("only http://localhost:8801 gets it") && await p.sees("Each of its workers") && await p.sees("Only http://localhost:8801 and *.sites.test"));
  await p.picture("reach-tab");
  await one.ask("start", { id: R });
  await p.click("News, for content");
  app = await one.app(R);
  check("a switch there stops what it asks", await until(async () => (await send("keyed", { to: "NEWS", url: "http://content/" })).status === 403));
  await to(N, "reach");
  check("the other app shows who asks it", await p.sees("Is asked by") && await p.sees("Reach, for content") && await p.run(() => !document.querySelector("[data-key^='reach/']").checked));
  await p.picture("reach-asked");
  await p.click("Reach, for content");
  check("with the same switch", await until(async () => (await send("keyed", { to: "NEWS", url: "http://content/" })).status === 200));
  await to(R, "reach");
  await p.fill("css:[data-key='reach/at/http://localhost:8803']".slice(4), "http://example.com"); await p.click("Save the address http://localhost:8803");
  check("an address outside of the house is explained", await p.sees("isn't on this computer or its network"));
  await p.fill("[data-key='reach/at/http://localhost:8803']", "http://localhost:8804"); await p.click("Save the address http://localhost:8803");
  check("another one is kept beside the app's own", await p.sees("In place of http://localhost:8803"));
  await p.picture("reach-address");

  // The same by hand, in the app's settings.
  await p.tab("workers");
  await p.choose("[data-key='keyed/network']", "sites");
  await p.fill("[data-key='keyed/sites']", "http://localhost:8801, api.example.com");
  await p.fill("[data-key='keyed/b/KEY/for']", "api.example.com");
  await p.fill("[data-key='keyed/b/UNSET/for']", "api.example.com");
  await p.picture("reach-edit");
  await p.click("Save and restart");
  await until(() => /api\.example\.com/.test(readFileSync(join(dir, "app.json"), "utf8")), 50);
  const now = JSON.parse(readFileSync(join(dir, "app.json"))).workers.keyed;
  check("sites and a secret's sites can be set by clicking", JSON.stringify(now.network) === '["http://localhost:8801","api.example.com"]' && JSON.stringify(now.bindings.KEY) === '{"secret":{"name":"KEY","for":["api.example.com"]}}', JSON.stringify(now));
} catch (e) {
  await p?.picture("failure").catch(() => {});
  check("the test ran to its end", false, `${e.stack}\n${await log().catch(() => "")}`);
}
await p?.leave();
if (one.p) await one.stop();
servers.forEach((s) => { s.closeAllConnections?.(); s.close(); });
finish();

/** An app with an app.json from before, in a list that a Cell from before wrote. It reaches what it did, and then it's given a
 * list. What "public" means is changed for this test, as above, and nothing else is: 8801 stands for a site there. */
async function before() {
  const B = "dev.example.before", at = join(temp, "before"), old = cell("old", { CELL_WORKERD: around }), file = join(at, "app.json");
  cpSync("test/before", at, { recursive: true });
  mkdirSync(old.data, { recursive: true });
  writeFileSync(join(old.data, "apps.json"), JSON.stringify([{ dir: at, id: B, name: "Before", on: false }], null, 2));
  const was = readFileSync(file, "utf8"), site = "http://localhost:8801/", elsewhere = "http://localhost:8802/";
  const ask = async () => { got.length = 0; return (await old.app(B))(`/?${new URLSearchParams([["to", site], ["to", elsewhere]])}`); };
  const same = { web: "200 one", public: "200 one", all: "200 one", none: "nothing" }, two = { ...same, web: "200 two", public: "200 two", all: "200 two" };
  const is = (r, count, one, other) => r.count === count && r.key === SECRET && JSON.stringify(r[site]) === JSON.stringify(one) && JSON.stringify(r[elsewhere]) === JSON.stringify(other) && got.every((g) => g.auth === SECRET);
  await old.start();
  try {
    await old.ask("set_secret", { id: B, name: "KEY", value: SECRET });
    let r = await old.ask("start", { id: B }); if (r?.error) throw new Error(r.error);
    r = await ask();
    check("each worker reaches what it did, and the key is its own", is(r, 1, same, two) && got.length === 6, JSON.stringify(r));
    check("nothing of this is in between", !/host\/out|STAND_IN/.test(await old.ask("generated", { id: B })));
    await old.stop(); await old.start();
    r = await ask();
    check("it starts again with Cell, with its data", is(r, 2, same, two), JSON.stringify(r));
    check("and its app.json is as it was", readFileSync(file, "utf8") === was);

    // An update of the app that names its sites.
    const next = JSON.parse(was);
    next.workers.web.network = next.workers.public.network = ["http://localhost:8801"];
    writeFileSync(file, JSON.stringify(next));
    r = await old.ask("restart", { id: B }); if (r?.error) throw new Error(r.error);
    r = await ask();
    check("with a list it keeps its data and key, and loses only the other site", is(r, 3, same, { ...two, web: r[elsewhere].web, public: r[elsewhere].web }) && r[elsewhere].web.startsWith("403 Cell refused"), JSON.stringify(r));
    writeFileSync(file, was);
    await old.ask("restart", { id: B });
    r = await ask();
    check("and back again, it has all of it", is(r, 4, same, two), JSON.stringify(r));
  } finally { await old.stop(); }
}

async function fetchText(worker, args) {
  const url = await one.ask("window_url", { id: R, path: "/" });
  return fetch(`${new URL(url).origin}/${worker}?${new URLSearchParams(args)}`).then((r) => r.text());
}

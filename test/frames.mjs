// A page that shows another site's own frame, and links that lead to other sites: in Cell's window, in a window of its own, in an app that runs by itself and in
// a browser. Run it with test/ui.sh.
import { spawn } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join, resolve } from "node:path";
import { browse, launch, ownWindows, shot, windowNamed, x } from "./driver.mjs";
import { cell, check, coreTree, finish, sleep, temp, until } from "./lib.mjs";

const PORT = 9100 + Math.floor(Math.random() * 800), [GOOD, OTHER] = [PORT + 2, PORT + 3].map((p) => `http://127.0.0.1:${p}`);
// Two sites. Each says which of its frames ran, as a post there would.
const asked = [];
const sites = await Promise.all([GOOD, OTHER].map((at) => new Promise((done) => {
  const s = createServer((q, r) => {
    asked.push(at + q.url);
    if (q.url === "/on") { r.writeHead(302, { location: `${OTHER}/post` }); return r.end(); }
    r.writeHead(200, { "content-type": "text/html" }).end(`<body style="background:#def"><h2 style="margin:0">A post at ${at}</h2><a style="position:absolute;left:0;top:40px;width:190px;height:40px;background:#fc8" href="${OTHER}/plain">out</a><a style="position:absolute;left:200px;top:40px;width:190px;height:40px;background:#8fc" href="${OTHER}/blank" target="_blank">out, blank</a><script>parent.postMessage("ran ${at}${q.url}", "*")</script>`);
  }).listen(new URL(at).port, "127.0.0.1", () => done(s));
})));

// What opens a page in the browser of whoever sits here, which writes down what it got instead.
const bin = join(temp, "bin"), opened = join(temp, "opened");
mkdirSync(bin);
writeFileSync(join(bin, "xdg-open"), `#!/bin/sh\necho "$@" >> ${opened}\n`);
chmodSync(join(bin, "xdg-open"), 0o755);
process.env.PATH = `${bin}:${process.env.PATH}`;
const shown = () => (existsSync(opened) ? readFileSync(opened, "utf8").trim().split("\n") : []);
/** What a click at a place in a window opens, and nothing if that's nothing. */
const clicking = async (w, x0, y0) => { const before = shown().length; x("mousemove", "--window", w, String(x0), String(y0), "click", "1"); await until(() => shown().length > before, 15); await sleep(500); return shown().slice(before).join(); };

/** Each at its place in the page's top row. */
const link = (to, more = 'target="_blank"') => ["a", `href="${to}" ${more}`], press = (does) => ["button", `onclick="${does}"`];
const LINKS = [["plain", ...link(`${OTHER}/plain`, "")], ["blank", ...link(`${OTHER}/blank?a=1&b=$(id)#c`)], ["opens", ...press(`window.open('${OTHER}/opens')`)], ["many", ...press(`for (const n of [1, 2, 3]) window.open('${OTHER}/many' + n)`)], ["cell", ...link("http://cell.localhost:4400/")], ["app", ...link("http://a.b.feature.cell.localhost:4400/")], ["own", ...link("/own")]];
const at = (name) => [LINKS.findIndex(([n]) => n === name) * 62 + 30, 20];
/** What each of the links opens in a browser, with the page at that place in a window. */
const follow = async (w, left = 0, top = 0) => {
  const all = {};
  for (const [name] of LINKS) { const [x0, y0] = at(name); all[name] = (await clicking(w, left + x0, top + y0)).replace(OTHER, ""); }
  return JSON.stringify(all);
};
const FOLLOWED = JSON.stringify({ plain: "/plain", blank: "/blank?a=1&b=$(id)#c", opens: "/opens", many: "/many1", cell: "", app: "", own: "" });

const PAGE = `<!doctype html><title>Posts</title><body style="margin:0"><style>.at { position: absolute; top: 0; width: 60px; height: 40px; background: #fc8; border: 0; padding: 0 } iframe { border: 0 }</style>
${LINKS.map(([name, tag, more], n) => `<${tag} ${more} class="at" id="${name}" style="left: ${n * 62}px">${name}</${tag}>`).join("")}<div id="all" style="position:absolute;top:60px"></div><script>
  setTimeout(() => { open("${OTHER}/unasked"); document.querySelector("#blank").click(); }, 200);
  const born = Math.random(), got = new Set(), all = document.getElementById("all");
  addEventListener("message", (e) => got.add(e.data));
  const frame = (set) => { const f = document.createElement("iframe"); Object.assign(f, { width: 400, height: 90 }); set(f); all.append(f); };
  const says = (what) => "<script>parent.postMessage('ran " + what + "', '*')</scr" + "ipt>";
  for (const src of ["${GOOD}/post", "${OTHER}/post", "${GOOD}/on", "/own"]) frame((f) => { f.src = src; });
  frame((f) => { f.srcdoc = says("srcdoc"); });
  frame((f) => { f.sandbox = "allow-scripts"; f.srcdoc = says("sandboxed"); });
  frame((f) => { f.src = URL.createObjectURL(new Blob([says("blob")], { type: "text/html" })); });
  setInterval(async () => {
    const r = await fetch("/state", { method: "POST", body: JSON.stringify({ born, got: [...got].sort() }) }), { go } = await r.json();
    if (go) location.href = go;
  }, 100);
</script>`;
/** What runs wherever the page does: a page of the app's own, and those that the page wrote itself. */
const OWN = ["blob", "own", "sandboxed", "srcdoc"];
const dir = join(temp, "posts"), id = "dev.example.posts";
mkdirSync(dir);
const write = (more) => writeFileSync(join(dir, "app.json"), JSON.stringify({ id, name: "Posts", compatibilityDate: "2026-12-01", access: "local", port: PORT, workers: { web: { main: "web.js", network: "none" } }, windows: { main: { title: "Posts", width: 500, height: 800 } }, ...more }));
writeFileSync(join(dir, "web.js"), `let state = {}, go = null;
  export default { async fetch(req) {
    const { pathname } = new URL(req.url), page = (s) => new Response(s, { headers: { "content-type": "text/html" } });
    if (pathname === "/state") { if (req.method !== "POST") return Response.json(state); state = { ...await req.json(), at: Date.now() }; const now = go; go = null; return Response.json({ go: now }); }
    if (pathname === "/go") { go = await req.text(); state = {}; return new Response(); }
    if (pathname === "/own") return page("<script>parent.postMessage('ran own', '*')</script>");
    return page(${JSON.stringify(PAGE)});
  } };`);
const state = async () => { try { return await (await fetch(`http://127.0.0.1:${PORT}/state`)).json(); } catch { return {}; } };
/** What ran on the page after a while. */
const ran = async () => { await until(async () => (await state()).got?.length, 100); await sleep(1500); return ((await state()).got ?? []).map((g) => g.replace("ran ", "").replace(GOOD, "good").replace(OTHER, "other")); };

let p;
/** Has the page itself go somewhere, as a link on it would. */
const lead = (to) => fetch(`http://127.0.0.1:${PORT}/go`, { method: "POST", body: to });
try {
  const alone = async (test) => {
    const a = spawn("target/debug/shell", [dir], { env: { ...process.env, CELL_DATA: join(temp, "alone") }, stdio: ["ignore", "ignore", "pipe"] }), gone = new Promise((r) => a.on("exit", r));
    a.log = "";
    a.stderr.on("data", (d) => (a.log += d));
    await windowNamed("Posts");
    await test(a);
    a.kill();
    await gone;
  };
  write({});
  await alone(async (a) => {
    const r = await ran();
    check("a window shows no other site's frame unless its app names it", r.join() === OWN.join(), r.join());
    check("and says how to, where the app's log is", a.log.includes(`didn't show ${GOOD}. To show a site in a frame, add it to "frames"`), a.log);
    check("nothing was asked of that site", asked.length === 0, asked.join());
  });
  write({ frames: [GOOD] });
  await alone(async () => {
    const r = await ran();
    check("it shows the site that's named, and no other that this one leads to", r.join() === ["good/post", ...OWN].sort().join() && !asked.some((a) => a.startsWith(OTHER)), r.join());
    shot("frames-alone");
    const { born } = await state(), w = await windowNamed("Posts");
    const links = await follow(w);
    check("a link to another site opens in the browser, one for a click, and none of Cell's own", links === FOLLOWED, links);
    const inside = [await clicking(w, 100, 120), await clicking(w, 300, 120)].map((s) => s.replace(OTHER, "")).join();
    check("so does one in a frame", inside === "/plain,/blank", inside);
    check("the page stays as it was all the while, and so does the frame", (await state()).born === born && !asked.some((a) => a.startsWith(OTHER)), asked.join());
    await lead(`${OTHER}/post`);
    await sleep(1500);
    check("the page itself can't go to a site that isn't named", (await state()).born === born && !asked.some((a) => a.startsWith(OTHER)));
    await lead(`${GOOD}/page`);
    check("nor stay at one that is", await until(async () => { const now = (await state()).born; return now && now !== born; }) && asked.includes(`${GOOD}/page`));
    asked.length = 0;
  });

  // In Cell's own window.
  write({});
  const env = { CELL_DATA: join(temp, "cell") };
  p = await launch(resolve("target/debug/Cell"), [], env);
  await p.click("Add app"); await p.fill("dialog .pick input", dir); await p.click("Add"); await p.sees("Add Posts?");
  check("the question before an app is added says nothing of frames if it names none", !(await p.text()).includes("in frames in its windows"));
  await p.click("Add and start");
  await p.sees("1 running");
  let r = await ran();
  check("Cell's window shows no other site's frame either", r.join() === OWN.join(), r.join());
  await p.tab("windows");
  await p.fill("[data-key=frames]", `${GOOD}/post`);
  check("something that isn't a site is refused", await p.sees("isn't a site"), await p.text());
  await p.fill("[data-key=frames]", GOOD);
  await p.until("ready", () => p.run(() => document.querySelector(".save .ui-main")?.disabled === false));
  await p.picture("frames-setting");
  const pid = () => coreTree(env.CELL_DATA).find((t) => /workerd serve/.test(t.args))?.pid, was = pid();
  await p.click("Save and restart");
  await until(() => /"frames"/.test(readFileSync(join(dir, "app.json"), "utf8")));
  await p.click("Back to Posts");
  await p.sees("1 running");
  await until(() => pid() && pid() !== was);
  await until(async () => (await state()).born); // The page that was open asks the new worker.
  await lead("/");
  r = await ran();
  check("a site that's added counts in a window that was open all along", r.includes("good/post") && !r.some((g) => g.startsWith("other")), r.join());
  shot("frames-inside");
  const stage = await p.run(() => { const r = document.querySelector("#stage").getBoundingClientRect(); return [r.x, r.y]; }), links = await follow(await windowNamed("Cell"), ...stage.map(Math.ceil));
  check("links in it open in the browser", links === FOLLOWED, links);
  check("it all stops", await p.quit("Cell"));
  p = null;

  p = await launch(resolve("target/debug/Cell"), [], ownWindows(join(temp, "own")));
  await p.click("Add app"); await p.fill("dialog .pick input", dir); await p.click("Add");
  check("the question says which sites it shows", await p.sees(`Pages of ${GOOD}, in frames in its windows`));
  await p.picture("frames-add");
  await p.click("Add and start");
  await windowNamed("Posts");
  r = await ran();
  check("a window of its own shows the same", r.includes("good/post") && !r.some((g) => g.startsWith("other")), r.join());
  const own = await follow(await windowNamed("Posts"));
  check("and so do its links", own === FOLLOWED, own);
  check("nothing opened that nobody clicked", !shown().some((a) => a.includes("unasked")), shown().join());
  await p.quit("Cell");
  p = null;

  // A browser has no such list: there every site shows, as on any page.
  const s = cell("browser");
  await s.start(dir);
  p = await browse(s.p.address);
  r = await ran();
  check("in a browser, every site's frame shows", r.includes("good/post") && r.includes("other/post"), r.join());
  const tabs = (await p.tabs()).length;
  await p.inside(() => p.click("css:#blank"));
  check("and a link opens in a tab beside it", await p.until("a tab", async () => (await p.tabs()).length === tabs + 1));
  await s.stop();
} catch (e) {
  check("the test ran to its end", false, e.stack);
  await p?.picture("frames-end").catch(() => {});
}
await p?.leave?.();
sites.forEach((s) => { s.closeAllConnections(); s.close(); });
finish();

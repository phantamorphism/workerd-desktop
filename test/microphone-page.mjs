// The microphone for apps when Cell is in a browser, where nobody can be asked: it's in an app's settings. In Chrome, with its
// make-believe devices and no question of its own. test/microphone.mjs has Cell's window.
import { mkdirSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { cell, check, finish, temp } from "./lib.mjs";

// Another site. Its page tries as soon as it's there.
const TRIES = `<script>navigator.mediaDevices.getUserMedia({ audio: true }).then(() => parent.postMessage("audio", "*"), (e) => parent.postMessage(e.name, "*"))</script>`;
const site = await new Promise((done) => { const s = createServer((_, r) => r.writeHead(200, { "content-type": "text/html" }).end(TRIES)).listen(0, "127.0.0.1", () => done(s)); });
const app = (name) => {
  const dir = join(temp, name);
  mkdirSync(dir);
  writeFileSync(join(dir, "app.json"), JSON.stringify({ id: `dev.example.${name.toLowerCase()}`, name, compatibilityDate: "2026-12-01", workers: { web: { main: "web.js" } }, windows: { main: {} } }));
  // It says itself that everyone can have everything, which is no more than a wish.
  writeFileSync(join(dir, "web.js"), `export default { fetch: () => new Response("<!doctype html><h1>${name}</h1>", { headers: { "content-type": "text/html", "permissions-policy": "camera=*, microphone=*" } }) };`);
  return dir;
};

const c = cell("cell"), ids = ["Voice", "Other"].map((n) => `dev.example.${n.toLowerCase()}`);
let p;
/** What comes of it when the page that the browser is at asks. */
const listen = async (want = { audio: true }) => {
  await p.run((want) => { window.came = null; navigator.mediaDevices.getUserMedia(want).then((s) => { window.came = s.getTracks().map((t) => t.kind).join(); }, (e) => { window.came = e.name; }); }, want);
  await p.until("came", () => p.run(() => window.came));
  return p.run(() => window.came);
};
/** The same for a page of another site, in a frame that the app gives all it can. */
const framed = async () => {
  await p.run((src) => { window.said = null; addEventListener("message", (e) => { window.said = e.data; }, { once: true }); const f = document.createElement("iframe"); f.allow = "microphone *; camera *"; f.src = src; document.body.append(f); }, `http://127.0.0.1:${site.address().port}/`);
  await p.until("said", () => p.run(() => window.said));
  return p.run(() => window.said);
};
const show = async (name) => { await p.click(`css:#side [data-app="dev.example.${name.toLowerCase()}"]`); await p.until(name, () => p.inside(() => p.sees(name, 300)).catch(() => false)); };
const choose = async (what) => { await p.tab("reach"); await p.click(`css:#microphone [data-value=${what}]`); await p.until("kept", () => p.run((w) => document.querySelector(`#microphone [data-value=${w}] input`)?.checked, what)); };
const is = async (name, what, ok, got) => check(`${name}: ${what}`, ok(got), got);
const no = (x) => x === "NotAllowedError";

try {
  await c.start(app("Voice"), app("Other"));
  p = await browse(c.p.address, ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream"]);
  await p.sees("2 running");
  await show("Voice");
  await is("Voice", "nobody allowed it, so it gets nothing, whatever it says itself", no, await p.inside(() => listen()));
  await choose("yes");
  check("the settings say that Cell can't ask here", await p.sees("Here in a browser Cell can't tell"));
  await p.picture("microphone-page");
  await p.click("Back to Voice");
  await p.until("Voice", () => p.inside(() => p.sees("Voice", 300)).catch(() => false));
  await is("Voice", "allowed there, it listens", (x) => x === "audio", await p.inside(() => listen()));
  await is("Voice", "not the camera", no, await p.inside(() => listen({ video: true })));
  await is("Voice", "nor together with the microphone", (x) => !x.includes("video"), await p.inside(() => listen({ audio: true, video: true })));
  await is("Voice", "another site in its frame gets nothing", no, await p.inside(framed));
  await show("Other");
  await is("Other", "another app gets nothing either", no, await p.inside(() => listen()));

  // In a tab of its own, where the browser would ask by itself.
  const first = (await p.tabs())[0], tab = async (f) => {
    await p.click("Open in new tab");
    await p.until("a tab", async () => (await p.tabs()).length === 2);
    await p.to((await p.tabs()).find((t) => t !== first));
    await p.until("there", () => p.run(() => document.querySelector("h1")));
    const got = await f();
    await p.run(() => window.close());
    await p.to(first);
    return got;
  };
  await is("Other", "nor in a tab", no, await tab(listen));
  await show("Voice");
  await is("Voice", "in a tab it listens too", (x) => x === "audio", await tab(listen));

  // Someone changes it elsewhere while it shows, as in the window.
  await p.inside(() => p.run(() => { window.old = true; }));
  await c.ask("set_microphone", { id: ids[0], allow: false });
  check("taken away elsewhere, the page that shows loads again", await p.until("new", () => p.inside(() => p.run(() => document.querySelector("h1") && !window.old)).catch(() => false)));
  await is("Voice", "and gets no more", no, await p.inside(() => listen()));
  await c.ask("set_microphone", { id: ids[0] });
  check("with no answer it's as it was at first", (await c.ask("microphone", { id: ids[0] })) === null && (await c.ask("apps")).every((a) => a.microphone === undefined));
  check("an app that isn't here can't have one", "error" in (await c.ask("set_microphone", { id: "dev.example.none", allow: true })));
} catch (e) {
  await p?.picture("microphone-page-failure").catch(() => {});
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
}
await p?.leave();
await c.stop();
site.close();
finish();

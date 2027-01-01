// Code that an app loads while it runs: Cloudflare's calls, and how far that code gets.
import { readFileSync, readdirSync } from "node:fs";
import { createServer } from "node:http";
import { join } from "node:path";
import { isDeepStrictEqual } from "node:util";
import { check, finish, host, temp } from "./lib.mjs";

const L = "dev.example.loader", MODULES = ["cell:jobs", "workerd:unsafe", "workerd:debug-port", "cloudflare-internal:workers", "node-internal:internal_types"];
// Something else on this computer, as another app or a database would be.
const other = createServer((_, r) => r.end("something private")), port = await new Promise((r) => other.listen(0, "127.0.0.1", () => r(other.address().port)));
try {
  const state = join(temp, "state");
  let h = await host(state), r = await h.start("test/loader"), w = await h.window(L);
  check("an app that loads code starts", r.status?.state === "running", r.error);
  const got = await w.json("/calls"), right = JSON.parse(readFileSync("test/loader/expected.json"));
  const not = [...new Set([...Object.keys(right), ...Object.keys(got)])].filter((k) => !isDeepStrictEqual(got[k], right[k]));
  check("the calls do what they do on Cloudflare", not.length === 0, not.map((k) => `${k} is ${JSON.stringify(got[k])}`).join("\n"));

  // The app itself is on this computer too, and everything of Cell's that it's made of is behind its port.
  const own = new URL(w.origin).port, to = [`127.0.0.1:${port}`, `localhost:${port}`, `[::1]:${port}`, `127.0.0.1:${own}`, "host:80", "gate:80", "service:80"];
  const reach = (from) => w.json(from, { to, modules: MODULES });
  const open = (said) => Object.entries(said.reached).filter(([, v]) => "got" in v).map(([k]) => k);
  for (const [name, path] of [["with no outbound", "/reach?out=none"], ["with none in a worker that reaches everything", "/wide/reach?out=none"]]) {
    const said = await reach(path);
    check(`code ${name} reaches nothing`, Object.keys(said.reached).length === 35 && open(said).length === 0 && "refused" in said.dns, open(said).join());
    const told = Object.values(said.reached).filter((v) => /not permitted to access the internet/.test(v.refused)).length;
    check("and is told that it may not", told >= 28, told);
  }
  const same = await reach("/reach"), quiet = await reach("/quiet/reach"), wide = await reach("/wide/reach");
  check("code that names no outbound reaches no more than its worker: not this computer", open(same).length === 0, open(same).join());
  check("nothing, where the worker has no network", open(quiet).length === 0, open(quiet).join());
  check("and this computer only where the worker does", wide.reached[`fetch 127.0.0.1:${port}`].got === "something private" && !open(wide).some((k) => / (host|gate|service):80$/.test(k)), open(wide).join());
  check("even then the app's own gate lets nobody in", (await (await w.get("/wide/reach", { method: "POST", body: JSON.stringify({ to: [`127.0.0.1:${own}/.host/queues/state`] }) })).json()).reached[`fetch 127.0.0.1:${own}/.host/queues/state`].got?.startsWith("This address only answers"));
  for (const [name, said] of Object.entries({ same, wide })) {
    check(`it finds nothing of Cell's (${name})`, said.env.length === 0 && said.exports.join() === "default,Kept" && said.files.join() === "bundle,bundle/main.js" && "refused" in said.program && MODULES.every((m) => /not found/i.test(said.modules[m].refused)), JSON.stringify({ ...said, reached: undefined }));
  }
  check("nor can it ask for what workerd has for itself", /only allowed when the calling worker has/.test((await reach("/reach?flags")).threw));
  check("what one worker loads isn't another's", (await w.json("/name?by=web")) === "web" && (await w.json("/quiet/name?by=quiet")) === "quiet");
  const busy = await w.json("/busy");
  check("a limit on its time isn't kept here, as the docs say", busy.said === "went on", JSON.stringify(busy));

  await h.ask(`stop ${L}`);
  r = await h.start("test/loader"); w = await h.window(L);
  check("what loaded code saved is there after a restart", isDeepStrictEqual(await w.json("/add"), [3, 0]));
  const parts = readdirSync(join(state, L, "objects"), { recursive: true }).map(String);
  check("in the app's own data", parts.some((f) => /^web\.Box\/[0-9a-f]{64}\..+\.sqlite$/.test(f)), parts.join());
  await h.quit();
} catch (e) {
  check("the test ran to its end", false, e.stack);
}
other.close();
finish();

// What goes into a worker's script: Node's modules by their short names, and a file that another tool made.
import { execFileSync } from "node:child_process";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isDeepStrictEqual } from "node:util";
import { check, esbuild, finish, host, nodeApp, nodeSays, temp, wasm, wasmApp, wasmSays } from "./lib.mjs";

const state = join(temp, "state"), h = await host(state), says = async (id) => (await h.window(id)).json("/");
try {
  let r = await h.start(nodeApp("node"));
  check("an app whose packages say \"events\" and not \"node:events\" starts", r.status?.state === "running", r.error);
  let said = await says("dev.example.node");
  check("they get Node's, and a package from npm with such a name stays", isDeepStrictEqual(said, nodeSays), JSON.stringify(said));
  r = await h.start(nodeApp("later", (a) => { a.compatibilityDate = "2026-12-01"; delete a.workers.web.compatibilityFlags; }));
  check("no flag is needed from the date on that has them anyway", isDeepStrictEqual(await says("dev.example.later"), nodeSays), r.error);
  r = await h.start(nodeApp("none", (a) => { delete a.workers.web.compatibilityFlags; }));
  check("without them, it says what to add", /web\.js: async_hooks, events, fs\/promises, path\/posix, util are Node's\. Add "nodejs_compat"/.test(r.error), r.error);
  r = await h.start(nodeApp("typo", (_, put) => put("web.js", 'import "evnts"; import "fs"; export default {}')));
  check("a name that nobody has is still a mistake", /Could not resolve "evnts"/.test(r.error) && !/resolve "fs"/.test(r.error), r.error);

  const react = nodeApp("react", (a, put) => { delete a.workers.web.compatibilityFlags; put("web.js", 'export default { fetch: () => Response.json(process.env.NODE_ENV === "production") }'); });
  r = await h.start(react);
  check("a package that asks whether it's in production is told that it is", r.error === undefined && (await says("dev.example.react")) === true, r.error);

  r = await h.start(wasmApp());
  said = r.error ?? await says("dev.example.wasm");
  check("packages with a .wasm file work, also two with the same name", isDeepStrictEqual(said, wasmSays), JSON.stringify(said));
  const built = join(state, "dev.example.wasm/build");
  await h.ask("stop dev.example.wasm");
  writeFileSync(join(built, "last-0.wasm"), "");
  r = await h.start(wasmApp());
  check("those of the last time don't stay", r.error === undefined && readdirSync(built).filter((f) => f.endsWith(".wasm")).length === 2);

  // One file, made elsewhere.
  const made = (app, out) => execFileSync(esbuild, [join(app, "web.ts"), "--bundle", "--format=esm", "--external:node:*", "--external:cloudflare:*", "--sourcemap=inline", `--outfile=${join(app, out)}`, "--log-level=error"]);
  const ready = (name, change = () => {}) => nodeApp(name, (a, put) => {
    a.workers.web = { main: "dist/web.js", bundled: true, objects: { Kept: {} } };
    put("web.ts", 'import { DurableObject } from "cloudflare:workers"; export class Kept extends DurableObject {} const n: number = 1; export default { fetch: () => Response.json({ n, debugger: true }) };');
    change(a, put);
  });
  const dir = ready("ready");
  made(dir, "dist/web.js");
  r = await h.start(dir);
  said = r.error ?? await says("dev.example.ready");
  check("a file that's bundled already runs", isDeepStrictEqual(said, { n: 1, debugger: true }), JSON.stringify(said));
  const text = readFileSync(join(dir, "dist/web.js"), "utf8");
  check("as it is, with its source map", readFileSync(join(state, "dev.example.ready/build/web.js"), "utf8") === text && text.includes("sourceMappingURL"));
  r = await h.start(ready("half", (_, put) => put("dist/web.js", 'import { a } from "./a.js"; export class Kept {} export default { fetch: () => new Response(a) };')));
  check("one that still needs another file is refused", /dist\/web\.js: it's said to be bundled, and it still imports \.\/a\.js/.test(r.error), r.error);
  const beside = (name, change = () => {}) => ready(name, (a, put) => {
    a.workers.web = { main: "dist/web.js", bundled: true };
    put("dist/web.js", 'import it from "./0123-it.wasm"; export default { fetch: () => Response.json(new WebAssembly.Instance(it).exports.go(7, 2)) };');
    put("dist/0123-it.wasm", wasm("add"));
    change(a, put);
  });
  r = await h.start(beside("beside"));
  said = r.error ?? await says("dev.example.beside");
  check("a .wasm file beside it comes along, as Wrangler writes it", said === 9, JSON.stringify(said));
  r = await h.start(beside("gone", (_, put) => put("dist/web.js", 'import it from "./other.wasm"; export default {};')));
  check("one that isn't there is missed", /dist\/web\.js: there is no \.\/other\.wasm beside it/.test(r.error), r.error);
  r = await h.start(beside("two", (a, put) => { a.entry = "web"; a.workers.more = { main: "more/web.js", bundled: true }; put("more/web.js", 'import it from "./0123-it.wasm"; export default {};'); put("more/0123-it.wasm", wasm("sub")); }));
  check("and two that differ need two names", /another worker of this app has another 0123-it\.wasm/.test(r.error), r.error);
  r = await h.start(ready("less", (_, put) => put("dist/web.js", "export default {};")));
  check("so is one without the app's classes", /doesn't export this class/.test(r.error), r.error);
} catch (e) {
  check("the test ran to its end", false, e.stack);
}
await h.quit();
finish();

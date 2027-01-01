// Secrets from a terminal: typed where nobody sees them, or from another program, for an app in Cell and for one by itself.
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { cpSync, readFileSync, readdirSync, statSync } from "node:fs";
import { get } from "node:http";
import { join } from "node:path";
import { addressIn, cell, check, core, coreEnv, finish, sleep, temp, until } from "./lib.mjs";

const K = "dev.example.keyed", dir = join(temp, "keyed"), one = cell("one"), env = coreEnv("one", { CELL_NAME: "one" });
cpSync("test/secret", dir, { recursive: true });
const pipe = (input, ...args) => { const r = spawnSync(core, ["secret", ...args], { env, input, encoding: "utf8" }); return { code: r.status, out: r.stdout, err: r.stderr }; };
const type = (keys, ...args) => JSON.parse(execFileSync("python3", ["test/secret/type.py", keys, core, "secret", ...args], { env, encoding: "utf8" }));
/** What the app gets when it runs by itself. */
const alone = async () => {
  const p = spawn(core, ["run", dir], { env, stdio: ["ignore", "ignore", "pipe"] });
  let said = "";
  p.stderr.on("data", (d) => { said += d; });
  const at = await until(() => addressIn(said));
  const read = (url, headers) => new Promise((done, no) => get(url, { headers, lookup: (_, o, back) => (o.all ? back(null, [{ address: "127.0.0.1", family: 4 }]) : back(null, "127.0.0.1", 4)) }, (r) => {
    let s = "";
    r.on("data", (d) => { s += d; }).on("end", () => done({ s, cookie: r.headers["set-cookie"]?.[0].split(";")[0] }));
  }).on("error", no));
  const it = JSON.parse((await read(new URL("/", at), { cookie: (await read(at)).cookie })).s);
  p.kill("SIGTERM");
  await new Promise((done) => p.on("exit", done));
  return it;
};
const files = (at) => readdirSync(at, { recursive: true }).map((f) => join(at, String(f))).filter((f) => statSync(f).isFile());

try {
  // With no Cell running, and an app that isn't in its list.
  let r = pipe("", dir);
  check("it lists what an app asks for", r.code === 0 && r.out === "API_KEY: not set\nOTHER: not set\n", r.out + r.err);
  r = pipe("from-a-pipe\n", dir, "API_KEY");
  check("a value comes in from another program", r.code === 0 && !r.out.includes("from-a-pipe") && /API_KEY is set/.test(r.out), r.out + r.err);
  check("and an app that runs by itself has it", JSON.stringify(await alone()) === '{"key":"from-a-pipe","other":null}');
  check("which started no Cell", /isn't running/.test((await one.cli("status")).out));
  const long = "k".repeat(6000);
  r = type(`wrong\\x15${long}\\r`, dir, "OTHER");
  check("one that's typed doesn't show, and isn't in the list of processes", r.code === 0 && !r.shown.includes("wrong") && !r.shown.includes("kkk") && !r.ps.includes("kkk") && r.ps.includes("OTHER"), r.shown);
  check("it can be longer than a line in a terminal", (await alone()).other === long);
  r = type("half\\x03", dir, "OTHER");
  check("Ctrl-C leaves it as it was, and the terminal too", r.code === 130 && r.after !== false && !r.shown.includes("half") && (await alone()).other === long, JSON.stringify({ code: r.code, after: r.after }));
  r = pipe("", dir, "OTHER");
  check("so does nothing at all", r.code === 1 && /as it was/.test(r.err), r.err);
  r = pipe("x", dir, "API_KYE");
  check("a name that the app doesn't ask for is refused", r.code === 1 && r.err.includes("It asks for: API_KEY, OTHER"), r.err);
  r = pipe("x", dir, "API_KEY", "hush");
  check("a value in the command is refused, and not said again", r.code === 1 && !(r.out + r.err).includes("hush"), r.err);

  // With Cell running.
  await one.start(dir);
  const now = async () => (await one.app(K))("/");
  check("Cell has the same ones", (await now()).key === "from-a-pipe");
  r = pipe("line one\nline two\n", "keyed", "API_KEY");
  check("an app in Cell goes by its name too", r.code === 0 && (await now()).key === "from-a-pipe", r.err);
  await one.ask("stop", { id: K });
  await one.ask("start", { id: K });
  check("and has the new value from its next start, with its lines", (await now()).key === "line one\nline two");
  check("the page's list agrees", JSON.stringify(await one.ask("secrets", { id: K, names: ["API_KEY", "OTHER"] })) === '{"API_KEY":true,"OTHER":true}');
  r = pipe("", K, "OTHER", "--delete");
  check("one can be deleted", r.code === 0 && pipe("", K).out === "API_KEY: set\nOTHER: not set\n", r.err);
  const kept = files(join(temp, "one")).filter((f) => /from-a-pipe|line two|kkkk/.test(readFileSync(f, "latin1")));
  check("no log or file has a value, apart from the one for secrets", kept.join() === join(temp, "one/secrets.json"), kept.join());
  check("an app that isn't there is explained", /neither an app's folder nor in Cell's list. That has: dev.example.keyed/.test(pipe("", "nobody").err));
  await sleep(100);
} catch (e) {
  check("the test ran to its end", false, e.stack);
}
if (one.p) await one.stop();
finish();

// A service that wasn't written for Cell: how it's started, what it's told, and that it never outlives the app.
import { execFileSync, spawn } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { alive, check, finish, gone, host, sleep, temp, tree, until } from "./lib.mjs";

const S = "dev.example.server", state = join(temp, "state"), data = join(state, S, "services/it");
process.env.PRIVATE_THING = "x";
/** The fixture, with changes. */
const app = (name, change = () => {}) => {
  const dir = join(temp, name), file = join(dir, "app.json");
  cpSync("test/server", dir, { recursive: true });
  const json = JSON.parse(readFileSync(file));
  json.id = name === "server" ? S : `dev.example.${name}`;
  change(json.services.it, json);
  writeFileSync(file, JSON.stringify(json));
  return dir;
};
const mode = (name, more = () => {}) => app(name, (s) => { s.env.SERVER_MODE = name; more(s); });
let h = await host(state);
const origin = async (id) => new URL((await h.ask(`url ${id} /`)).url).origin;
const ask = async (id, path = "/") => (await fetch((await origin(id)) + path)).json();
const keeper = (pid) => tree(h.p.pid).find((p) => p.args.includes("--cell-host-service") && tree(p.pid).some((c) => c.pid === pid))?.pid;

try {
  const dir = app("server");
  let r = await h.start(dir);
  check("the app starts with its server", r.status?.state === "running", r.error);
  let it = await ask(S, "/write");
  check("the worker reaches it, with the key that Cell made", it.same);
  check("its socket is one that only this user can get to", it.at.endsWith("/it.sock") && (statSync(dirname(it.at)).mode & 0o777) === 0o700, it.at);
  check("its folder is in the app's own data, and was made for it", it.folder === `${data}/files/` && it.cwd === data && existsSync(join(data, "files/written")), it.folder);
  check("it's told nothing else of this user's surroundings", it.env.includes("PATH") && it.env.includes("SERVER_HOME") && !it.env.includes("PRIVATE_THING"), it.env.join(" "));
  const { key } = it;

  await h.ask(`hold ${S}`);
  const stat = (pid) => execFileSync("ps", ["-o", "stat=", "-p", pid]).toString()[0];
  check("while the app is held still, so is its server", stat(it.pid) === "T" && stat(r.status.pid) === "T");
  const waits = ask(S);
  await sleep(200);
  r = await h.ask("release");
  check("and both go on after", r.error === null && (await waits).pid === it.pid, r.error);

  const first = it.pid;
  process.kill(first, "SIGKILL");
  it = await until(async () => { const now = await ask(S).catch(() => null); return now?.pid && now.pid !== first && now; });
  check("when it's killed, the app starts again with a new one", it?.same === true && it.files.includes("written"));
  check("and the log says so", (await h.ask(`logs ${S}`)).some((l) => l.text.includes("service it: node was ended by signal 9")));
  check("with another key", key && it.key && it.key !== key);

  const second = it.pid;
  process.kill(keeper(second), "SIGKILL");
  it = await until(async () => { const now = await ask(S).catch(() => null); return now?.pid && now.pid !== second && now; });
  check("when what looks after it is killed, the same, and the old one is gone", it?.same === true && await gone([second]));

  await h.stop(S);
  check("it stops with the app", await gone([it.pid]) && !existsSync(it.at));

  r = await h.start(mode("stubborn"));
  it = await ask("dev.example.stubborn");
  let t = Date.now();
  await h.stop("dev.example.stubborn");
  check("one that won't stop is ended, and what it started too", !alive(it.pid) && !alive(it.child) && Date.now() - t < 5000, `${Date.now() - t} ms`);

  r = await h.start(app("port", (s) => { s.command[2] = "{port}"; }));
  it = await ask("dev.example.port");
  check("one that only takes a port gets a free one", r.status?.state === "running" && it.same && /^\d+$/.test(it.at), r.error ?? it.at);
  await h.stop("dev.example.port");

  r = await h.start(app("missing", (s) => { s.command[0] = "no-such-server"; }));
  check("a program that isn't there: how to get it", r.error === "service it: no-such-server isn't installed. To install it: see nodejs.org", r.error);
  r = await h.start(mode("broken"));
  check("one that ends at once: how", r.error === "service it: node ended with code 3" && (await h.ask("logs dev.example.broken")).some((l) => l.text === "no good"), r.error);
  t = Date.now();
  r = await h.start(mode("silent"));
  check("one that never answers", /service it: it doesn't take connections/.test(r.error) && !tree(h.p.pid).some((p) => p.args.includes("/silent/")), `${r.error}, ${Date.now() - t} ms`);
  const wrong = async (change) => (await h.start(app(`wrong${Math.random().toString(36).slice(2, 8)}`, change))).error;
  const why = [
    await wrong((s, a) => { s.command[2] = "x"; delete a.workers.web.bindings.KEY; }), await wrong((s) => { s.command.push("{port}"); }), await wrong((_, a) => { a.workers.web.bindings.KEY.key = "other"; }),
  ];
  check("what makes no sense in app.json is refused", why.every((e, i) => e?.includes(["say with {socket} or {port}", "not both", "that Cell makes a key for"][i])), why.join("\n"));

  // One that was left behind, as if its keeper had been killed on a Mac, where nothing ends it then.
  const lock = join(data, "../it.lock"), old = spawn("python3", ["-c", "import fcntl, sys, time; f = open(sys.argv[1]); fcntl.flock(f, fcntl.LOCK_EX); time.sleep(1000)", lock], { detached: true, stdio: "ignore" });
  await sleep(500);
  writeFileSync(lock, `${old.pid}`);
  r = await h.start(dir);
  check("one that was left behind is ended first", r.status?.state === "running" && await gone([old.pid, ...tree(old.pid).map((p) => p.pid)]), r.error);

  // However whoever started it goes away.
  for (const [what, kill] of [
    ["the supervisor is killed", () => process.kill(tree(h.p.pid)[0].pid, "SIGKILL")],
    ["the whole host is killed", () => h.p.kill("SIGKILL")],
    ["the host ends", () => h.quit()],
  ]) {
    await h.start(dir);
    it = await ask(S);
    // A workerd whose supervisor was killed is ended at the next start, as test/host.mjs has it.
    const all = tree(h.p.pid).filter((p) => !p.args.includes("--control-fd")).map((p) => p.pid);
    kill();
    check(`when ${what}, no server is left running`, all.includes(it.pid) && await gone(all));
    if (h.p.exitCode === null && h.p.signalCode === null) h.p.kill("SIGKILL");
    await h.exited;
    h = await host(state);
  }
} catch (e) { check("it got to the end", false, e.stack); }
await h.quit();
finish();

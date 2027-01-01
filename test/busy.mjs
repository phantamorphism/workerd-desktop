// An app that says what it's in the middle of: what Cell waits for before it stops one, and what never makes it wait.
import { spawn } from "node:child_process";
import { cpSync, mkdirSync, readFileSync } from "node:fs";
import { request } from "node:http";
import { join } from "node:path";
import { alive, cell, check, core, coreEnv, coreTree, finish, gone, sleep, temp, tree, until } from "./lib.mjs";
import { repos } from "./repos.mjs";

const B = "dev.example.busy", KEPT = "It goes on, as someone chose that.", took = (t) => Math.round(performance.now() - t);
const WRITES = "Writing the report";

/** A core with this app, and what one asks both. */
async function busy(name, more) {
  const c = cell(name, more);
  await c.start("test/busy");
  await until(async () => (await c.status(B)) === "running");
  c.get = (path) => c.app(B).then((app) => app(path));
  c.waits = () => c.ask("waiting");
  c.pid = async () => (await c.ask("apps")).find((a) => a.id === B)?.status.pid;
  /** Asks for something that stops the app, and says how that went and how long it took. */
  c.does = (command, args = { id: B }) => {
    const t = performance.now(), it = { over: false };
    it.done = c.ask(command, args).then((said) => { Object.assign(it, { over: true, ms: took(t), said }); return it; });
    return it;
  };
  c.seen = (what = WRITES) => until(async () => (await c.waits())[0]?.work.some((w) => w.what === what));
  return c;
}
const program = (args, env) => {
  const p = spawn(core, args, { env, stdio: ["ignore", "pipe", "pipe"] });
  p.out = p.err = "";
  p.stdout.on("data", (d) => { p.out += d; });
  p.stderr.on("data", (d) => { p.err += d; });
  p.code = new Promise((r) => p.on("exit", (code, signal) => r(signal ?? code)));
  return p;
};

async function stops() {
  const c = await busy("stops");
  try {
    let it = await c.does("stop").done;
    check("an app that has nothing to do stops at once", it.ms < 2500 && it.said === null, `${it.ms} ms`);
    await c.ask("start", { id: B });

    const wrote = c.get("/write?ms=1500");
    await sleep(200);
    it = c.does("stop");
    await c.seen();
    const [w] = await c.waits();
    check("one that's in the middle of something is waited for", w?.id === B && w.name === "Busy" && w.for === "stop" && w.keeps && w.work.length === 1 && w.until > Date.now() + 59 * 60e3 && Date.now() - w.work[0].since < 5000, JSON.stringify(w));
    check("it runs on meanwhile", (await c.status(B)) === "running" && (await c.get("/stopping")) === true);
    check("and is told to begin nothing new", (await c.get("/begin")) === false && (await c.get("/write?desk=two&ms=1")) === "later");
    await it.done;
    check("it stops right after", (await wrote) === "written" && it.ms < 4000 && (await c.status(B)) === "stopped" && (await c.waits()).length === 0, `${it.ms} ms`);
    await c.ask("start", { id: B });
    check("what it wrote is there", typeof (await c.get("/done")) === "number");

    // Someone chooses.
    await c.get("/begin");
    it = c.does("stop");
    await c.seen();
    await c.ask("stop_now", { id: B });
    await it.done;
    check("someone can choose not to wait", it.ms < 4000 && (await c.status(B)) === "stopped", `${it.ms} ms`);
    await c.ask("start", { id: B });
    check("an app that starts again knows nothing of that", (await c.get("/stopping")) === false && (await c.get("/begin")) === true);
    it = c.does("stop");
    await c.seen();
    const pid = await c.pid();
    await c.ask("keep_running", { id: B });
    await it.done;
    check("or that it goes on", it.said.error === KEPT && (await c.pid()) === pid && (await c.waits()).length === 0, JSON.stringify(it.said));
    check("and then it can begin something again", await until(async () => (await c.get("/stopping")) === false) && (await c.get("/begin?desk=three")) === true);

    // What it says.
    it = c.does("stop");
    await c.seen();
    await c.get("/end?desk=three");
    await c.get(`/say?what=${encodeURIComponent(`  Almost\n\u202edone\u0007 ${"x".repeat(300)}`)}`);
    const said = await until(async () => { const all = (await c.waits())[0]?.work ?? []; return all.length === 1 && all[0].what.startsWith("Almost") && all[0].what; });
    check("it can say something else, in one line that hides nothing", said?.startsWith("Almost done x") && said.length === 200, said);
    const more = c.does("stop");
    await sleep(500);
    check("who asks as well waits for the same", !more.over && (await c.waits()).length === 1);
    await c.get("/end");
    check("until it's done", (await Promise.all([it.done, more.done])).every((x) => x.said === null) && (await c.status(B)) === "stopped");

    // Work whose maker is gone.
    await c.ask("start", { id: B });
    const url = await c.ask("window_url", { id: B, path: "/" }), origin = new URL(url).origin, cookie = (await fetch(url, { redirect: "manual" })).headers.get("set-cookie").split(";")[0];
    const away = new AbortController(), held = await fetch(`${origin}/hold?what=Streaming`, { headers: { cookie }, signal: away.signal });
    await held.body.getReader().read();
    await c.get("/begin?desk=falls&what=Falling");
    it = c.does("stop");
    await until(async () => (await c.waits())[0]?.work.length === 2);
    away.abort();
    check("work is over when its request is gone", await until(async () => (await c.waits())[0]?.work.map((w) => w.what).join() === "Falling"), JSON.stringify(await c.waits()));
    await c.get("/fall?desk=falls");
    check("and when its object fell over", (await Promise.race([it.done, sleep(8000)]))?.said === null && (await c.status(B)) === "stopped", JSON.stringify(await c.waits()));

    // Each way to stop one.
    for (const [command, args, why] of [["restart", { id: B }, "restart"], ["forget", { id: B }, "remove"]]) {
      await c.ask("start", { id: B });
      await c.get("/begin");
      it = c.does(command, args);
      await c.seen();
      const [w] = await c.waits();
      await c.ask("keep_running", {});
      await it.done;
      check(`${command} waits, and leaves it alone when someone wants that`, w.for === why && it.said.error === KEPT && (await c.status(B)) === "running", JSON.stringify([w, it.said]));
      await c.get("/end");
    }
    const was = await c.pid();
    await c.get("/begin");
    it = c.does("restart");
    await c.seen();
    await c.get("/end");
    await it.done;
    check("a restart goes on by itself once it's done", (await c.status(B)) === "running" && (await c.pid()) !== was && (await c.get("/stopping")) === false, JSON.stringify(it.said));
  } finally { await c.stop(); }
}

/** None of this may keep Cell from stopping. */
async function broken() {
  const c = await busy("broken");
  try {
    let hung = c.get("/hang").catch(() => null);
    await sleep(300);
    let it = await c.does("stop").done;
    check("an app that never answers isn't waited for", it.ms < 12_000 && (await c.status(B)) === "stopped", `${it.ms} ms`);
    await hung;

    await c.ask("start", { id: B });
    await c.get("/begin");
    it = c.does("stop");
    await c.seen();
    const pid = await c.pid();
    process.kill(pid, "SIGKILL");
    await it.done;
    check("one that crashes in the middle isn't either", it.ms < 6000 && (await c.status(B)) === "stopped" && !alive(pid), `${it.ms} ms`);

    await c.ask("start", { id: B });
    await c.get("/begin");
    it = c.does("stop");
    await c.seen();
    hung = c.get("/hang").catch(() => null);
    await sleep(5000);
    check("one that was busy has a while to answer again", !it.over && (await c.waits()).length === 1);
    await it.done;
    check("and no longer than that", it.ms > 25_000 && it.ms < 45_000 && (await c.status(B)) === "stopped", `${it.ms} ms`);
    await hung;
  } finally { await c.stop(); }
}

async function ends() {
  // The system's own signal, as when the computer shuts down.
  let c = await busy("signals");
  await c.get("/begin");
  let all = coreTree(c.data).map((p) => p.pid), t = performance.now();
  await c.stop();
  check("a signal from the system waits for nothing", took(t) < 5000 && await gone(all), `${took(t)} ms`);

  c = await busy("killed");
  await c.get("/begin");
  const it = c.does("stop").done.catch(() => "gone");
  await c.seen();
  all = coreTree(c.data).map((p) => p.pid);
  await c.kill();
  check("nothing is left when Cell itself is killed while it waits", await gone(all));
  await it;

  // Ctrl-C.
  c = await busy("quits");
  const env = coreEnv("quits", { CELL_NAME: "quits" });
  await c.get("/begin");
  let p = program(["stop"], env);
  await c.seen();
  check("`stop` says what it waits for", await until(() => p.err.includes(`Busy: ${WRITES}. At `) && /At \d\d:\d\d it stops in any case/.test(p.err)) && p.err.includes("--now"), p.err);
  check("and why", (await c.waits())[0].for === "quit");
  p.kill("SIGINT");
  check("Ctrl-C there lets everything go on", (await p.code) === 1 && p.err.includes(KEPT) && (await c.status(B)) === "running" && (await c.get("/stopping")) === false, p.err);
  p = program(["restart", B, "--now"], env);
  const was = await c.pid();
  check("with --now it doesn't wait", (await p.code) === 0 && (await c.pid()) !== was, p.err);
  await c.get("/begin");
  t = performance.now();
  p = program(["stop", "--now"], env);
  check("nor does a stop", (await p.code) === 0 && took(t) < 5000 && (await c.p.code) === 0, `${took(t)} ms ${p.err}`);

  // In the terminal that Cell itself runs in.
  for (const [what, args, more] of [["Cell", ["serve", "test/busy"], {}], ["an app by itself", ["run", "test/busy"], { CELL_DATA: join(temp, "alone") }]]) {
    const start = async () => {
      const env = coreEnv(`here-${args[0]}`, more), p = program(args, env);
      const address = (await until(() => /http:\S+/.exec(p.out + p.err)?.[0]));
      let get;
      if (args[0] === "run") {
        // Not every system's own lookup knows that such a name is this computer.
        const { host, port } = new URL(address), ask = (path, headers) => new Promise((done, no) => request({ host: "127.0.0.1", port, path, headers: { host, ...headers } }, (a) => { let s = ""; a.on("data", (d) => { s += d; }).on("end", () => done([a, s])); }).on("error", no).end());
        const [first] = await ask(address.slice(address.indexOf("/", 8))), cookie = first.headers["set-cookie"][0].split(";")[0];
        get = (path) => ask(path, { cookie }).then(([, s]) => JSON.parse(s));
      } else {
        const c = cell(`here-${args[0]}`);
        await until(async () => (await c.status(B)) === "running");
        get = (path) => c.app(B).then((app) => app(path));
      }
      await get("/begin");
      p.pids = [p.pid, ...tree(p.pid).map((x) => x.pid)];
      return [p, get];
    };
    let [p, get] = await start();
    p.kill("SIGINT");
    p.kill("SIGINT");
    check(`Ctrl-C waits for what ${what} has under way`, await until(() => p.err.includes(WRITES)) && p.err.includes("Press Ctrl-C again") && p.exitCode === null, p.err);
    await get("/end");
    check("and ends once that's done", (await p.code) === 0 && await gone(p.pids), p.err);
    [p] = await start();
    p.kill("SIGINT");
    await until(() => p.err.includes(WRITES));
    await sleep(1100);
    t = performance.now();
    p.kill("SIGINT");
    check("once more, and it ends now", (await p.code) === 0 && took(t) < 5000 && await gone(p.pids), `${took(t)} ms ${p.err}`);
    [p] = await start();
    t = performance.now();
    p.kill("SIGTERM");
    check("another signal ends it at once", (await p.code) === 0 && took(t) < 5000 && await gone(p.pids), `${took(t)} ms`);
  }
}

/** With an app from Git and a backup of it. */
async function changes() {
  const { env, repo } = repos(), one = repo("busy"), dir = join(temp, "busy-app");
  cpSync("test/busy", dir, { recursive: true });
  const files = { "app.json": readFileSync(join(dir, "app.json"), "utf8"), "src/web.js": readFileSync(join(dir, "src/web.js"), "utf8") };
  one.put(files, "v1.0.0");
  const c = cell("changes", env);
  await c.start();
  c.get = (path) => c.app(B).then((app) => app(path));
  const running = () => until(async () => (await c.status(B)) === "running"), seen = () => until(async () => (await c.ask("waiting"))[0]);
  try {
    await c.ask("git_look", { job: "a", address: one.bare });
    await c.ask("git_install", { job: "a", folder: "", with: [], agreed: true });
    await c.ask("start", { id: B });
    await running();
    one.put({ ...files, "src/web.js": files["src/web.js"].replace("Nothing to do", "Something new") }, "v1.1.0");
    await c.ask("git_check", { id: B });
    const at = async () => (await c.ask("apps"))[0].at;
    await c.get("/begin");
    const update = async (job) => { await c.ask("git_look_update", { job, id: B }); return c.ask("git_update", { job, id: B, agreed: true }); };
    let it = update("b"), w = await seen();
    check("a new version from Git waits once it's ready", w?.for === "update", JSON.stringify(w));
    await c.ask("git_drop", { job: "b" });
    const said = await it;
    check("who cancels that keeps the old one, as it runs", said?.error === KEPT && (await at()) === "1.0.0" && (await c.get("/stopping")) === false, JSON.stringify(said));
    const p = program(["update", B, "--yes"], coreEnv("changes", env));
    await seen();
    check("so says `update`", await until(() => p.err.includes(WRITES)), p.err);
    await c.get("/end");
    check("and when it's done, the new one runs", (await p.code) === 0 && await running() && (await at()) === "1.1.0", p.err);

    mkdirSync(join(temp, "copies"));
    const made = await c.cli("backup", "--to", join(temp, "copies"));
    await c.cli("backup", B);
    const copy = (await c.copies(B))?.at(-1);
    check("a backup doesn't wait", made.code === 0 && !!copy, made.err);
    await c.get("/begin");
    it = c.cli("restore", B, copy.check.slice(0, 8));
    w = await seen();
    await c.ask("keep_running", { id: B });
    const kept = await it;
    check("putting one back does", w?.for === "restore" && kept.code === 1 && kept.err.includes(KEPT) && (await c.status(B)) === "running", kept.err);
    const now = await c.cli("restore", "--now", B, copy.check.slice(0, 8));
    check("or not, with --now", now.code === 0 && await running(), now.err);
  } finally { await c.stop(); }
}

try {
  // Side by side, each with its own Cell.
  await Promise.all([stops, broken, ends, changes].filter((f) => !process.argv[2] || process.argv[2] === f.name).map((f) => f().catch((e) => check(`${f.name} went wrong`, false, `${e.stack}\n${e.cause}`))));
} finally { finish(); }

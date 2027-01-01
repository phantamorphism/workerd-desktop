// Containers as an app starts them itself, with the example. Real ones, so it needs a running Docker engine. It stops and
// removes only its own. test/agent.mjs has the rest.
import { execFileSync } from "node:child_process";
import { readdirSync } from "node:fs";
import { networkInterfaces, tmpdir } from "node:os";
import { connect } from "node:net";
import { join } from "node:path";
import { check, finish, host, sleep, temp, tree, until } from "./lib.mjs";

const docker = (...args) => execFileSync("docker", args).toString().trim().split("\n").filter(Boolean);
const DIR = "examples/containers", ID = "dev.example.boxes", state = join(temp, "state");
const mine = (...more) => docker("ps", "-aq", "--no-trunc", "--filter", `label=dev.cell.app=${ID}`, ...more);
// Without the small one that workerd puts beside each, which goes when the app stops.
const agents = () => docker("ps", "--filter", `label=dev.cell.app=${ID}`, "--filter", "label=dev.cell.class", "--format", "{{.Names}}");
const none = async (limit = 20_000) => { const end = Date.now() + limit; while (mine().length && Date.now() < end) await sleep(100); return !mine().length; };
const sockets = () => readdirSync(tmpdir()).filter((f) => /^wd-[0-9a-f]{12}$/.test(f)).length;
const others = Object.values(networkInterfaces()).flat().filter((a) => a.family === "IPv4" && !a.internal).map((a) => a.address);
const answers = (port, address) => new Promise((done) => {
  const s = connect({ port, host: address, timeout: 1000 }, () => { s.destroy(); done(true); });
  s.on("error", () => done(false)).on("timeout", () => { s.destroy(); done(false); });
});

if (mine().length) throw new Error("Boxes runs already. Stop it first, so that this test can tell which are its own");
const images = () => docker("images", "--filter", `label=dev.cell.app=${ID}`, "--format", "{{.Repository}}:{{.Tag}}");
const before = sockets(), had = images();
try {
  const t0 = performance.now();
  let h = await host(state);
  let r = await h.start(DIR);
  check("an app with a container starts", r.status?.state === "running", r.error ?? `${Math.round(performance.now() - t0)} ms`);
  check("with no container until one is asked for", mine().length === 0);
  check("its image is built meanwhile", await until(async () => (await h.ask(`containers ${ID}`)).images[0].built.state === "ready"), JSON.stringify((await h.ask(`containers ${ID}`)).images));
  let w = await h.window(ID);
  const box = (name, what, body = "") => w.get(`/box/${name}/${what}`, { method: "POST", body }).then((r) => r.json());
  let t = performance.now();
  const first = await box("one", "look");
  check("a worker reaches the server in its container", first.system === `linux ${process.arch}`, `${JSON.stringify(first)}, ${Math.round(performance.now() - t)} ms`);
  check("it runs commands there", (await box("one", "run", "echo kept > note.txt; uname -s; exit 3")).exitCode === 3);
  t = performance.now();
  const big = await box("one", "run", "seq 1 200000");
  check("a long output arrives whole", big.text.trimEnd().endsWith("\n200000") && big.text.length === 1288895, `${big.text.length} bytes, ${Math.round(performance.now() - t)} ms`);
  check("another object has a container of its own", (await box("two", "look")).files.length === 0 && (await box("one", "look")).files.join() === "note.txt");

  const ports = mine("--filter", "name=-proxy").map((c) => +docker("port", c, "39001")[0].split(":").at(-1));
  const open = await Promise.all(ports.flatMap((p) => others.map((a) => answers(p, a))));
  check("this computer reaches its port", ports.length === 2 && await answers(ports[0], "127.0.0.1"));
  check("the network doesn't", others.length > 0 && !open.includes(true), others.join());

  t = performance.now();
  const kept = await box("one", "keep");
  check("its files can be kept", kept.size > 0, `${JSON.stringify(kept)}, ${Math.round(performance.now() - t)} ms`);
  await box("two", "run", "echo lost > note.txt");
  await box("one", "stop");
  check("a worker can stop its container", agents().length === 1);
  await box("one", "look");

  const now = await h.ask(`containers ${ID}`);
  check("what runs and what's kept shows", now.running.length === 2 && now.running[0].class === "web.Box" && now.running[0].bytes > 1e6 && now.saved.length === 1 && now.saved[0].class === "web.Box" && now.saved[0].bytes < 1e6 && now.trouble === null && !!now.engine, JSON.stringify(now));

  t = performance.now();
  await h.stop(ID);
  check("stopping the app takes its containers away", mine().length === 0, `${Math.round(performance.now() - t)} ms`);
  t = performance.now();
  r = await h.start(DIR);
  const again = Math.round(performance.now() - t);
  w = await h.window(ID);
  check("a kept box has its files the next time", (await box("one", "look")).files?.join() === "note.txt", `the app started in ${again} ms`);
  check("the other starts afresh", (await box("two", "look")).files?.length === 0);
  await h.quit();
  check("quitting leaves nothing", mine().length === 0);

  const start = async () => { h = await host(state); const r = await h.start(DIR); w = await h.window(ID); await box("one", "look"); return r; };
  await start();
  h.p.kill("SIGKILL");
  check("killing the app leaves nothing", await none());

  await start();
  await box("one", "run", "echo here > note.txt");
  const was = agents(), { pid } = (await h.ask(`status ${ID}`)).status;
  process.kill(pid, "SIGKILL");
  check("when workerd falls over, it comes back", await until(async () => { const { status } = await h.ask(`status ${ID}`); return status.state === "running" && status.pid !== pid; }));
  w = await h.window(ID);
  const after = await box("one", "look");
  check("and its containers went on meanwhile, with what's in them", agents().join() === was.join() && after.files?.join() === "note.txt", JSON.stringify(after));
  process.kill((await h.ask(`status ${ID}`)).status.pid, "SIGKILL");
  await until(async () => (await h.ask(`status ${ID}`)).status.state === "failed");
  await h.stop(ID);
  check("stopped before it's back, it leaves none", await none(5000));
  await h.quit();

  await start();
  const all = tree(h.p.pid), find = (s) => all.find((p) => p.args.includes(s)).pid;
  process.kill(find("--cell-host-supervise"), "SIGKILL");
  process.kill(find("--control-fd"), "SIGKILL");
  h.p.kill("SIGKILL");
  await sleep(1500);
  const left = mine().length;
  h = await host(state);
  check("after everything is killed at once, the next start clears up", left >= 2 && await none(), `${left} were left`);
  await h.start(DIR);
  await h.quit();
  check("and the app's own start its sockets", sockets() === before, sockets());

  h = await host(state);
  await h.start(DIR);
  const [kept1] = (await h.ask(`containers ${ID}`)).saved;
  check("only what the app saved can be deleted", (await h.ask(`unsave ${ID} node:22-alpine`)).error !== null && (await h.ask(`unsave ${ID} ${kept1.id}`)).error === null && (await h.ask(`containers ${ID}`)).saved.length === 0);
  await h.stop(ID);
  await h.ask(`forget ${ID}`);
  check("removing the app takes its images away", images().length === 0, images());
  await h.quit();
} catch (e) {
  check("the test ran to its end", false, e.stack);
}
for (const i of images().filter((i) => !had.includes(i))) docker("image", "rm", "--force", i);
finish();

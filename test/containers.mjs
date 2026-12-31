// Containers: a trial. Real ones, so it needs a running Docker engine. It stops and removes only its own.
import { execFileSync } from "node:child_process";
import { readdirSync } from "node:fs";
import { networkInterfaces, tmpdir } from "node:os";
import { connect } from "node:net";
import { join } from "node:path";
import { check, finish, host, sleep, temp, tree } from "./lib.mjs";

const docker = (...args) => execFileSync("docker", args).toString().trim().split("\n").filter(Boolean);
const mine = (...more) => docker("ps", "-aq", "--no-trunc", "--filter", "label=dev.workerd.session", ...more);
// Without the small one that workerd puts beside each, which goes when the app stops.
const agents = () => docker("ps", "--filter", "label=dev.workerd.session", "--format", "{{.Names}}").filter((n) => !n.endsWith("-proxy"));
const none = async (limit = 20_000) => { const end = Date.now() + limit; while (mine().length && Date.now() < end) await sleep(100); return !mine().length; };
const DIR = "trials/containers", ID = "dev.example.boxes", state = join(temp, "state");
const sockets = () => readdirSync(tmpdir()).filter((f) => /^wd-[0-9a-f]{12}$/.test(f)).length;
const others = Object.values(networkInterfaces()).flat().filter((a) => a.family === "IPv4" && !a.internal).map((a) => a.address);
const answers = (port, address) => new Promise((done) => {
  const s = connect({ port, host: address, timeout: 1000 }, () => { s.destroy(); done(true); });
  s.on("error", () => done(false)).on("timeout", () => { s.destroy(); done(false); });
});

if (mine().length) throw new Error("other containers of workerd's are running. Stop them first, so that this test can tell which are its own");
const images = () => docker("images", "--format", "{{.Repository}}:{{.Tag}}").filter((i) => /^(workerd-container-snap-|cell\/dev\.example\.boxes\/)/.test(i));
const before = sockets(), had = images();
try {
  const t0 = performance.now();
  let h = await host(state);
  let r = await h.start(DIR);
  check("an app with a container starts", r.status?.state === "running", r.error ?? `${Math.round(performance.now() - t0)} ms, images included`);
  check("with no container until one is asked for", mine().length === 0);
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

  const limits = docker("inspect", "--format", "{{.HostConfig.Memory}} {{.HostConfig.NanoCpus}} {{len .Mounts}}", ...mine()).join(", ");
  console.log(`info memory, CPU and mounts that Docker was given for each: ${limits}`);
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
  process.kill((await h.ask(`status ${ID}`)).status.pid, "SIGKILL");
  check("nor does a workerd that crashes", await none());
  await h.quit();

  await start();
  const all = tree(h.p.pid), find = (s) => all.find((p) => p.args.includes(s)).pid;
  process.kill(find("--cell-host-supervise"), "SIGKILL");
  process.kill(find("--control-fd"), "SIGKILL");
  h.p.kill("SIGKILL");
  await sleep(1500);
  const left = mine().length;
  h = await host(state);
  check("after everything is killed at once, the next start clears up", left === 2 && await none(), `${left} were left`);
  await h.quit();
  check("sockets included", sockets() === before, sockets());

  process.env.DOCKER_HOST = `unix://${join(temp, "no-engine.sock")}`;
  h = await host(join(temp, "off"));
  r = await h.start(DIR);
  check("without an engine it says what to do", /no container engine answers at .*Start OrbStack/.test(r.error), r.error);
  await h.quit();
} catch (e) {
  check("the test ran to its end", false, e.stack);
}
// Snapshots are images, which outlive the app on purpose. These are the test's own.
delete process.env.DOCKER_HOST;
docker("image", "rm", "--force", ...images().filter((i) => !had.includes(i)));
check("the test leaves no images but those it fetched", images().every((i) => had.includes(i)));
finish();

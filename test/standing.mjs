// An app's own containers, that run beside it as services: what reaches them, what they reach, what stays and what goes.
// It needs a running Docker engine, and removes only what it made.
import { execFileSync } from "node:child_process";
import { createSocket } from "node:dgram";
import { existsSync, mkdirSync, readFileSync, readdirSync } from "node:fs";
import { createServer } from "node:http";
import { connect } from "node:net";
import { networkInterfaces } from "node:os";
import { join } from "node:path";
import { cell, check, coreTree, finish, gone, sleep, temp, until } from "./lib.mjs";

const docker = (...args) => execFileSync("docker", args, { stdio: ["ignore", "pipe", "pipe"] }).toString().trim().split("\n").filter(Boolean);
const ID = "dev.example.standing", DIR = "test/standing", ours = ["--filter", `label=dev.cell.app=${ID}`];
const all = () => docker("ps", "-a", ...ours, "--format", "{{.Names}}").sort(), named = (s) => all().find((n) => n.startsWith(`cell-${ID}-${s}-`) && !n.endsWith("-net"));
const about = (s) => JSON.parse(docker("inspect", named(s)).join(""))[0], nets = () => docker("network", "ls", ...ours, "--format", "{{.Name}}");
if (all().length) throw new Error("containers of this test are there already. Remove them first");
const opens = (port, host) => new Promise((done) => { const s = connect({ port, host, timeout: 1000 }, () => { s.destroy(); done(true); }); s.on("error", () => done(false)).on("timeout", () => { s.destroy(); done(false); }); });

// What none of them should reach: servers on this computer, and another container.
const web = createServer((_, r) => r.end("REACHED")).listen(0, "0.0.0.0"), udp = createSocket("udp4");
udp.on("message", (_, a) => udp.send("REACHED", a.port, a.address)).bind(0, "0.0.0.0");
await Promise.all([web, udp].map((s) => s.listening ?? new Promise((r) => s.once("listening", r))));
const others = Object.values(networkInterfaces()).flat().filter((a) => a.family === "IPv4" && !a.internal).map((a) => a.address);

const c = cell("standing"), place = join(temp, "place");
mkdirSync(place);
let app, other;
const ask = (path, body = "") => app(path, { method: "POST", body: body && JSON.stringify(body) });
const beside = async (s) => (await c.ask("containers", { id: ID })).beside.find((b) => b.service === s);
const runs = (s) => until(async () => (await beside(s)).now.state === "running", 600);
try {
  await c.start();
  await c.ask("add", { dir: join(process.cwd(), DIR) });
  const seen = await c.ask("look", { dir: join(process.cwd(), DIR) });
  check("before it's added, it says what each container gets", seen.beside?.length === 3 && seen.beside.some((b) => b === "kept, built from image/Dockerfile, it reaches the internet, it keeps data with the app's data, it stays up when the app stops and Cell quits") && seen.beside.some((b) => /its port 18080/.test(b)) && seen.beside.some((b) => /lines.*nothing outside/.test(b)), JSON.stringify(seen.beside ?? seen));
  let t = performance.now();
  const r = await c.ask("start", { id: ID });
  check("the app starts without waiting for them", r === null, `${Math.round(performance.now() - t)} ms, ${JSON.stringify(r)}`);
  app = await c.app(ID);

  // --- Its secret isn't there yet ---
  check("one without its secret says so", await until(async () => /store waits for the secret STORE_KEY/.test((await beside("store")).now.reason), 300), JSON.stringify(await beside("store")));
  await c.ask("stop", { id: ID });
  await c.ask("set_secret", { id: ID, name: "STORE_KEY", value: "s3cret" });
  await c.ask("start", { id: ID });
  app = await c.app(ID);

  // --- What reaches them ---
  t = performance.now();
  const who = await ask("/store/who");
  check("a worker calls one, and waits while it starts", who.greeting === "hello" && who.key === "s3cret", `${JSON.stringify(who)}, ${Math.round(performance.now() - t)} ms`);
  const lines = await app("/lines/", { method: "POST", body: "over tcp" });
  check("over TCP too", lines.got === "OVER TCP", JSON.stringify(lines));
  check("the secret isn't in a command or a label", !JSON.stringify([about("store").Args, about("store").Config.Labels, about("store").Path]).includes("s3cret"));
  check("other programs here reach the port that it opens", await opens(18080, "127.0.0.1"));
  const ports = all().filter((n) => n.endsWith("-net")).flatMap((n) => Object.values(JSON.parse(docker("inspect", n).join(""))[0].NetworkSettings.Ports).flat()).filter(Boolean);
  check("nobody else does", ports.length === 4 && ports.every((p) => p.HostIp === "127.0.0.1") && !(await Promise.all(others.flatMap((a) => ports.map((p) => opens(+p.HostPort, a))))).some(Boolean), JSON.stringify(ports));

  // --- What they reach ---
  const image = docker("images", ...ours, "--format", "{{.Repository}}:{{.Tag}}");
  other = docker("run", "-d", "--rm", "--label", "dev.cell.app=another", image[0])[0];
  const near = docker("inspect", other, "--format", "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}")[0];
  const gate = about("store"), net = JSON.parse(docker("network", "inspect", nets()[0]).join(""))[0].IPAM.Config[0].Gateway;
  const tries = [...others, net, "172.17.0.1", "host.docker.internal"].map((host) => [host, web.address().port]).concat([[near, 8080]]);
  const reached = (await Promise.all([...tries.map(async ([host, port]) => [`tcp ${host}`, await ask("/store/tcp", { host, port, say: "GET / HTTP/1.0\r\n\r\n" })]), ...[...others, net].map(async (host) => [`udp ${host}`, await ask("/store/udp", { host, port: udp.address().port })])])).filter(([, a]) => a.got);
  check("they don't reach this computer or another container", reached.length === 0, JSON.stringify(reached));
  check("but each other, by name", (await ask("/store/tcp", { host: "lines", port: 7000, say: "hi" })).got === undefined && /HI|timeout/.test(JSON.stringify(await ask("/store/sh", "node -e \"const s=require('net').connect(7000,'lines',()=>s.write('hi'));s.on('data',(d)=>{console.log(String(d));s.destroy()})\""))));
  // Docker asks for a name by itself when this computer's own name server is at 127.0.0.1, past the walls.
  const upstream = JSON.parse(docker("inspect", `${named("lines")}-net`).join(""))[0].HostConfig.Dns;
  check("no name server is asked for the one that reaches nothing", upstream.join() === "192.0.2.1", upstream.join());
  check("they can't take the walls down", (await ask("/store/sh", "ip link set eth0 down || ip route add default via 1.1.1.1")).code !== 0);
  const script = `require("net").connect({ host: "${Object.values(JSON.parse(docker("inspect", `${named("store")}-net`).join(""))[0].NetworkSettings.Networks)[0].IPAddress}", port: 8080, timeout: 1500 }, () => { console.log("OPEN"); process.exit(); }).on("error", () => {}).on("timeout", function () { this.destroy(); })`;
  check("and no other container reaches them", docker("exec", other, "node", "-e", script).length === 0);
  const h = gate.HostConfig;
  check("no privileges, no Docker, and no folder but its own", !h.Privileged && !h.CapAdd?.length && h.Memory === 200 << 20 && gate.Mounts.length === 1 && gate.Mounts[0].Source === join(c.live(ID), "services/store/data"), JSON.stringify(gate.Mounts));

  // --- It ends by itself ---
  await ask("/store/add");
  await ask("/store/end");
  check("one that ends says why", await until(async () => /store ended with the code 3[^]*told to end/.test((await beside("store")).now.reason), 100), JSON.stringify(await beside("store")));
  check("and starts again, with its files", (await until(async () => { const r = await ask("/store/count"); return r.count === 1; }, 100)) !== null);

  // --- A backup ---
  await runs("kept");
  await ask("/kept/add");
  await c.ask("set_backup", { backup: { to: { folder: place } } });
  const made = await c.ask("back_up", { id: ID });
  check("a backup has their folders, and they go on after it", !made.error && made.leftOut?.length === 0 && (await ask("/store/count")).count === 1 && about("store").State.Paused === false, JSON.stringify(made));
  await ask("/store/add"); await ask("/kept/add");

  // --- workerd falls over ---
  const born = (await ask("/store/who")).born, { pid } = (await c.ask("apps"))[0].status;
  process.kill(pid, "SIGKILL");
  await until(async () => { const s = (await c.ask("apps"))[0].status; return s.state === "running" && s.pid !== pid; }, 300);
  app = await c.app(ID);
  check("when workerd falls over they go on, and it finds them again", (await ask("/store/who")).born === born);

  // --- It stops, and one stays ---
  const keptBorn = (await ask("/kept/who")).born;
  t = performance.now();
  await c.ask("stop", { id: ID });
  check("when the app stops, only the one that it keeps stays", all().length === 2 && all().every((n) => n.includes("-kept-")), `${all()} ${Math.round(performance.now() - t)} ms`);
  check("the other had time to finish", existsSync(join(c.live(ID), "services/store/data/ended")));
  const kept = await c.ask("kept");
  check("the one that stays shows", kept.length === 1 && kept[0].app === ID && kept[0].service === "kept" && kept[0].image === "image/Dockerfile" && /kept of dev\.example\.standing/.test((await c.cli("status")).out) && (await beside("kept")).now.state === "running", JSON.stringify(kept));
  await c.stop();
  check("it stays when Cell quits too", all().length === 2);
  await c.start();
  await c.ask("start", { id: ID });
  app = await c.app(ID);
  check("and the app finds it again", (await ask("/kept/who")).born === keptBorn && (await ask("/kept/count")).count === 2);

  // --- Everything is killed ---
  await ask("/store/who");
  const pids = coreTree(c.data).map((p) => p.pid);
  for (const pid of pids.reverse()) { try { process.kill(pid, "SIGKILL"); } catch { /* it went with another */ } }
  await gone(pids);
  await c.p.code;
  const left = all().length;
  await c.start();
  check("after everything was killed, the next start takes away what should have stopped", left === 6 && await until(() => all().length === 2, 100), `${left} were left, now ${all()}`);

  // --- Back to the backup ---
  await c.ask("start", { id: ID });
  const back = await c.ask("restore", { id: ID, by: made.copy.by, check: made.copy.check });
  app = await c.app(ID);
  check("a restore puts their folders back", !back?.error && (await ask("/store/count")).count === 1 && (await ask("/kept/count")).count === 1, JSON.stringify(back));

  // --- It goes ---
  await c.ask("stop", { id: ID });
  await c.ask("stop_kept", { id: ID });
  check("the one that stays can be stopped", all().length === 0 && nets().length === 0, `${all()} ${nets()}`);
  await c.ask("start", { id: ID });
  app = await c.app(ID);
  await ask("/kept/who");
  const volumes = await c.ask("volumes", { id: ID });
  check("their folders can be counted", JSON.stringify(volumes.map((v) => v.slice(0, 2))) === '[["kept","data"],["store","data"]]' && volumes[0][2] === 6, JSON.stringify(volumes));
  docker("stop", "-t", "0", other);
  other = null;
  await c.ask("forget", { id: ID });
  check("removing the app stops all of them, and leaves their folders", all().length === 0 && nets().length === 0 && readFileSync(join(c.live(ID), "services/kept/data/lines.txt"), "utf8") === "x\n", `${all()}`);
  await c.ask("add", { dir: join(process.cwd(), DIR) });
  const went = await c.ask("forget", { id: ID, volumes: true });
  check("unless someone wants those gone too", went === null && !existsSync(join(c.live(ID), "services")) && existsSync(c.live(ID)), JSON.stringify(went));
  check("its images go with it", docker("images", "-q", ...ours).length === 0);
} catch (e) {
  check("the test ran to its end", false, e.stack);
}
await c.stop();
if (other) docker("stop", "-t", "0", other);
for (const n of all()) docker("rm", "-f", n);
for (const n of nets()) docker("network", "rm", n);
for (const i of docker("images", ...ours, "--format", "{{.Repository}}:{{.Tag}}")) docker("image", "rm", "--force", i);
web.close();
udp.close();
finish();

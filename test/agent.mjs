// Containers as agents have them: with Cloudflare's own library, one image that the code doesn't name, and walls around
// them. Also their limits, time to finish, and a Docker that isn't there yet. It needs a running Docker engine, and stops
// and removes only its own.
import { execFileSync } from "node:child_process";
import { createSocket } from "node:dgram";
import { createServer } from "node:http";
import { connect, createServer as listen } from "node:net";
import { networkInterfaces } from "node:os";
import { join } from "node:path";
import { check, finish, host, sleep, temp, until } from "./lib.mjs";

const docker = (...args) => execFileSync("docker", args).toString().trim().split("\n").filter(Boolean);
const DIR = "test/agent", ID = "dev.example.agent", ours = ["--filter", `label=dev.cell.app=${ID}`];
const box = (kind) => docker("ps", "-q", ...ours, "--filter", `label=dev.cell.class=${kind}`)[0];
const engine = (process.env.DOCKER_HOST ?? docker("context", "inspect", "--format", "{{.Endpoints.docker.Host}}")[0]).replace("unix://", "");
if (docker("ps", "-aq", ...ours).length) throw new Error("containers of this test are there already. Remove them first");

// What a container shouldn't reach: servers on this computer, and another container.
const web = createServer((_, r) => r.end("REACHED")).listen(0, "0.0.0.0"), udp = createSocket("udp4");
udp.on("message", (_, a) => udp.send("REACHED", a.port, a.address)).bind(0, "0.0.0.0");
await Promise.all([web, udp].map((s) => s.listening ?? new Promise((r) => s.once("listening", r))));
const addresses = ["host.docker.internal", ...Object.values(networkInterfaces()).flat().filter((a) => a.family === "IPv4" && !a.internal).map((a) => a.address)];
let h, w, other;
const say = async (kind, name, what, given, port) => (await w.get(`/${kind}/${name}/${what}${port ? `/${port}` : ""}`, { method: "POST", body: given === undefined ? "" : JSON.stringify(given) })).json();
const log = async () => (await h.ask(`logs ${ID}`)).map((l) => l.text).join("\n");

try {
  // --- A Docker that starts later than Cell ---
  const late = join(temp, "late.sock"), usual = process.env.DOCKER_HOST;
  process.env.DOCKER_HOST = `unix://${late}`;
  h = await host(join(temp, "state"));
  usual ? process.env.DOCKER_HOST = usual : delete process.env.DOCKER_HOST;
  let r = await h.start(DIR);
  check("without Docker the app starts all the same", r.status?.state === "running", r.error);
  w = await h.window(ID);
  const off = await h.ask(`containers ${ID}`);
  check("and says what to do", /^This app runs containers, and Docker isn't running\. Start it, and the app goes on by itself\.$/.test(off.trouble) && off.engine === null && off.images.every((i) => i.built.state === "waiting"), off.trouble);
  check("its log too, once", (await log()).split("Docker isn't running").length === 2, await log());
  const none = await say("Agent", "a", "who");
  check("asking for a container fails at once then", /^Error: Container/.test(none.failed), JSON.stringify(none));
  const door = listen((from) => { const to = connect(engine); from.pipe(to).on("error", () => from.destroy()); to.pipe(from).on("error", () => to.destroy()); }).listen(late);
  let t = performance.now();
  const ready = await until(async () => (await h.ask(`containers ${ID}`)).images.every((i) => i.built.state === "ready"), 600);
  check("once Docker is there, its images are built with no one asking", ready, `${Math.round(performance.now() - t)} ms`);

  // --- Cloudflare's library ---
  t = performance.now();
  const first = await say("Agent", "a", "who");
  check("start() with no image named starts the class's own", first.port === 8080, `${JSON.stringify(first)}, ${Math.round(performance.now() - t)} ms`);
  check("a second port answers too", (await say("Agent", "a", "who", undefined, 8081)).port === 8081);
  const ws = new WebSocket(`${w.origin.replace("http", "ws")}/Agent/a`);
  const back = await new Promise((done) => { ws.onmessage = (m) => done(m.data); ws.onerror = () => done("no WebSocket"); ws.onopen = () => ws.send("hello"); });
  check("so does a WebSocket", back === "HELLO", back);
  const held = new Promise((done) => { ws.onclose = () => done("closed"); });

  // --- What it reaches ---
  const key = { authorization: "stand-in" };
  for (const scheme of ["http", "https"]) {
    const got = await say("Agent", "a", "get", { url: `${scheme}://models.internal/v1`, headers: key });
    check(`its worker answers ${scheme}:// for a name that exists nowhere else`, got.status === 200 && JSON.parse(got.text).key === "real" && JSON.parse(got.text).url === `${scheme}://models.internal/v1`, JSON.stringify(got));
  }
  const refused = [];
  for (const url of ["http://elsewhere.internal/", "https://elsewhere.internal/", "http://example.com/"]) refused.push(await say("Agent", "a", "get", { url }));
  check("and a name that it has no answer for is refused", refused.every((r) => !r.status || r.status >= 400), JSON.stringify(refused));
  other = docker("run", "-d", "--rm", "--entrypoint", "node", docker("images", "-q", ...ours)[0], "/server.js")[0];
  const near = docker("inspect", other, "--format", "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}")[0];
  const reached = async (kind) => {
    const tried = [...addresses.map((host) => [host, web.address().port]), [near, 8080]].map(async ([host, port]) => [`tcp ${host}`, await say(kind, "a", "tcp", { host, port, say: "GET / HTTP/1.0\r\n\r\n" })]);
    tried.push(...addresses.map(async (host) => [`udp ${host}`, await say(kind, "a", "udp", { host, port: udp.address().port })]));
    tried.push(...[...addresses, "127.0.0.1", "localhost"].map(async (host) => { const url = `http://${host}:${web.address().port}/`, r = await say(kind, "a", "get", { url }); return [`web ${host}`, { got: r.text?.includes("REACHED") }]; }));
    return (await Promise.all(tried)).filter(([, a]) => a.got).map(([what]) => what);
  };
  check("with no internet it doesn't reach this computer or another container", (await reached("Agent")).length === 0, await reached("Agent"));
  check("nor with internet", (await reached("Online")).length === 0, await reached("Online"));
  const here = `http://127.0.0.1:${web.address().port}/`, apart = await reached("Beside");
  check("nor one whose worker does", apart.length === 0 && (await say("Beside", "a", "worker", { url: here })) === "REACHED", apart.join());
  check("unless app.json says so for the container", (await reached("Near")).includes("tcp host.docker.internal") && (await reached("Near")).includes("udp host.docker.internal"), await reached("Near"));
  const beside = docker("ps", ...ours, "--format", "{{.Names}}").find((n) => n.includes(".Online-") && n.endsWith("-proxy")), { Args } = JSON.parse(docker("inspect", beside).join(""))[0];
  const back1 = await say("Online", "a", "tcp", { host: "host.docker.internal", port: +Args[Args.indexOf("--http-egress-port") + 1], say: `CONNECT 127.0.0.1:${web.address().port} HTTP/1.1\r\nhost: x\r\n\r\n` });
  check("it can't go round by asking workerd itself", !back1.got, JSON.stringify(back1));
  check("or the container beside it", !!(await say("Online", "a", "tcp", { host: "127.0.0.1", port: 39001 })).error);
  check("or take the walls down", (await say("Online", "a", "sh", "apk add iptables; ip link set eth0 down; nsenter -t 1 -n true && ip route add default via 1.1.1.1")).code !== 0 && (await reached("Online")).length === 0);
  const into = JSON.parse(docker("inspect", beside).join(""))[0].NetworkSettings.Networks, its = Object.values(into)[0].IPAddress;
  const script = `for (const port of [8080, 39001]) require("net").connect({ host: "${its}", port, timeout: 1500 }, () => { console.log("OPEN", port); process.exit(); }).on("error", () => {}).on("timeout", function () { this.destroy(); })`;
  check("another container doesn't reach it", docker("exec", other, "node", "-e", script).length === 0);

  // --- What it may have ---
  const limits = docker("inspect", box("web.Agent"), "--format", "{{.HostConfig.Memory}} {{.HostConfig.NanoCpus}} {{json .HostConfig.CapAdd}} {{.HostConfig.Privileged}} {{len .Mounts}}")[0];
  check("memory and processors are as app.json says", limits === `${200 << 20} 500000000 null false 0` || limits === `${200 << 20} 500000000 [] false 0`, limits);
  const mounted = await say("Mounts", "a", "fuse");
  check("a class that asks for it can mount with FUSE", mounted.opcode === 26, JSON.stringify(mounted));
  check("another can't", !!(await say("Agent", "a", "fuse")).error);
  const foreign = await say("Agent", "other", "foreign");
  check("an image that isn't the app's doesn't start", /failed to start/.test(foreign.failed) && /node:22-alpine, which isn't an image of this app/.test(await log()), JSON.stringify(foreign));

  // --- Docker goes away and comes back ---
  check("the WebSocket is open still", (await Promise.race([held, sleep(10, "open")])) === "open");
  ws.close();

  // --- Time to finish ---
  await say("Agent", "a", "busy", 2500);
  t = performance.now();
  await h.stop(ID);
  const took = performance.now() - t;
  check("a container has time to finish when the app stops", took > 2500 && took < 12_000, `${Math.round(took)} ms`);
  // The other one is from the same image, and so has its labels.
  check("and then none are left", docker("ps", "-aq", "--no-trunc", ...ours).every((c) => c === other));
  await h.start(DIR);
  w = await h.window(ID);
  check("its worker still answered it meanwhile", (await until(async () => { const r = await w.get("/Agent/notes/told").then((r) => r.json()); return typeof r === "string" && r; }, 20)) === "http://notes.internal/finished");
  await h.quit();
  door.close();
} catch (e) {
  check("the test ran to its end", false, e.stack);
  await h?.quit().catch(() => {});
}
if (other) docker("stop", "-t", "0", other);
for (const i of docker("images", ...ours, "--format", "{{.Repository}}:{{.Tag}}")) docker("image", "rm", "--force", i);
web.close();
udp.close();
finish();

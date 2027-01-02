// What Cell shows of an app's containers, in Chrome: with Docker away and back, and for an app from Git that gets them with
// an update. It needs a running Docker engine and Chrome, and removes only what it made.
import { execFileSync } from "node:child_process";
import { cpSync, readFileSync, writeFileSync } from "node:fs";
import { connect, createServer as listen } from "node:net";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { cell, check, finish, temp, until } from "./lib.mjs";
import { repos } from "./repos.mjs";

const docker = (...args) => execFileSync("docker", args).toString().trim().split("\n").filter(Boolean);
const engine = (process.env.DOCKER_HOST ?? docker("context", "inspect", "--format", "{{.Endpoints.docker.Host}}")[0]).replace("unix://", "");
const B = "dev.test.boxes", F = "dev.test.fetched", late = join(temp, "late.sock");
const images = (id) => docker("images", "--filter", `label=dev.cell.app=${id}`, "--format", "{{.Repository}}:{{.Tag}}");
const running = (id) => docker("ps", "-aq", "--filter", `label=dev.cell.app=${id}`);

// The example under another id, so that it's clear whose things these are.
const dir = join(temp, "boxes"), file = join(dir, "app.json");
cpSync("examples/containers", dir, { recursive: true });
const spec = JSON.parse(readFileSync(file));
spec.id = B;
writeFileSync(file, JSON.stringify(spec, null, 2));

const { env, repo } = repos(), c = cell("boxes", { ...env, DOCKER_HOST: `unix://${late}` });
let p, door;
try {
  await c.start(dir);
  p = await browse(c.p.address);
  const notice = () => p.run(() => document.querySelector("#problem .trouble, #head .trouble")?.innerText ?? null);
  const said = "This app runs containers, and Docker isn't running. Start it, and the app goes on by itself.";
  check("with Docker away, the app shows with a word about it above", await p.until("notice", async () => (await notice()) === said && await p.run(() => document.querySelector("#frames iframe:not(.away)") !== null)), await notice());
  await p.picture("docker-away");
  const lies = () => p.run(() => { const a = document.querySelector("#problem .trouble").getBoundingClientRect(), b = document.querySelector("#frames iframe:not(.away)").getBoundingClientRect(); return a.bottom <= b.top + 1; });
  check("and the app doesn't lie over that", await p.until("below", lies));
  check("a command says it too", (await c.cli("status")).out.includes(said));
  await p.tab("containers");
  const live = () => p.run(() => document.querySelector("#live")?.innerText.replace(/\s+/g, " "));
  check("its images wait", await p.until("waits", async () => /base Not built yet/.test(await live())), await live());

  door = listen((from) => { const to = connect(engine); from.pipe(to).on("error", () => from.destroy()); to.pipe(from).on("error", () => to.destroy()); }).listen(late);
  check("once Docker runs, that goes away by itself", await p.until("ready", async () => /Docker runs, and Cell uses it.*base Ready/.test(await live()) && (await notice()) === null, 30_000), await live());

  const ask = await c.app(B), box = (what, body = "") => ask(`/box/one/${what}`, { method: "POST", body });
  await box("run", "echo kept > note.txt");
  check("what runs shows, with its memory", await p.until("runs", async () => /Running Box [0-9a-f]{12} Since .* MB of memory/.test(await live())), await live());
  await box("keep");
  check("so does what it saved", await p.until("saved", async () => /Saved Box Saved .* of its own/.test(await live())), await live());
  await p.picture("containers");
  await p.run(() => document.querySelector("#live").scrollIntoView());
  await p.picture("containers-live");

  // A limit, and another class that gets one.
  await p.fill("[data-key='c/web/Box/memory']", "256");
  await p.fill("[data-key='c/web/Box/grace']", "30");
  await p.choose("[data-key='c/web/Box/network']", "all");
  await p.choose("[data-key='c/web/Box/network']", "public");
  const pid = async () => (await c.ask("apps"))[0].status.pid, before = await pid();
  await p.click("Save and restart");
  const wrote = await until(() => { const it = JSON.parse(readFileSync(file)).workers.web.objects.Box.container; return it.memory && it; }, 50) ?? {};
  check("limits go into app.json", wrote.memory === 256 && wrote.grace === 30 && !("cpus" in wrote) && !("fuse" in wrote) && !("network" in wrote), JSON.stringify(wrote));
  await until(async () => ![before, undefined].includes(await pid()));
  await (await c.app(B))("/box/one/look", { method: "POST", body: "" });
  const id = docker("ps", "-q", "--filter", `label=dev.cell.app=${B}`, "--filter", "label=dev.cell.class")[0], most = docker("inspect", id, "--format", "{{.HostConfig.Memory}}")[0];
  check("and hold for the next container", most === `${256 << 20}`, most);

  // It has 30 seconds to finish, and this one doesn't hear that it should.
  await p.click("Stop");
  check("while containers finish, it says so", await p.sees("Its containers finish what they're doing first, until"));
  await p.picture("finishing");
  const t = performance.now();
  await p.click("Stop now");
  check("and someone can stop waiting", await p.until("stopped", async () => (await c.status(B)) === "stopped", 10_000) && running(B).length === 0, `${Math.round(performance.now() - t)} ms`);

  await p.tab("containers");
  check("what it saved is there when it's stopped", await p.until("saved", async () => /Saved Box Saved/.test(await live())), await live());
  await p.click("css:#live [aria-label^='Delete what Box saved']");
  await p.click("Delete");
  check("and can be deleted", await p.until("gone", async () => !/Saved Box/.test(await live())) && images(B).every((i) => !i.startsWith("workerd")), images(B));

  // A class that has none yet.
  await p.run(() => document.querySelector("#scroll").scrollTo(0, 0));
  await p.click("Remove the container of Box");
  await p.tab("workers");
  await p.click("Add a container to Box");
  check("a class can be given one", await p.until("its fields", () => p.run(() => document.querySelector("[data-part=containers] [data-key='c/web/Box/image/file']")?.value === "Dockerfile")));
  await p.click("Discard");

  // From Git: an update that brings containers.
  const app = (more) => JSON.stringify({ id: F, name: "Fetched", compatibilityDate: "2026-12-01", workers: { web: { main: "web.js", objects: { Room: more } } } });
  const page = 'import { DurableObject } from "cloudflare:workers"; export class Room extends DurableObject {} export default { fetch: () => Response.json({ version: VERSION }) };';
  const one = repo("fetched"), put = (version, more, files = {}) => one.put({ "app.json": app(more), "web.js": page.replace("VERSION", version), ...files }, `v${version}.0.0`);
  put(1, {});
  const look = async (command, args) => ({ job: `job${args.n}`, ...(await c.ask(command, { job: `job${args.n}`, ...args })) });
  let got = await look("git_look", { n: 1, address: one.bare });
  await c.ask("git_install", { job: got.job, folder: "", with: [], agreed: false });
  await c.ask("start", { id: F });
  check("an app from Git runs", (await (await c.app(F))("/")).version === 1);
  put(2, { container: { image: { dockerfile: "../outside/Dockerfile" } } });
  got = await look("git_look_update", { n: 2, id: F });
  let r = await c.ask("git_update", { job: got.job, id: F, agreed: true });
  check("a Dockerfile outside of its repository is refused", /there is no|leads out of/.test(r?.error), r?.error);
  put(3, { container: { image: { dockerfile: "Dockerfile" }, network: "all" } }, { Dockerfile: "FROM node:22-alpine\nRUN exit 3\n" });
  got = await look("git_look_update", { n: 3, id: F });
  check("an update that brings containers says so", got.grown?.[0].startsWith("It runs Linux containers on this computer, with Docker.") && got.grown[1]?.startsWith("Its containers can reach this computer and your local network"), got.grown ?? got.error);
  r = await c.ask("git_update", { job: got.job, id: F, agreed: false });
  check("and waits for a yes", /has to agree first/.test(r?.error), r?.error);
  got = await look("git_look_update", { n: 4, id: F });
  r = await c.ask("git_update", { job: got.job, id: F, agreed: true });
  check("one whose image can't be built changes nothing", /The image of Room can't be built/.test(r?.error) && /exit code: 3/.test(r.error) && (await (await c.app(F))("/")).version === 1, r?.error);
  put(4, { container: { image: { dockerfile: "Dockerfile" } } }, { Dockerfile: `FROM node:22-alpine\nRUN sleep 3 # ${Date.now()}, or Docker has it already\n` });
  got = await look("git_look_update", { n: 5, id: F });
  const going = c.ask("git_update", { job: got.job, id: F, agreed: true }), old = await c.app(F);
  let served = 0, over = false;
  going.then(() => { over = true; });
  for (let i = 0; i < 20 && !over; i++) { if ((await old("/").catch(() => ({}))).version === 1) served++; await new Promise((r) => setTimeout(r, 100)); }
  r = await going;
  check("the version before it runs on while the image is built", r === null && served >= 15 && (await (await c.app(F))("/")).version === 4, r?.error ?? `${served} answers`);
  check("and its image is ready then", images(F).length === 1, images(F));
  await c.ask("forget", { id: F });
  check("removing the app removes that", images(F).length === 0, images(F));
} catch (e) {
  check("the test ran to its end", false, e.stack);
}
await p?.leave();
await c.stop();
check("quitting leaves no container", running(B).length + running(F).length === 0);
door?.close();
for (const id of [B, F]) for (const i of images(id)) docker("image", "rm", "--force", i);
finish();

// What Cell shows of an app's own containers, in Chrome: what one gets before it's added, how it is, one that stays up, and
// what goes when the app is removed. It needs a running Docker engine and Chrome, and removes only what it made.
import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { cell, check, finish, temp, until } from "./lib.mjs";

const docker = (...args) => execFileSync("docker", args).toString().trim().split("\n").filter(Boolean);
const ID = "dev.test.beside", ours = ["--filter", `label=dev.cell.app=${ID}`], up = () => docker("ps", "-aq", ...ours).length;
const source = join(temp, "source"), dir = join(source, "beside"), file = join(dir, "app.json");
mkdirSync(source);
cpSync("test/standing", dir, { recursive: true });
const spec = { ...JSON.parse(readFileSync(file)), id: ID, name: "Beside" };
delete spec.services.lines; delete spec.workers.web.bindings.LINES; delete spec.services.store.container.env.KEY;
spec.services.store.container.ports = { 18081: 8081 };
writeFileSync(file, JSON.stringify(spec, null, 2));

const c = cell("beside");
let p;
try {
  await c.start();
  await c.ask("add_source", { dir: source });
  p = await browse(c.p.address);
  await p.click("Browse the marketplace");
  await p.click("Install Beside");
  check("before it's added, it says what its containers get", await p.sees("other programs on this computer can use its port 18081") && await p.sees("it stays up when the app stops and Cell quits"));
  await p.picture("beside-ask");
  await p.click("css:dialog .ui-main");
  await p.click("Open Beside");
  await p.tab("containers");
  const live = () => p.run(() => document.querySelector("#live")?.innerText.replace(/\s+/g, " "));
  check("its containers show, and run", await p.until("run", async () => /kept image\/Dockerfile Running Since .*store image\/Dockerfile Running/.test(await live()), 60_000), await live());
  await p.picture("beside");
  await p.run(() => document.querySelector("#live").scrollIntoView());
  await p.picture("beside-live");

  // Its settings.
  await p.fill("[data-key='s/kept/grace']", "5");
  await p.click("Add variable to kept");
  await p.fill("[data-key='s/kept/env/NAME']", "Ada");
  await p.click("Save and restart");
  const wrote = await until(() => { const it = JSON.parse(readFileSync(file)).services.kept.container; return it.grace && it; }, 50) ?? {};
  check("changes go into app.json", wrote.grace === 5 && wrote.env?.NAME === "Ada" && wrote.keep === true && !("network" in wrote), JSON.stringify(wrote));
  const inside = () => { try { return docker("exec", docker("ps", "-q", ...ours, "--filter", "label=dev.cell.service=kept", "--filter", "label=dev.cell.grace")[0], "printenv", "NAME")[0]; } catch { return null; } };
  check("and make a new container, in place of the one that stayed", await until(() => inside() === "Ada", 200));
  await p.until("runs again", async () => /kept image\/Dockerfile Running/.test(await live()), 30_000);

  await p.run(() => document.querySelector("#scroll").scrollTo(0, 0));
  await p.click("Stop");
  check("once the app is stopped, it says what stays up", await p.sees("kept stays up, in Docker."), await p.run(() => document.querySelector("#head").innerText));
  await p.picture("beside-stays");
  await until(async () => (await c.status(ID)) === "stopped");
  check("so does the list of apps", await p.until("side", () => p.run(() => document.querySelector("[data-memory='dev.test.beside']").textContent === "1 container")));
  await p.click("css:[data-page=settings]");
  check("and Cell's settings", await p.sees("Containers that stay up") && await p.sees("Beside, from image/Dockerfile"));
  await p.picture("beside-settings");
  await p.click("Stop kept of Beside");
  check("where it can be stopped", await until(() => up() === 0) && await p.until("gone", () => p.run(() => !document.body.innerText.includes("Containers that stay up"))), up());

  await c.ask("start", { id: ID });
  await until(async () => (await c.ask("containers", { id: ID })).beside.every((b) => b.now.state === "running"), 200);
  await p.click("css:[data-app='dev.test.beside']");
  await p.tab("containers");
  await p.run(() => document.querySelector("#scroll").scrollTo(0, 0));
  await p.click("Remove");
  check("removing it asks about what they keep", await p.sees("Also delete what its containers keep") && await p.sees("kept and store"));
  await p.picture("beside-remove");
  await p.click("css:dialog [data-key='remove/volumes']");
  await p.click("css:dialog .ui-main");
  check("and deletes it after a yes", await until(() => up() === 0 && !existsSync(join(c.live(ID), "services")), 300), `${up()}`);
} catch (e) {
  check("the test ran to its end", false, e.stack);
}
await p?.leave();
await c.stop();
for (const n of docker("ps", "-aq", ...ours)) docker("rm", "-f", n);
for (const n of docker("network", "ls", "-q", ...ours)) docker("network", "rm", n);
for (const i of docker("images", ...ours, "--format", "{{.Repository}}:{{.Tag}}")) docker("image", "rm", "--force", i);
finish();

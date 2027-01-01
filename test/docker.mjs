// Two worktrees of one app, each in a container of its own, in one browser. It needs Docker, Chrome and
// chromedriver. CELL_IMAGE names an image that's built already.
import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, cpSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { check, finish, sleep, temp } from "./lib.mjs";

const docker = (...args) => execFileSync("docker", args, { encoding: "utf8" }).trim();
const image = process.env.CELL_IMAGE ?? "cell:test";
if (!process.env.CELL_IMAGE) execFileSync("docker", ["build", "-t", image, "."], { stdio: "inherit" });
const made = [];
const names = ["feature-a", "feature-b"].map((n) => `${n}-${process.pid}`);
const PORTS = [4461, 4462];

/** The chat example as one branch has it: with other words in its page. */
const worktree = (name, says) => {
  const dir = join(temp, name), page = join(dir, "src/page.html");
  cpSync("examples/chat", dir, { recursive: true });
  for (const d of [temp, dir]) chmodSync(d, 0o755);
  writeFileSync(page, readFileSync(page, "utf8").replace("Say something", says));
  return dir;
};
const run = (i, dir) => {
  made.push(names[i]);
  docker("run", "-d", "--name", names[i], "-p", `127.0.0.1:${PORTS[i]}:${PORTS[i]}`, "-v", `${dir}:/app`, image, "/app", "--port", String(PORTS[i]), "--name", names[i]);
};
const address = async (name) => { for (let i = 0; i < 100; i++) { const at = /http:\S+/.exec(docker("logs", name)); if (at) return at[0]; await sleep(100); } };
const say = (p, text) => p.inside(async () => { await p.css("form input"); await p.run((t) => { const i = [...document.querySelectorAll("form input")].at(-1); i.value = t; i.form.requestSubmit(); }, text); await p.sees(text); });

let p;
try {
  run(0, worktree("a", "Say it in branch A"));
  run(1, worktree("b", "Say it in branch B"));
  const [a, b] = [await address(names[0]), await address(names[1])];
  check("each container says where it is", a?.startsWith(`http://cell.localhost:${PORTS[0]}/#`) && b?.startsWith(`http://cell.localhost:${PORTS[1]}/#`), docker("logs", names[0]));
  check("with nothing there that could draw a window", !/gtk|webkit/i.test(docker("exec", names[0], "sh", "-c", "ls /usr/lib/*-linux-gnu")));
  p = await browse(a);
  const words = () => p.run(() => [...document.querySelectorAll("input")].map((i) => i.placeholder).join());
  check("a browser shows the first worktree's app", await p.sees("1 running", 20000) && (await p.inside(async () => { await p.css("form input"); return words(); })).includes("branch A"));
  await say(p, "hello from A");
  const first = (await p.tabs())[0];
  await p.run((to) => void window.open(to, "_blank", "noopener"), b);
  await p.until("a tab", async () => (await p.tabs()).length === 2);
  const second = (await p.tabs()).find((t) => t !== first);
  await p.to(second);
  check("and the second one's beside it, as its own code has it", await p.sees("1 running", 20000) && (await p.inside(async () => { await p.css("form input"); return words(); })).includes("branch B"));
  await say(p, "hello from B");
  check("with its own data", !(await p.inside(() => p.text())).includes("hello from A"));
  await p.picture("docker-b");
  await p.to(first);
  await say(p, "and again");
  check("the first one goes on meanwhile", (await p.inside(() => p.text())).includes("hello from A"));

  check("the command works in there", /1 app running:\s+Chat/.test(docker("exec", names[0], "cell", "status")), docker("exec", names[0], "cell", "status"));
  docker("exec", names[0], "cell", "/examples/files");
  check("and gives it one more app", await p.sees("2 running"));
  const other = spawnSync("docker", ["exec", names[0], "node", "-e", `fetch("http://127.0.0.1:${PORTS[0]}/api/apps", { method: "POST" }).then((r) => console.log(r.status))`], { encoding: "utf8" });
  check("nothing in there gets in without the token", other.stdout.trim() === "401", other.stdout + other.stderr);
  check("it doesn't run as root", docker("exec", names[0], "id", "-u") !== "0");

  const from = Date.now();
  docker("stop", "-t", "30", names[0]);
  const code = docker("inspect", "-f", "{{.State.ExitCode}}", names[0]);
  check("docker stop ends it cleanly", code === "0" && Date.now() - from < 15000, `code ${code}, ${Date.now() - from} ms`);
  docker("start", names[0]);
  check("started again, it has the same address, apps and data", await p.sees("2 running", 30000) && await p.inside(() => p.sees("hello from A")), await p.text());
  await p.to(second);
  check("and the other container never noticed", await p.inside(() => p.sees("hello from B")));
} catch (e) {
  await p?.picture("failure").catch(() => {});
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
}
await p?.leave();
for (const name of made) { if (process.env.VERBOSE) console.log(docker("logs", name)); docker("rm", "-f", "-v", name); }
finish();

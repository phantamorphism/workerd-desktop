// What the manager shows of the things that happen by themselves, in Chrome: schedules, an app that falls over, and starting at login.
import { spawn, spawnSync } from "node:child_process";
import { cpSync, existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { check, core as coreProgram, coreEnv, finish, serve, sleep, temp, tree } from "./lib.mjs";

const copy = (name) => { const dir = join(temp, name); cpSync(`test/${name}`, dir, { recursive: true }); return dir; };
let core, p;
try {
  const env = coreEnv("platform"), dir = copy("clock");
  core = await serve(env, dir);
  p = await browse(core.address);
  await p.until("the app runs", () => p.run(() => document.querySelector("#side [data-state=running]") !== null));

  // Schedules.
  await p.tab("workers");
  const going = (cron) => p.run((cron) => document.querySelector(`.going[data-schedule="${cron}"]`)?.innerText.replace(/\s+/g, " "), cron);
  check("each schedule shows when it's next", await p.until("next", async () => /^Next .*\d\d:\d\d.* Run now$/.test(await going("* * * * *")) && /^Next /.test(await going("30 2 * * *"))), await going("* * * * *"));
  const half = await p.run(() => { const el = document.querySelector("[data-key='web/main']"); el.focus(); el.value = "src/half"; return true; });
  await p.run(() => document.querySelector(".going[data-schedule='0 0 1 1 *'] button").click());
  check("Run now runs it, and says when that was", await p.until("last", async () => /Last .*\d\d:\d\d/.test(await going("0 0 1 1 *"))), await going("0 0 1 1 *"));
  check("what someone types meanwhile stays", half && (await p.run(() => document.querySelector("[data-key='web/main']").value)) === "src/half");
  await p.run(() => { document.querySelector("[data-key='web/main']").value = "src/web.js"; });
  await p.run(() => document.querySelector(".going[data-schedule='30 2 * * *'] button").click());
  check("a failure shows too", await p.until("failed", async () => /Failed .*\d\d:\d\d/.test(await going("30 2 * * *"))), await going("30 2 * * *"));
  await p.run(() => document.querySelector(".going").closest("section").querySelector("h4").scrollIntoView());
  await p.picture("schedules");
  await p.click("Add schedule to late");
  await p.css("[data-key='late/s/1/cron']");
  check("a new one starts as every hour", (await p.run(() => document.querySelector("[data-key='late/s/1/cron']").value)) === "0 * * * *");
  await p.fill("[data-key='late/s/1/cron']", "0 25 * * *");
  check("a mistake in it is explained", await p.sees("app.json, workers.late.schedules[1].cron: 25 isn't an hour from 0 to 23"));
  await p.fill("[data-key='late/s/1/cron']", "*/5 * * * *");
  await p.choose("[data-key='late/s/1/missed']", "Wait for the next");
  await p.click("Save and restart");
  check("saved, it has a next time", await p.until("next", async () => /^Next /.test((await going("*/5 * * * *")) ?? "")));
  const saved = JSON.parse(readFileSync(join(dir, "app.json"))).workers.late.schedules;
  check("app.json says it in the same words", JSON.stringify(saved) === '[{"cron":"30 2 * * *"},{"cron":"*/5 * * * *","missed":"skip"}]', JSON.stringify(saved));
  check("how the others went is still known", /Failed/.test(await going("30 2 * * *")));

  // An app that falls over.
  await p.click("css:#side [data-app]");
  const workerd = () => tree(core.pid).find((t) => t.args.includes("--control-fd"))?.pid, before = workerd();
  process.kill(before, "SIGKILL");
  check("an app that fell over says that it's coming back", await p.sees("It starts again by itself in a moment"));
  check("and is back", await p.until("running", () => p.run(() => document.querySelector("#side [data-state=running]") !== null)) && workerd() !== before);

  // Starting with the computer.
  const login = coreEnv("login", { XDG_CONFIG_HOME: join(temp, "config") });
  const first = spawn(coreProgram, ["serve-login"], { env: login, stdio: ["ignore", "pipe", "inherit"] }), ended = new Promise((r) => first.on("exit", r));
  await new Promise((r) => first.stdout.once("data", r));
  const say = (command) => spawnSync(coreProgram, [command], { env: login, encoding: "utf8" });
  check("the core that starts at login opens no port", say("status").stdout.includes("In a browser: not now"));
  await sleep(11500);
  check("and stays, with nothing to do", first.exitCode === null);
  check("a second one has nothing to do, and that's no error", say("serve-login").status === 0);
  say("stop");
  check("stopping it is no crash, so the system leaves it", (await ended) === 0);
  await p.click("css:[data-page=settings]");
  await p.css("[data-key='set/login']");
  const box = () => p.run(() => { const e = document.querySelector("[data-key='set/login']"); return [e.checked, e.disabled]; });
  if (existsSync("/run/systemd/system")) check("starting at login is off until someone turns it on", String(await box()) === "false,false");
  else check("without systemd the settings say that it can't start at login", String(await box()) === "false,true" && await p.sees("This computer has no systemd"));
  await p.run(() => document.querySelector("[data-key='set/login']").scrollIntoView({ block: "center" }));
  await p.picture("login");
} catch (e) {
  check("the test ran to its end", false, e.stack);
}
await p?.leave();
core?.kill("SIGTERM");
await core?.code;
await sleep(100);
finish();

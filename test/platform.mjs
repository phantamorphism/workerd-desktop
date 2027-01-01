// What the manager shows of the things that happen by themselves, in Chrome: schedules, an app that falls over, and starting at login.
import { spawn, spawnSync } from "node:child_process";
import { cpSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { get, request } from "node:http";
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

  // Queues and topics.
  const queue = copy("queue"), follower = copy("follower");
  const ask = (command, args) => p.run(async (command, args) => {
    const r = await fetch(`/api/${command}`, { method: "POST", body: JSON.stringify(args), headers: { authorization: `Bearer ${localStorage.getItem("token")}` } });
    return r.json();
  }, command, args);
  await ask("open", { dir: queue });
  await p.sees("nothing");
  await p.tab("queues");
  const holds = (name) => p.run((name) => document.querySelector(`.inside[data-name="${name}"]`)?.innerText.replace(/\s+/g, " "), name);
  check("an empty queue says so", await p.until("empty", async () => /^Empty/.test(await holds("main") ?? "")), await holds("main"));
  const send = async (what) => {
    const { host, path } = await ask("way_in", { id: "dev.example.queue", path: "/" });
    const at = `http://127.0.0.1:${new URL(core.address).port}`, headers = { host: `${host}:${new URL(core.address).port}` };
    const cookie = await new Promise((done) => get(at + path, { headers }, (r) => { r.resume(); done(r.headers["set-cookie"][0].split(";")[0]); }));
    await new Promise((done) => request(at, { method: "POST", headers: { ...headers, cookie } }, (r) => { r.resume().on("end", done); }).end(JSON.stringify(what)));
  };
  await send({ to: "FOUND", all: [{ body: 1 }, { body: 2 }] });
  check("a topic shows its events", await p.until("events", async () => /^2 events kept, .*number 2$/.test(await holds("found"))), await holds("found"));
  await send({ to: "MAIN", body: "later", options: { delaySeconds: 600 } });
  check("and a queue what waits", await p.until("waiting", async () => /^1 waiting · 1 for later/.test(await holds("main"))), await holds("main"));
  await p.click("Empty main");
  await p.click("Delete");
  check("which can be deleted", await p.until("gone", async () => /^Empty/.test(await holds("main"))), await holds("main"));
  // One that only keeps what failed gets it, and gives it back.
  await p.choose("[data-key='q/lost/consumer']", "");
  await p.fill("[data-key='q/main/maxRetries']", "0");
  await p.fill("[data-key='q/main/name']", "first");
  await p.click("Save and restart");
  await p.until("again", async () => /^Empty/.test(await holds("first") ?? ""));
  const saved2 = JSON.parse(readFileSync(join(queue, "app.json")));
  check("a new name goes everywhere", saved2.workers.web.bindings.MAIN.queue === "first" && JSON.stringify(saved2.queues.lost) === "{}" && saved2.queues.first.maxRetries === 0, JSON.stringify(saved2.queues.first));
  await send({ to: "MAIN", body: { do: "never" } });
  check("what failed for the last time is set aside", await p.until("lost", async () => /^1 waiting .*Send back/.test(await holds("lost"))), await holds("lost"));
  await p.picture("queues");
  await p.click("Send back what's in lost");
  check("and goes back when asked", await p.until("back", async () => /Last failed/.test(await holds("first")) && /^1 waiting/.test(await holds("lost"))));
  await ask("open", { dir: follower });
  await p.sees("nothing", 300);
  await p.tab("queues");
  check("a queue can follow another app's topic", await p.until("place", async () => /Is at event 2/.test(await holds("old") ?? "")) && (await p.run(() => document.querySelector("[data-key='q/old/topic']").selectedOptions[0].textContent)) === "found, from Queue", await holds("old"));
  // Jobs.
  const job = copy("job");
  const slower = JSON.parse(readFileSync(join(job, "app.json")));
  slower.jobs.busy.command[2] = "20";
  writeFileSync(join(job, "app.json"), JSON.stringify(slower));
  await ask("open", { dir: job });
  await p.sees("nothing", 300);
  await p.tab("services");
  const last = (name) => p.run((name) => document.querySelector(`[data-runs="${name}"]`)?.innerText.replace(/\s+/g, " "), name);
  check("a job that never ran says so", await p.until("none", async () => (await last("busy")) === "No runs yet"), await last("busy"));
  const at = (await ask("apps", {})).find((a) => a.id === "dev.example.job").status.port, create = (name, what) => fetch(`http://127.0.0.1:${at}/${name}/create`, { method: "POST", body: JSON.stringify(what) }).then((r) => r.json());
  await create("WORK", { id: "one", args: ["upper", "1.5"], files: { "in/words.txt": "x" } });
  check("a run shows how far it is", await p.until("half", async () => /^Running one half way Stop/.test(await last("work"))), await last("work"));
  check("and how it ended", await p.until("done", async () => /^Done one .*after 2 s$/.test(await last("work"))), await last("work"));
  for (const id of ["a", "b", "c"]) await create("BUSY", { id });
  await create("WORK", { id: "two", args: ["fail"] });
  await p.until("waits", async () => /Waiting its turn c/.test(await last("busy")));
  await p.run(() => document.querySelector("[data-job='work']").scrollIntoView());
  await p.picture("jobs");
  await p.click("Stop the run c");
  check("one can be stopped", await p.until("stopped", async () => /^Stopped c/.test(await last("busy"))), await last("busy"));
  check("a failure says why", /^Failed two it ended with code 3/.test(await last("work")), await last("work"));
  await p.fill("[data-key='j/small/args']", '["-c", "pass now"]');
  await p.fill("[data-key='j/work/name']", "made");
  await p.click("Save and restart");
  await p.until("again", async () => (await last("made")) !== undefined);
  const saved3 = JSON.parse(readFileSync(join(job, "app.json")));
  check("an argument with a space stays one", JSON.stringify(saved3.jobs.small.command) === '["python3","-c","pass now"]' && saved3.workers.web.bindings.WORK.job === "made", JSON.stringify(saved3.jobs.small.command));
  await p.click("css:[data-tab=storage]");
  check("Storage counts the runs and queues", await p.sees("2\u00a0runs") || await p.sees("3\u00a0runs") && await p.sees("Queues and topics"));

  // A folder of files.
  await ask("open", { dir: copy("site") });
  await p.click("css:#side [data-app='dev.example.site']");
  await p.until("it shows", () => p.run(() => document.querySelector("#frames iframe:not(.away)") !== null));
  let page;
  await p.until("its page", async () => page = await p.inside(() => p.run(() => { const el = document.querySelector("h1"); return el?.textContent === "From a module" && getComputedStyle(el).fontFamily.startsWith("Own") && performance.getEntriesByType("resource").map((r) => `${new URL(r.name).pathname} ${r.responseStatus}`).join(); })));
  check("a page gets its script, its style and its font from there", /style.css 200/.test(page) && /parts.js 200/.test(page) && /fonts\/own.woff2 200/.test(page), page);
  await p.tab("workers");
  await p.css("[data-key='web/assets']");
  check("the folders are in the form", await p.run(() => document.querySelector("[data-key='web/assets']").value === "public" && document.querySelector("[data-key='docs/none']").innerText.includes("404.html")));
  await p.picture("assets");
  await p.fill("[data-key='web/assets']", "pages");
  await p.click("Save and restart");
  check("one that isn't there is explained", await p.sees("there is no folder pages"));
  await p.click("css:#side [data-app='dev.example.clock']");
  await ask("forget", { id: "dev.example.job" });
  await ask("forget", { id: "dev.example.site" });
  await ask("forget", { id: "dev.example.follower" });
  await ask("forget", { id: "dev.example.queue" });
  await p.go("about:blank");
  await p.go(core.address);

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

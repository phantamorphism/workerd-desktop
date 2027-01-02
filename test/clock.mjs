// Schedules, and an app that falls over: real runs at real times, so this waits for a minute to pass.
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, finish, host, sleep, temp } from "./lib.mjs";

const C = "dev.example.clock", state = join(temp, "clock"), file = join(state, C, "schedules.json");
const until = async (test, tries = 100) => { for (let i = 0; i < tries; i++) { const it = await test(); if (it) return it; await sleep(100); } return null; };
const MIN = 60_000;
let h = await host(state);
const shown = async (worker, cron) => (await h.ask(`schedules ${C}`)).find((s) => s.worker === worker && s.cron === cron);
const ended = (worker, cron, than = 0) => until(async () => { const s = await shown(worker, cron); return !s.running && s.last?.started > than && s; });

// One of them runs on the minute, and the checks before that one take a few seconds.
const left = MIN - (Date.now() % MIN);
if (left < 15_000) await sleep(left + 1000);

try {
  let r = await h.start("test/clock");
  check("an app with schedules starts", r.status?.state === "running", r.error);
  let w = await h.window(C), t = Date.now();
  const first = await shown("web", "* * * * *");
  check("it knows when each runs next", first.next > t && first.next <= t + MIN && first.next % MIN === 0 && first.last === null);
  const year = await shown("web", "0 0 1 1 *");
  check("also once a year", new Date(year.next).toISOString().endsWith("-01-01T00:00:00.000Z"), new Date(year.next).toISOString());

  await h.ask(`run ${C} web 0_0_1_1_*`);
  let s = await ended("web", "0 0 1 1 *");
  check("run now calls scheduled()", (await w.json("/"))[0]?.cron === "0 0 1 1 *" && s.last.failed === undefined && s.next === year.next);
  await w.json("/", "throw");
  t = Date.now();
  await h.ask(`run ${C} web 0_0_1_1_*`);
  s = await ended("web", "0 0 1 1 *", t - 1);
  check("a run that throws says so", s.last.failed === "the worker threw an error", s.last.failed);
  check("and isn't tried again when someone asked for it", s.next === year.next);
  await h.ask(`run ${C} late 30_2_*_*_*`);
  s = await ended("late", "30 2 * * *");
  const said = (await h.ask(`logs ${C}`)).map((l) => l.text);
  check("so does a worker without scheduled()", s.last.failed !== undefined && said.some((l) => l.includes("Did you remember to export a scheduled()")));
  check("the log has the error itself", said.includes("Uncaught Error: as the test asked") && !said.some((l) => /info:|^stack:/.test(l)));
  await w.json("/", "slow");
  await h.ask(`run ${C} web 0_0_1_1_*`);
  check("a run never overlaps itself", /runs already/.test((await h.ask(`run ${C} web 0_0_1_1_*`)).error) && (await shown("web", "0 0 1 1 *")).running);
  await ended("web", "0 0 1 1 *", s.last.started);

  // On time, and again after a failure.
  await w.json("/", "throw");
  const due = (await shown("web", "* * * * *")).next;
  await sleep(due - Date.now() + 2800);
  const ran = (await shown("web", "* * * * *")).last, all = (await w.json("/")).filter((x) => x.cron === "* * * * *" && x.time === due);
  s = await shown("web", "* * * * *");
  check("it runs at its time, and again 2 s after it failed", all.length === 2 && s.last.tries === 2, `${all.length} runs, the second ${ran.started - due} ms after the first was due`);
  check("for the same time", s.last.scheduled === due);
  await w.json("/", "stop");
  await sleep(4200);
  const stopped = (await w.json("/")).filter((x) => x.time === due).length;
  await sleep(1000);
  check("noRetry() is the end of it", stopped === 1 && (await shown("web", "* * * * *")).next === due + MIN);

  // Missed while it was off.
  await w.json("/", "");
  await h.quit();
  const kept = JSON.parse(readFileSync(file));
  const long = Date.now() - 3 * 24 * 60 * MIN;
  for (const k of Object.values(kept)) k.next = long;
  writeFileSync(file, JSON.stringify(kept));
  h = await host(state);
  await h.start("test/clock");
  w = await h.window(C);
  s = await until(async () => { const x = await shown("late", "30 2 * * *"); return x.last?.started > due && x; });
  const night = new Date(s.last.scheduled);
  check("a run that was missed comes once when the app is back, for the last time", night.getUTCHours() === 2 && night.getUTCMinutes() === 30 && Date.now() - night < 24 * 60 * MIN, night.toISOString());
  await sleep(300);
  check("or not, if app.json says so", !(await w.json("/")).some((x) => x.cron === "0 0 1 1 *"));

  // An app that falls over.
  const kill = async () => process.kill((await h.ask(`status ${C}`)).status.pid, "SIGKILL");
  const is = (state) => until(async () => { const s = (await h.ask(`status ${C}`)).status; return s.state === state && s; });
  await kill();
  s = await is("failed");
  check("an app that falls over says when it's back", s.again - Date.now() > 0 && s.again - Date.now() <= 1000, `${s.again - Date.now()} ms`);
  check("and comes back by itself", (await is("running")) !== null);
  check("with its schedules", (await shown("web", "* * * * *")).next > Date.now());
  await kill();
  s = await is("failed");
  check("the next pause is longer", s.again - Date.now() > 1000 && s.again - Date.now() <= 2000, `${s.again - Date.now()} ms`);
  await h.stop(C);
  await sleep(2300);
  check("Stop is the end of it", (await h.ask(`status ${C}`)).status.state === "stopped");
  await h.start("test/clock");
  await kill();
  await is("failed");
  await h.start("test/clock");
  check("starting it by hand needs no wait", (await h.ask(`status ${C}`)).status.state === "running");
  await sleep(1200);
  check("and nothing starts it twice", !JSON.stringify(await h.ask(`logs ${C}`)).includes("already running"));
} catch (e) {
  check("no surprises", false, e.stack);
}
await h.quit();
finish();

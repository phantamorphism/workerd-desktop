// Cell updates itself: it finds what's newer, leaves a clone with work in it alone, switches, and puts back what
// doesn't start. No screen and no webview. test/clone.mjs has the repo.
import { spawnSync } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { createServer } from "node:net";
import { dirname, join, resolve } from "node:path";
import { app, ask, clone, count, data, env, git, hold, home, push, ruined, until } from "./clone.mjs";
import { check, corePid, coreTree, finish, gone, temp } from "./lib.mjs";

const no = (f) => f().then(() => null, (e) => e.message);
/** Which version runs, once nothing is going on any more. */
const settled = () => until(async () => { const u = await ask("updates").catch(() => null); return u && !u.doing && u; });
const over = async (was) => { await until(() => corePid(data) && corePid(data) !== was); await until(() => !spawnSync("pgrep", ["-f", `${home}.* switch `]).stdout.length); return settled(); };
const program = async () => dirname((await ask("hello")).program);

const cell = (...args) => { const r = spawnSync("node", [join(clone, "packages/sdk/cli.mjs"), ...args], { env, encoding: "utf8", timeout: 60_000 }); return { code: r.status, out: r.stdout + r.stderr }; };
const refs = (dir) => git(dir, "for-each-ref", "refs/heads", "refs/remotes", "refs/tags");
const head = () => git(clone, "rev-parse", "HEAD");

try {
  const first = head();
  spawnSync(join(clone, "target/debug/cell-core"), ["start", app], { env });
  check("the app runs", (await count()) === 1);
  let u = await until(async () => { const u = await ask("updates"); return u.checked && u; });
  check("Cell looks by itself, and finds nothing newer", u.offer === null && u.repo === clone && u.commit === first.slice(0, 7) && u.back === null);
  check("so there's nothing to update", /no newer/.test(await no(() => ask("update"))));

  // What's newer, and a clone that isn't ready for it.
  const had = refs(clone);
  push("nothing", { version: null });
  check("what's only merged is no version yet", (await ask("look_for_update")).offer === null);
  // As when somebody merges while the version is made. The clone has to go to where that is on main.
  const { version, tagged: second, main } = push("nothing", { aside: true });
  push("nothing", { version: null });
  u = await ask("look_for_update");
  check("a tag with a higher number is newer, and not what's merged since", u.offer?.version === version && u.offer.commit === second.slice(0, 7) && !u.offer.big && u.offer.blocked === null, JSON.stringify(u.offer));
  check("looking leaves no trace among the clone's branches and tags", refs(clone) === had);
  appendFileSync(join(clone, "crates/core/here"), "mine");
  u = await ask("updates");
  check("a changed file is in the way, and it says so", u.offer.blocked === "Your clone has changes that aren't committed, in 1 file.", u.offer.blocked);
  check("so nothing happens", (await no(() => ask("update"))) === u.offer.blocked && readFileSync(join(clone, "crates/core/here"), "utf8") === "mine" && !existsSync(join(data, "versions")));
  git(clone, "commit", "-qam", "mine");
  check("so is a commit", (await ask("updates")).offer.blocked === "Your clone has commits of its own.");
  git(clone, "checkout", "-q", "-b", "idea");
  check("and another branch", (await ask("updates")).offer.blocked === "Your clone is on the branch idea, and not on main.");
  git(clone, "checkout", "-q", "main");
  git(clone, "reset", "-q", "--hard", first);
  writeFileSync(join(clone, "mine.txt"), "mine");

  // The update, where there's a place for backups.
  mkdirSync(join(temp, "copies"));
  await ask("set_backup", { backup: { to: { folder: join(temp, "copies") } } });
  let was = corePid(data), all = coreTree(data).map((t) => t.pid);
  writeFileSync(hold, "");
  await ask("update");
  check("one at a time", /going on already/.test(await no(() => ask("update"))));
  check("the one that runs isn't offered as the one before", (await ask("updates")).back === null);
  check("the app goes on while it's built", (await count()) === 2);
  rmSync(hold);
  u = await over(was);
  check("the new version runs, from a folder of its own", (await program()) === join(data, "versions", second.slice(0, 7)) && u.commit === second.slice(0, 7) && u.last.done && u.last.note === null, JSON.stringify(u.last));
  check("the app is back with its data", (await count()) === 3);
  check("the clone has gone forward on main, and a file that's only there stayed", head() === main && readFileSync(join(clone, "mine.txt"), "utf8") === "mine" && git(clone, "worktree", "list").split("\n").length === 1);
  check("there's a backup of the app from just before", (await ask("backups", { id: "a.count" })).copies.some((c) => c.why === "update"));
  check("nothing of the old one runs", await gone(all));
  check("two versions are kept, and nothing else", readdirSync(join(data, "versions")).sort().join() === [`${first.slice(0, 7)}-${u.back && readdirSync(join(data, "versions")).find((n) => n.startsWith(first.slice(0, 7))).split("-")[1]}`, second.slice(0, 7), "current.json"].sort().join() && !readdirSync(data).some((n) => n.endsWith(".before")), readdirSync(join(data, "versions")).join());
  check("it offers the one before", u.back === first.slice(0, 7) && u.offer === null);
  was = corePid(data);
  const said = cell("start");
  check("`cell` in the clone goes on with that version, and builds nothing", said.code === 0 && corePid(data) === was, said.out.split("\n")[0]);

  // Versions that don't work.
  const fails = async (wrong, why) => {
    push(wrong);
    check(`${wrong}: it's offered`, (await ask("look_for_update")).offer?.blocked === null);
    const was = corePid(data), at = await program(), on = head();
    await ask("update");
    const u = await until(async () => { const u = await ask("updates"); return !u.doing && u; });
    check(`${wrong}: nothing changed, and it says why`, why.test(u.problem) && corePid(data) === was && (await program()) === at && head() === on, u.problem.replaceAll(home, ""));
  };
  await fails("build", /can't be built.*update\.log/);
  check("the log has the reason", readFileSync(join(data, "update.log"), "utf8").includes("it can't be built"));
  await fails("check", /can't start here.*not for this computer/);
  const third = push("start");
  await ask("look_for_update");
  const on = head(), at = await program();
  was = corePid(data);
  await ask("update");
  u = await over(was);
  check("one that starts no app is undone", !u.last.done && /none of the apps/.test(u.last.note) && (await program()) === at && head() === on, JSON.stringify(u.last));
  check("and what it did to the app's data as well", existsSync(ruined) && (await count()) === 4);
  check("no copy of the data is left", !readdirSync(data).some((n) => /before|failed/.test(n)), readdirSync(data).join());
  check("it's still offered, and so is the one before", u.offer?.version === third.version && u.back === first.slice(0, 7), JSON.stringify([u.offer, u.back]));

  // Back to the first.
  was = corePid(data);
  await ask("go_back");
  u = await over(was);
  check("going back takes the version before, with the data as it is", u.commit === first.slice(0, 7) && (await count()) === 5 && u.last.done);
  check("the clone stays", head() === main);
  was = corePid(data);
  check("and `cell` there doesn't undo it", cell("start").code === 0 && corePid(data) === was);
  check("the newer one can come back", u.back === second.slice(0, 7));

  // An app that's in the middle of something.
  const fourth = push("nothing"), busy = "dev.example.busy";
  await ask("look_for_update");
  spawnSync(join(clone, "target/debug/cell-core"), ["start", resolve("test/busy")], { env });
  const say = async (path) => { const url = await ask("window_url", { id: busy, path: "/" }), first = await fetch(url, { redirect: "manual" }); return (await fetch(new URL(path, url), { headers: { cookie: first.headers.get("set-cookie").split(";")[0] } })).json(); };
  const waits = () => until(async () => (await ask("waiting")).find((w) => w.id === busy));
  await until(async () => (await ask("apps")).find((a) => a.id === busy)?.status.state === "running");
  await say("/begin");
  was = corePid(data);
  await ask("update");
  check("an update waits for it", (await waits())?.work[0]?.what === "Writing the report" && (await ask("updates")).doing === "Waiting" && corePid(data) === was);
  await ask("keep_running", { id: busy });
  u = await settled();
  check("if it's let go on, nothing has changed", corePid(data) === was && u.problem === null && u.offer?.version === fourth.version && u.back === second.slice(0, 7) && (await count()) === 6, JSON.stringify(u));
  check("and it can begin something else", await say("/begin?desk=two"));
  await ask("update");
  await waits();
  // Meanwhile someone else takes Cell's port for a browser, as soon as it's free.
  const taken = createServer(), port = +new URL((await ask("hello")).address).port;
  taken.on("error", () => setTimeout(() => taken.listen(port, "127.0.0.1"), 2)).listen(port, "127.0.0.1");
  await say("/end"); await say("/end?desk=two");
  u = await over(was);
  check("with its port taken, Cell runs without one and says so", taken.listening && (await ask("hello")).address === null && /address for a browser/.test(u.last.note), u.last.note);
  taken.close();
  check("once it's done, the update goes on", u.commit === fourth.tagged.slice(0, 7) && u.last.done && head() === fourth.main && (await count()) === 7, JSON.stringify(u.last));

  // Tags of all sorts.
  push("nothing", { version: "0.9.0" });
  const tenth = push("slow", { version: "0.10.0" });
  for (const version of ["0.11.0-beta.1", "0.0.9", "+1.0.0"]) push("nothing", { version });
  u = await ask("look_for_update");
  check("the highest counts, and no beta", u.offer.version === "0.10.0" && u.offer.commit === tenth.tagged.slice(0, 7), JSON.stringify(u.offer));

  check("with its middle number up, it may ask for changes", u.offer.big);

  // Cell ends while it builds.
  await ask("update");
  const builds = await until(() => { const t = coreTree(data).filter((t) => /programs\.mjs|sleep 61/.test(t.args)); return t.length > 1 && t.map((t) => t.pid); });
  all = coreTree(data).map((t) => t.pid);
  cell("stop");
  check("a build ends with Cell", builds?.length > 1 && await gone(all), `${builds?.length} processes of it`);

  // A Cell with other data is there to try things.
  const other = { ...env, CELL_DATA: join(temp, "other") };
  spawnSync(join(clone, "target/debug/cell-core"), ["start"], { env: other });
  const socket = JSON.parse(readFileSync(join(temp, "other/core.json"))).socket;
  const apart = await new Promise((done) => request({ socketPath: socket, path: "/api/updates", method: "POST", headers: { host: "cell" } }, (r) => { let s = ""; r.on("data", (d) => (s += d)).on("end", () => done(JSON.parse(s))); }).end());
  check("one with data of its own doesn't look", apart.repo === null && apart.checked === null && apart.offer === null);
  spawnSync(join(clone, "target/debug/cell-core"), ["stop"], { env: other });
} catch (e) {
  // What the switch and the core said last, since this folder goes.
  const said = (name) => { try { return `${name}: ${readFileSync(join(data, name), "utf8").slice(-1500)}`; } catch { return ""; } };
  check("the test ran to its end", false, [e.stack, said("update.log"), said("core.log")].join("\n"));
}
spawnSync(join(clone, "target/debug/cell-core"), ["stop"], { env });
check("nothing is left running", !spawnSync("pgrep", ["-f", `${clone}|${home}`]).stdout.length);
finish();

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { choose, follows, used, versions } from "./versions.mjs";

test("what may come in by itself", () => {
  for (const [a, b, yes] of [["0.2.0", "0.2.1", true], ["0.2.9", "0.2.10", true], ["0.2.0", "0.3.0", false], ["0.2.1", "0.2.1", false], ["0.2.1", "0.2.0", false], ["1.2.3", "1.3.0", true], ["1.2.3", "2.0.0", false]]) assert.equal(follows(a, b), yes, `${a} to ${b}`);
  assert.deepEqual(choose("0.2.0", ["0.1.0", "0.2.0", "0.2.9", "0.2.10", "0.3.0"]), { move: "0.2.10", look: "0.3.0" });
  assert.deepEqual(choose("0.2.0", ["0.1.0", "0.2.0"]), { move: undefined, look: undefined });
});
test("which tags are versions", () => assert.deepEqual(versions("a1\trefs/tags/v0.2.0\nb2\trefs/tags/v0.3.0-beta\nc3\trefs/tags/trial-v9.9.9\nd4\trefs/tags/nightly", "v"), ["0.2.0"]));
test("only his own projects are followed", () => assert.deepEqual(
  used({ dependencies: { a: "github:me/a#v1.0.0", x: "github:other/x#v1.0.0", y: "^1.0.0" }, devDependencies: { b: "github:me/b#v0.1.0", c: "github:me/c#abcdef1" }, follows: { d: "github:me/d#v2.0.0" } }, "me", "v"),
  [{ name: "a", repo: "me/a", version: "1.0.0", flag: "--save-prod" }, { name: "b", repo: "me/b", version: "0.1.0", flag: "--save-dev" }, { name: "d", repo: "me/d", version: "2.0.0", flag: "" }]));

test("a merge gets a version, and the same commit never gets two", () => {
  const top = mkdtempSync(join(tmpdir(), "versions-")), work = join(top, "work"), git = (...a) => execFileSync("git", a, { cwd: work, encoding: "utf8" }).trim();
  mkdirSync(work); execFileSync("git", ["init", "-q", "--bare", join(top, "origin.git")]);
  git("init", "-qb", "main"); git("config", "user.name", "t"); git("config", "user.email", "t@t"); git("remote", "add", "origin", join(top, "origin.git"));
  const write = (file, o) => writeFileSync(join(work, file), `${JSON.stringify(o, null, 2)}\n`), read = (file) => JSON.parse(readFileSync(join(work, file), "utf8"));
  write("package.json", { name: "p", version: "0.1.0" }); write("app.json", { name: "P", version: "0.1.0", workers: { w: { version: "kept" } } }); write("package-lock.json", { name: "p", version: "0.1.0", lockfileVersion: 3, requires: true, packages: { "": { name: "p", version: "0.1.0" } } });
  mkdirSync(join(work, "example")); write("example/app.json", { name: "E", version: "9.0.0" });
  const commit = (m) => { git("add", "-A"); git("commit", "-qm", m); git("push", "-q", "origin", "main"); };
  const versionsRun = (TEST = "true", more = {}) => { try { execFileSync(process.execPath, [join(import.meta.dirname, "versions.mjs")], { cwd: work, stdio: "pipe", env: { ...process.env, INSTALL: "true", BUMP: 'npm version "$VERSION" --no-git-tag-version --allow-same-version', TEST, GITHUB_OUTPUT: "", OWNER: "me", PREFIX: "v", UPDATES: "false", GITHUB_REF_NAME: "main", ...more } }); return true; } catch { git("checkout", "-q", "."); return false; } };
  const tags = () => execFileSync("git", ["--git-dir", join(top, "origin.git"), "tag"], { encoding: "utf8" }).trim().split("\n");

  commit("one"); assert(versionsRun()); assert.deepEqual(tags(), ["v0.1.0"]);
  assert(versionsRun()); assert.deepEqual(tags(), ["v0.1.0"]);
  writeFileSync(join(work, "file"), "1"); commit("two"); assert(!versionsRun("false")); assert.deepEqual(tags(), ["v0.1.0"]);
  assert(versionsRun()); assert.deepEqual(tags(), ["v0.1.0", "v0.1.1"]);
  assert.equal(read("package.json").version, "0.1.1"); assert.deepEqual(read("app.json"), { name: "P", version: "0.1.1", workers: { w: { version: "kept" } } });
  write("package.json", { name: "p", version: "0.2.0" }); commit("more than a fix"); assert(versionsRun()); assert.deepEqual(tags(), ["v0.1.0", "v0.1.1", "v0.2.0"]);
  assert.equal(git("show", "origin/main:app.json").includes('"version": "0.2.0"'), true);
  assert.equal(read("example/app.json").version, "9.0.0");

  // One that it gets by itself, from a repository of somebody else's that has a small new version and a bigger one.
  const other = join(top, "site/me/tool.git"); execFileSync("git", ["clone", "-q", "--bare", join(top, "origin.git"), other], { stdio: "ignore" });
  for (const v of ["1.0.0", "1.0.4"]) execFileSync("git", ["--git-dir", other, "tag", `v${v}`, "main"]);
  write("package.json", { name: "p", version: "0.2.0", follows: { tool: "github:me/tool#v1.0.0" } }); commit("follow"); assert(versionsRun("true", { UPDATES: "true", GITHUB_SERVER_URL: join(top, "site") }));
  assert.equal(read("package.json").follows.tool, "github:me/tool#v1.0.4"); assert.equal(read("package.json").version, "0.2.1"); assert.match(git("log", "-1", "--format=%s"), /^0\.2\.1: tool 1\.0\.4$/);

  // Somebody merges while the tests run: what was tested gets its version, and the next run counts on from there.
  const late = join(top, "late"); execFileSync("git", ["clone", "-q", "-b", "main", join(top, "origin.git"), late], { stdio: "ignore" });
  const merge = (n) => `cd "${late}" && git pull -q && echo ${n} > other && git add . && git -c user.name=t -c user.email=t@t commit -qm late${n} && git push -q origin main`;
  const again = () => { git("fetch", "-q"); git("reset", "-q", "--hard", "origin/main"); };
  writeFileSync(join(work, "file"), "2"); commit("three"); assert(versionsRun(merge(1))); assert.equal(tags().at(-1), "v0.2.2"); assert.equal(git("show", "v0.2.2:file"), "2");
  again(); assert.equal(read("package.json").version, "0.2.1"); assert(versionsRun()); assert.equal(tags().at(-1), "v0.2.3"); assert.equal(read("package.json").version, "0.2.3"); assert.equal(git("show", "v0.2.3:other"), "1");
  // An update isn't lost that way: it waits.
  execFileSync("git", ["--git-dir", other, "tag", "v1.0.5", "main"]); const site = { UPDATES: "true", GITHUB_SERVER_URL: join(top, "site") };
  assert(versionsRun(merge(2), site)); assert.equal(tags().at(-1), "v0.2.3"); again(); git("tag", "-d", "v0.2.4");
  assert(versionsRun("true", site)); assert.equal(tags().at(-1), "v0.2.4"); assert.equal(read("package.json").follows.tool, "github:me/tool#v1.0.5");
  // Somebody raised the number and something moved as well: `bump` still runs, for whatever else has to go along.
  execFileSync("git", ["--git-dir", other, "tag", "v1.0.6", "main"]); again(); write("package.json", { ...read("package.json"), version: "0.3.0" }); writeFileSync(join(work, "says"), ""); commit("five");
  assert(versionsRun("true", { ...site, BUMP: `node -p 'require("./package.json").follows.tool' > says` })); assert.equal(tags().at(-1), "v0.3.0"); assert.equal(git("show", "v0.3.0:says"), "github:me/tool#v1.0.6");
  // Anything else that stops it is one.
  writeFileSync(join(work, "file"), "4"); commit("four"); assert(!versionsRun(`git remote set-url --push origin "${join(top, "nowhere")}"`));
});

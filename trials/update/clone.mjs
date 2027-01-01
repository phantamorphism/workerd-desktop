// When may a button bring a clone up to date? This tries the rule on clones in every state that matters.
//   node trials/update/clone.mjs
import { spawnSync } from "node:child_process";
import { appendFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const temp = mkdtempSync(join(tmpdir(), "cell-clone-"));
const git = (dir, ...args) => {
  const env = { ...process.env, GIT_TERMINAL_PROMPT: "0", GIT_CONFIG_GLOBAL: "/dev/null", GIT_AUTHOR_NAME: "a", GIT_AUTHOR_EMAIL: "a@example.com", GIT_COMMITTER_NAME: "a", GIT_COMMITTER_EMAIL: "a@example.com" };
  const r = spawnSync("git", ["-C", dir, ...args], { encoding: "utf8", env });
  return { ok: r.status === 0, out: r.stdout.trim(), err: r.stderr.trim() };
};

/** The newest version tag at the clone's origin. It changes nothing in the clone. */
export function newest(dir) {
  const tags = git(dir, "ls-remote", "--tags", "--refs", "origin", "v*").out.split("\n").map((l) => /refs\/tags\/v(\d+)\.(\d+)\.(\d+)$/.exec(l)).filter(Boolean);
  const [top] = tags.map((m) => m.slice(1).map(Number)).sort((a, b) => b[0] - a[0] || b[1] - a[1] || b[2] - a[2]);
  return top && `v${top.join(".")}`;
}
/** What the button would do: `null` when this clone has that version, and otherwise whether it may, or why not. */
export function may(dir, tag) {
  if (!git(dir, "fetch", "--quiet", "origin", "tag", tag, "--no-tags").ok) return { no: "can't reach it" };
  if (git(dir, "merge-base", "--is-ancestor", tag, "HEAD").ok) return null;
  const branch = git(dir, "branch", "--show-current").out;
  if (branch !== "main") return { no: branch ? `on branch ${branch}` : "on no branch" };
  const changed = git(dir, "status", "--porcelain", "--untracked-files=no").out.split("\n").filter(Boolean).length;
  if (changed) return { no: `${changed} changed` };
  if (!git(dir, "merge-base", "--is-ancestor", "HEAD", tag).ok) return { no: "has commits of its own" };
  return { yes: true };
}
const go = (dir, tag) => git(dir, "merge", "--ff-only", "--quiet", tag);

const origin = join(temp, "origin"), work = join(temp, "work");
git(temp, "init", "-q", "-b", "main", "--bare", origin);
git(temp, "clone", "-q", origin, work);
git(work, "checkout", "-q", "-b", "main");
const commit = (text, tag) => { writeFileSync(join(work, "a"), text); writeFileSync(join(work, "b"), "same"); if (tag === "v0.10.0") writeFileSync(join(work, "new"), "theirs"); git(work, "add", "."); git(work, "commit", "-qm", text); if (tag) git(work, "tag", tag); };
commit("one", "v0.9.0");
const clone = (name) => { const dir = join(temp, name); git(temp, "clone", "-q", "-b", "main", origin, dir); return dir; };
git(work, "push", "-q", "origin", "main", "--tags");
const dirs = Object.fromEntries(["clean", "changed", "ahead", "branch", "untracked", "untracked-same"].map((n) => [n, clone(n)]));
appendFileSync(join(dirs.changed, "b"), "mine");
writeFileSync(join(dirs.ahead, "c"), "mine"); git(dirs.ahead, "add", "."); git(dirs.ahead, "commit", "-qm", "mine");
git(dirs.branch, "checkout", "-q", "-b", "idea");
writeFileSync(join(dirs.untracked, "mine.txt"), "mine");
writeFileSync(join(dirs["untracked-same"], "new"), "mine");
commit("two", "v0.10.0");
git(work, "tag", "v0.11.0-beta.1");
git(work, "push", "-q", "origin", "main", "--tags");
const current = clone("current");
commit("three"); git(work, "push", "-q", "origin", "main");
const past = clone("past");

const say = (name, ok, detail) => { console.log(`${ok ? "ok  " : "FAIL"} ${name}: ${detail}`); if (!ok) process.exitCode = 1; };
const tag = newest(dirs.clean);
say("0.10.0 is newer than 0.9.0, and a beta isn't offered", tag === "v0.10.0", tag);
say("a clone that has it gets no note", may(current, tag) === null, "nothing new");
say("nor does one that is past it on main", may(past, tag) === null, "nothing new");
for (const [name, no] of [["changed", "1 changed"], ["ahead", "has commits of its own"], ["branch", "on branch idea"]]) {
  const before = git(dirs[name], "rev-parse", "HEAD").out, m = may(dirs[name], tag);
  say(`${name}: a note without a button`, m?.no === no && git(dirs[name], "rev-parse", "HEAD").out === before, m?.no);
}
say("clean: the button moves it forward", may(dirs.clean, tag)?.yes && go(dirs.clean, tag).ok && readFileSync(join(dirs.clean, "a"), "utf8") === "two", "at v0.10.0");
say("files that git doesn't know are left alone", may(dirs.untracked, tag)?.yes && go(dirs.untracked, tag).ok && readFileSync(join(dirs.untracked, "mine.txt"), "utf8") === "mine", "still there");
const clash = may(dirs["untracked-same"], tag)?.yes && go(dirs["untracked-same"], tag);
say("one that the update would write over makes git refuse, and nothing changes", clash && !clash.ok && readFileSync(join(dirs["untracked-same"], "new"), "utf8") === "mine" && readFileSync(join(dirs["untracked-same"], "a"), "utf8") === "one", clash.err?.split("\n")[0]);
rmSync(temp, { recursive: true, force: true });

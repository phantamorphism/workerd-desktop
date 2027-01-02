// Gives this project its next version, and moves it to new versions of the projects it uses. README.md beside this says
// when. A version is a tag in the project's own repository, so there is no registry, and nobody needs an account.
import { execFileSync, execSync } from "node:child_process";
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const numbers = (v) => v.split(".").map(Number);
const newer = (a, b) => { const [x, y] = [numbers(a), numbers(b)], i = x.findIndex((n, i) => n !== y[i]); return i >= 0 && x[i] > y[i]; };
const highest = (list) => list.reduce((a, b) => (a && newer(a, b) ? a : b), undefined);
/** Whether `b` may follow `a` without anybody looking: the last number before 1.0.0, the last two from then on. */
export const follows = (a, b) => { const [x, y] = [numbers(a), numbers(b)]; return newer(b, a) && x[0] === y[0] && (x[0] > 0 || x[1] === y[1]); };
/** The versions in what `git ls-remote --tags` or `git tag` prints. Tags of any other form don't count. */
export const versions = (text, prefix) => text.split("\n").map((l) => l.split(/\s|refs\/tags\//).at(-1)).filter((t) => t.startsWith(prefix)).map((t) => t.slice(prefix.length)).filter((v) => /^\d+\.\d+\.\d+$/.test(v));
/** For one project that is used: the version to move to now, and the one that somebody has to look at. */
export const choose = (now, all) => ({ move: highest(all.filter((v) => follows(now, v))), look: highest(all.filter((v) => newer(v, now) && !follows(now, v))) });
/** The projects of `owner` in a package.json, as { name, repo, version, flag }. Without a flag it's one in "follows", which
 *  the project gets by itself and not with npm. */
export function used(pkg, owner, prefix) {
  const found = [];
  for (const [kind, flag] of [["dependencies", "--save-prod"], ["devDependencies", "--save-dev"], ["follows", ""]]) for (const [name, spec] of Object.entries(pkg[kind] ?? {})) {
    const [, who, repo, tag] = spec.match(/^github:([\w.-]+)\/([\w.-]+)#(.+)$/) ?? [], version = tag && versions(tag, prefix)[0];
    if (who?.toLowerCase() === owner.toLowerCase() && version) found.push({ name, repo: `${who}/${repo}`, version, flag });
  }
  return found;
}

function main() {
  const { INSTALL, BUMP, TEST, OWNER, PREFIX, UPDATES, GITHUB_REF_NAME: branch, GITHUB_SERVER_URL: site, GITHUB_REPOSITORY: self, GITHUB_RUN_ID: id, GITHUB_OUTPUT } = process.env;
  const out = (what, ...args) => execFileSync(what, args, { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] }).trim();
  const run = (what, ...args) => { console.log(`> ${what} ${args.join(" ")}`); execFileSync(what, args, { stdio: "inherit" }); };
  const shell = (line, env = {}) => { console.log(`> ${line}`); execSync(line, { stdio: "inherit", shell: "/bin/bash", env: { ...process.env, ...env } }); };
  const json = (file) => JSON.parse(readFileSync(file, "utf8")), pkg = () => json("package.json");

  const moved = [], look = [], start = out("git", "rev-parse", "HEAD");
  if (UPDATES === "true") for (const p of used(pkg(), OWNER, PREFIX)) {
    const c = choose(p.version, versions(out("git", "ls-remote", "--tags", "--refs", `${site}/${p.repo}.git`), PREFIX));
    if (c.move) moved.push({ ...p, to: c.move });
    if (c.look) look.push({ ...p, to: c.look });
  }
  // A version that may change more than it fixes waits for somebody: one issue for each, once.
  for (const p of look) issue(`${p.name} ${p.to} is out`, `This project is on ${p.version}, and ${p.to} may ask for changes here, so it wasn't taken by itself.\n\nWhat is new: ${site}/${p.repo}/compare/${PREFIX}${p.version}...${PREFIX}${p.to}\n\nTo take it: ${p.flag ? `\`npm install ${p.flag} --allow-git=all "${p.name}@${spec(p)}"\`` : `change "follows" in package.json to \`${spec(p)}\``}.`);

  const all = versions(out("git", "tag"), PREFIX), last = highest(all), now = pkg().version;
  const merged = !last || out("git", "diff", "--name-only", `${PREFIX}${last}`, "HEAD") !== "";
  if (!merged && !moved.length) return console.log(`Nothing new since ${PREFIX}${last}.`);

  shell(INSTALL);
  for (const p of moved) {
    // By name, because npm keeps the commit in the lock file if only package.json changes.
    if (p.flag) run("npm", "install", p.flag, "--allow-git=all", "--no-audit", "--no-fund", `${p.name}@${spec(p)}`);
    else { const text = readFileSync("package.json", "utf8"), was = spec({ ...p, to: p.version }); writeFileSync("package.json", text.replaceAll(`"${was}"`, `"${spec(p)}"`)); }
  }
  // Whoever raised the number in package.json decides. Otherwise it is the next small one.
  const version = !last || newer(now, last) ? now : next(last);
  // Also when somebody raised it and something moved: a project can say in more places which version it follows.
  if (version !== now || moved.length) shell(BUMP, { VERSION: version });
  if (pkg().version !== version) throw new Error(`package.json says ${pkg().version}, not ${version}.`);
  // Cell reads an app's version in its app.json, which goes along. One with another number, such as an example, has a version of its own.
  for (const file of out("git", "ls-files", "app.json", "*/app.json").split("\n").filter(Boolean)) {
    const text = readFileSync(file, "utf8");
    if ([now, last].includes(json(file).version ?? "")) writeFileSync(file, text.replace(/^( {2}|\t)"version": "[^"]*"/m, `$1"version": "${version}"`));
  }
  run("npm", "run", "build", "--if-present");

  const names = moved.map((p) => `${p.name} ${p.to}`).join(", ");
  try { shell(TEST); } catch {
    if (moved.length) issue(`The tests fail with ${names}`, `So this project stays on ${moved.map((p) => `${p.name} ${p.version}`).join(", ")}. What failed: ${site}/${self}/actions/runs/${id}`);
    console.error(`The tests failed, so there is no ${PREFIX}${version}.`); process.exit(1);
  }
  const as = ["-c", "user.name=github-actions[bot]", "-c", "user.email=41898282+github-actions[bot]@users.noreply.github.com"];
  if (out("git", "status", "--porcelain", "--untracked-files=no")) run("git", ...as, "commit", "-qam", `${version}${names && `: ${names}`}`);
  run("git", "tag", `${PREFIX}${version}`);
  // Both or neither, unless somebody merged while the tests ran. What was tested is a version all the same, so then only the
  // tag goes up, and the next run counts on from it. But an update belongs on the branch, so that waits for the next time.
  try { run("git", "push", "--atomic", "origin", `HEAD:refs/heads/${branch}`, `refs/tags/${PREFIX}${version}`); } catch (e) {
    if (out("git", "ls-remote", "origin", `refs/heads/${branch}`).startsWith(start)) throw e;
    if (moved.length) return console.log(`Somebody merged meanwhile, so ${names} waits for the next time.`);
    run("git", "push", "origin", `refs/tags/${PREFIX}${version}`);
  }
  console.log(`This is ${PREFIX}${version} now.`);
  if (GITHUB_OUTPUT) appendFileSync(GITHUB_OUTPUT, `tag=${PREFIX}${version}\n`);

  function spec(p) { return `github:${p.repo}#${PREFIX}${p.to}`; }
  function next(v) { const [a, b, c] = numbers(v); return `${a}.${b}.${c + 1}`; }
  function issue(title, body) {
    const open = JSON.parse(out("gh", "issue", "list", "--repo", self, "--state", "all", "--limit", "200", "--json", "title"));
    if (!open.some((i) => i.title === title)) run("gh", "issue", "create", "--repo", self, "--title", title, "--body", body);
  }
}
if (import.meta.url === pathToFileURL(process.argv[1]).href) main();

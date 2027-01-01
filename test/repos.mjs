// Repositories on this computer to install apps from, and small apps to put in them.
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { temp } from "./lib.mjs";

/** This computer's own Git settings stay out of it. */
export function repos() {
  const settings = join(temp, "gitconfig"), env = { GIT_CONFIG_GLOBAL: settings, GIT_CONFIG_NOSYSTEM: "1" };
  writeFileSync(settings, "[user]\n\tname = T\n\temail = t@example.com\n[init]\n\tdefaultBranch = main\n");
  const git = (dir, ...args) => execFileSync("git", ["-C", dir, ...args], { env: { ...process.env, ...env }, encoding: "utf8" }).trim();
  /** A repository, and a way to commit to it. It's the same one each time for a name. */
  function repo(name) {
    const work = join(temp, "work", name), bare = join(temp, "repos", `${name}.git`);
    if (!existsSync(work)) {
      for (const dir of [work, bare]) mkdirSync(dir, { recursive: true });
      git(bare, "init", "-q", "--bare");
      git(work, "init", "-q");
      git(work, "remote", "add", "origin", bare);
    }
    return {
      work, bare,
      /** Commits these files, with a tag if there is one, and gives back the commit. */
      put(files, tag) {
        for (const [file, text] of Object.entries(files)) {
          mkdirSync(join(work, file, ".."), { recursive: true });
          writeFileSync(join(work, file), typeof text === "string" ? text : JSON.stringify(text, null, 2));
        }
        git(work, "add", "-A");
        git(work, "commit", "-qm", "x", "--allow-empty");
        if (tag) git(work, "tag", ...(tag.includes("annotated") ? ["-a", "-m", "x"] : []), tag.split(" ")[0]);
        git(work, "push", "-q", "origin", "main", "--tags");
        return git(work, "rev-parse", "HEAD");
      },
    };
  }
  return { env, git, repo, settings };
}

export const app = (id, more = {}) => ({ id, name: id.split(".").at(-1), compatibilityDate: "2026-12-01", workers: { web: { main: "web.js", objects: { Notes: {} }, bindings: { NOTES: { object: "Notes" } } } }, windows: { main: {} }, ...more });
/** Counts visits in an object, and says which version it is. */
export const page = (version, more = "") => `import { DurableObject } from "cloudflare:workers";
${more}
export class Notes extends DurableObject { async add() { const n = ((await this.ctx.storage.get("n")) ?? 0) + 1; await this.ctx.storage.put("n", n); return n; } }
export default { async fetch(req, env) {
  const path = new URL(req.url).pathname;
  return Response.json({ version: "${version}", n: path === "/add" ? await env.NOTES.get(env.NOTES.idFromName("a")).add() : undefined });
} };`;

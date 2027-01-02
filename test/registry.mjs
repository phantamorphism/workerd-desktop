// A registry of npm packages on this computer, for tests that install some.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { dirname, join } from "node:path";
import { temp } from "./lib.mjs";

const put = (dir, files) => { for (const [file, text] of Object.entries(files)) { const at = join(dir, file); mkdirSync(dirname(at), { recursive: true }); writeFileSync(at, typeof text === "string" || Buffer.isBuffer(text) ? text : JSON.stringify(text, null, 2)); } };

/** `env` has npm use it, with a cache of its own. */
export async function registry() {
  const all = {}, archives = {}, asked = [];
  const server = createServer((req, res) => {
    asked.push(req.url);
    const name = decodeURIComponent(req.url.slice(1)), what = archives[name] ?? (all[name] && JSON.stringify(all[name]));
    res.writeHead(what ? 200 : 404, { "content-type": archives[name] ? "application/octet-stream" : "application/json" }).end(what ?? "{}");
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  const origin = `http://127.0.0.1:${server.address().port}`, settings = join(temp, "npmrc");
  writeFileSync(settings, `registry=${origin}/\ncache=${join(temp, "npm-cache")}\n`);
  return {
    asked, origin, env: { npm_config_userconfig: settings, NPM_CONFIG_USERCONFIG: settings },
    /** Adds a version of a package. The last one is the newest. */
    publish(name, version, files, more = {}) {
      const json = { name, version, main: "index.js", type: "module", ...more }, top = join(temp, "published", `${name.replace("/", "+")}-${version}`), file = `${name}/-/${version}.tgz`;
      put(join(top, "package"), { "package.json": json, ...files });
      execFileSync("tar", ["-czf", join(top, "it.tgz"), "-C", top, "package"]);
      archives[file] = readFileSync(join(top, "it.tgz"));
      const has = Object.keys(json.scripts ?? {}).some((s) => ["preinstall", "install", "postinstall"].includes(s));
      const it = (all[name] ??= { name, versions: {}, "dist-tags": {} });
      it.versions[version] = { ...json, ...(has && { hasInstallScript: true }), dist: { tarball: `${origin}/${file}`, integrity: `sha512-${createHash("sha512").update(archives[file]).digest("base64")}` } };
      it["dist-tags"].latest = version;
    },
    close: () => server.close(),
  };
}
export { put };

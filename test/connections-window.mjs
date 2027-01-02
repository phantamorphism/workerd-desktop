// Linking an account in the desktop window, with a real keychain. Run it with test/ui.sh. The rest is in test/connections.mjs
// and test/connections-page.mjs.
import { execFileSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { launch, shot } from "./driver.mjs";
import { check, coreTree, finish, house, sleep, temp, until } from "./lib.mjs";
import { services } from "./services-at.mjs";

const at = await services(join(temp, "repos")), dir = join(temp, "connected"), data = join(temp, "data");
cpSync("test/connected", dir, { recursive: true });
mkdirSync(data);
// What opens a page in the browser of whoever sits here, which writes down what it got instead.
const bin = join(temp, "bin"), opened = join(temp, "opened");
mkdirSync(bin);
writeFileSync(join(bin, "xdg-open"), `#!/bin/sh\necho "$@" >> ${opened}\n`);
chmodSync(join(bin, "xdg-open"), 0o755);
const env = { CELL_DATA: data, CELL_WORKERD: house(), PATH: `${bin}:${process.env.PATH}`, CELL_TEST_CLOUDFLARE: at.cloud };

let p;
try {
  p = await launch(resolve("target/debug/Cell"), [], env);
  await p.click("Add app"); await p.fill("dialog .pick input", dir); await p.click("Add");
  check("the question before it's added says that it asks for accounts", await p.sees("It asks to use yours at Cloudflare and GitHub"));
  await p.click("Add and start");
  await p.sees("Connected asks to use your Cloudflare account. None is linked yet.");
  await sleep(1000);
  shot("connections-window-asks");
  await p.click("Link GitHub");
  await p.click("Link the GitHub account");
  await p.click("css:dialog a");
  const page = await until(() => existsSync(opened) && readFileSync(opened, "utf8").trim(), 50);
  check("the page for a token opens in someone's own browser, and the window stays", page?.startsWith("https://github.com/settings/personal-access-tokens/new?name=Cell&") && await p.sees("Link your GitHub account"), page);
  await p.click("Cancel");
  await p.click("Link the Cloudflare account");
  await p.type("dialog [data-key='connection/token']", "cf-key-1");
  await p.click("css:dialog footer .ui-main");
  check("an account is linked", await p.sees("Example Ltd, Home"));
  const kept = execFileSync("secret-tool", ["search", "--all", "service", "cell/(connections)"], { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
  check("with its key in the keychain, and not in Cell's files", kept.includes("cf-key-1") && !execFileSync("sh", ["-c", `grep -rl cf-key-1 '${data}' || true`], { encoding: "utf8" }).trim());
  await p.click("css:#side [data-app='dev.example.connected']");
  await p.click("Allow");
  await p.until("gone", async () => !(await p.text()).includes("Cloudflare account"));
  check("and the app may use it", JSON.parse(readFileSync(join(data, "apps.json")))[0].connections?.cloudflare === true);
  check("no key is in the list of processes", !coreTree(data).some((t) => t.args.includes("cf-key")));
} catch (e) {
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
}
await sleep(1000);
check("nothing is left running", await p?.quit("Cell"));
at.stop();
finish();

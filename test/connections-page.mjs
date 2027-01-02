// Linking an account by clicking, in Chrome, and letting an app use it. Servers on this computer stand in for the services.
import { cpSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { cell, check, finish, house, temp, until } from "./lib.mjs";
import { services } from "./services-at.mjs";

const C = "dev.example.connected", dir = join(temp, "connected"), at = await services(join(temp, "repos"));
const one = cell("one", { CELL_WORKERD: house(), ...at.env });
cpSync("test/connected", dir, { recursive: true });
const entry = async () => (await one.ask("apps")).find((a) => a.id === C);
const linked = async (id) => (await one.ask("connections")).find((s) => s.id === id).linked;
const gear = "css:[data-page=settings]", at_ = (key) => `css:[data-key='${key}']`;
let p;
try {
  await one.start(dir);
  p = await browse(one.p.address);
  await p.css("[data-setup]");
  check("an app that asks says so over its page", await p.sees("Connected asks to use your GitHub account. None is linked yet.") && await p.sees("Connected asks to use your Cloudflare account."));
  await p.picture("asks-unlinked");

  await p.click(at_(`connection/${C}/github/link`));
  check("its button leads to Cell's settings", await p.until("the cards", () => p.run(() => !!document.querySelector("#connections [data-service=github]"))));
  check("where nothing is linked", await p.run(() => [...document.querySelectorAll("#connections .what small")].map((e) => e.textContent).join()) === "Not linked,Not linked");
  await p.click("Link the GitHub account");
  const to = await p.run(() => { const a = document.querySelector("dialog a"); return { href: a.href, target: a.target, rel: a.rel }; });
  check("it says where to make a token, and opens that in a tab of its own", to.href.startsWith(`${at.hub}/settings/personal-access-tokens/new?name=Cell`) && to.target === "_blank" && to.rel.includes("noopener"), JSON.stringify(to));
  await p.type("dialog [data-key='connection/token']", "wrong");
  await p.picture("token");
  await p.click("css:dialog footer .ui-main");
  check("a wrong one says so, and the dialog stays", await p.sees("GitHub doesn't take this") && !(await linked("github")));
  await p.run(() => { document.querySelector("dialog [data-key='connection/token']").value = ""; });
  await p.type("dialog [data-key='connection/token']", "hub-key-1");
  await p.click("css:dialog footer .ui-main");
  check("a good one is linked", await p.sees("octocat, until ") && (await linked("github")).who === "octocat");
  check("the page never has the key again", !(await p.run(() => document.documentElement.outerHTML + [...document.querySelectorAll("input")].map((i) => i.value).join())).includes("hub-key"));
  check("nothing is on for the app by itself", !(await p.run((c) => document.querySelector(`[data-key='connection/github/${c}']`).checked, C)) && await p.sees("It asks to use this account"));

  await p.click(`css:#side [data-app='${C}']`);
  check("the app asks for a yes now", await p.sees("asks to use your GitHub account, octocat."));
  await p.picture("asks");
  await p.click(at_(`connection/${C}/github/yes`));
  check("Allow lets it", await until(async () => (await entry()).connections?.github === true, 30) && await p.until("gone", async () => !(await p.text()).includes("your GitHub account")));
  await p.click(at_(`connection/${C}/cloudflare/no`));
  check("Don't allow is kept too, and nobody asks again", await until(async () => (await entry()).connections?.cloudflare === false, 30) && await p.until("gone", async () => !(await p.text()).includes("Cloudflare")));

  await p.tab("reach");
  check("Reach shows it with a switch", await p.sees("GitHub, as octocat") && await p.run(() => document.querySelector("[data-key='reach/connection/github']").checked) && await p.sees("It asks to use yours at Cloudflare and GitHub"));
  await p.run(() => [...document.querySelectorAll("h3")].find((e) => e.textContent === "Your accounts").scrollIntoView());
  await p.picture("reach");
  await p.click(at_("reach/connection/github"));
  check("the switch takes it away", await until(async () => (await entry()).connections?.github === false, 30));
  await p.click(at_("reach/connection/github"));
  await until(async () => (await entry()).connections?.github === true, 30);

  await p.tab("workers");
  await p.click("Add binding to web");
  await p.kind("web/b/NEW", "Your account");
  await p.choose("[data-key='web/b/NEW/to']", "Cloudflare");
  await p.click("Save and restart");
  check("a binding to one can be added by clicking", await until(() => JSON.stringify(JSON.parse(readFileSync(join(dir, "app.json"))).workers.web.bindings.NEW) === '{"connection":"cloudflare"}', 50), readFileSync(join(dir, "app.json"), "utf8"));

  await p.click(gear);
  await p.css("#connections");
  await p.click("Link the Cloudflare account");
  await p.type("dialog [data-key='connection/token']", "cf-key-1");
  await p.click("css:dialog footer .ui-main");
  check("Cloudflare shows the accounts that the token is for", await p.sees("Example Ltd, Home"));
  await p.run(() => document.querySelector("#connections").scrollIntoView());
  await p.picture("connections");
  delete at.hubKeys["hub-key-1"];
  await p.click("Check the GitHub account");
  check("Check finds a key that was ended", await p.sees("GitHub doesn't take its key any more, so link it again"));
  await p.click("Unlink the GitHub account");
  await p.sees("Unlink GitHub?");
  await p.click("css:dialog footer .ui-button:last-child");
  check("Unlink takes it from every app", await until(async () => !(await linked("github")) && !("github" in ((await entry()).connections ?? {})), 30) && await p.sees("Not linked"));

  // With an app registered at GitHub, which is what signing in needs.
  await p.leave();
  await one.stop();
  const two = cell("one", { CELL_WORKERD: house(), ...at.env, CELL_GITHUB_APP: "test-app" });
  await two.start(); one.p = two.p;
  p = await browse(two.p.address);
  await p.css("[data-setup]");
  await p.click(gear);
  await p.click("Sign in at GitHub");
  check("signing in shows a code, and a way to GitHub's page", await p.sees("ABCD-0001") && await p.run(() => document.querySelector(".doing a").href) === `${at.hub}/login/device`);
  await p.run(() => document.querySelector("#connections").scrollIntoView());
  await p.picture("sign-in");
  at.answer = "hub-key-2";
  check("the page hears of the yes", await p.sees("octocat, until ") && !(await p.text()).includes("ABCD-0001"));
  at.answer = "access_denied";
  await p.click("Sign in at GitHub");
  check("and of a no", await p.sees("You said no at GitHub"));
} catch (e) {
  await p?.picture("failure").catch(() => {});
  check("the test ran to its end", false, e.stack);
}
await p?.leave();
if (one.p) await one.stop();
at.stop();
finish();

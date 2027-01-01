// Sharing an app by clicking, in Cell's own page. What the sharing itself lets in is in outside.mjs.
import { cpSync, readFileSync, writeFileSync } from "node:fs";
import { request } from "node:https";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { check, coreEnv, finish, serve, sleep, temp, tree } from "./lib.mjs";
import { ca, HOST, programs, set, way } from "./tunnels/setup.mjs";

const call = (pass, host = HOST, tunnel = "tailscale-443") => new Promise((done, fail) => request({ host: "127.0.0.1", port: way(tunnel).at, ca, servername: HOST, path: "/echo", headers: { host, authorization: `Bearer ${pass}` } }, (r) => done(r.resume().statusCode)).on("error", fail).end());
const copied = (p, what) => p.run((what) => document.querySelector(`[aria-label="Copy ${what}"]`).previousSibling.textContent, what);

let c, p;
try {
  cpSync("test/outside", join(temp, "app"), { recursive: true });
  cpSync("test/outside", join(temp, "silent"), { recursive: true });
  const { outside, ...silent } = JSON.parse(readFileSync(join(temp, "silent/app.json")));
  writeFileSync(join(temp, "silent/app.json"), JSON.stringify({ ...silent, id: "dev.example.silent", name: "Silent" }));
  c = await serve(coreEnv("internet", programs), join(temp, "silent"), join(temp, "app"));
  p = await browse(c.address);
  await p.sees("2 running");
  await sleep(500); // it shows each app as it arrives
  await p.click("css:[data-app='dev.example.silent']");
  await p.tab("internet");
  check("an app that isn't made for it has no button to share it", await p.sees("it isn't made for that") && !(await p.run(() => [...document.querySelectorAll("#internet button")].length)));
  await p.picture("internet-silent");
  await p.click("css:[data-app='dev.example.out']");
  await p.until("the app itself", () => p.run(() => !document.querySelector("#head")));
  await p.tab("internet");
  check("an app says that nobody outside can reach it", await p.sees("Nobody outside this computer can reach Out") && !(await p.text()).includes("New pass"));
  await p.picture("internet-off");
  await p.click("Share");
  check("before it's shared, it says what others can reach", await p.sees("only who has a pass gets in") && await p.sees("/echo, /page"));
  await p.picture("internet-share");
  await p.click("css:dialog button.ui-main");
  check("then it's on the internet, at its address", await p.sees("On the internet") && await p.until("up", async () => (await p.text()).includes(`https://${HOST}/`) && !!way("tailscale-443")));
  check("nobody gets in yet", await p.sees("Nobody gets in yet") && (await call("x")) === 401);
  check("the sidebar says so too", await p.run(() => !!document.querySelector("#side [data-app='dev.example.out'] ui-icon[name=globe]")));
  await p.click("New pass");
  await p.fill("dialog input", "Claude");
  await p.picture("internet-new-pass");
  await p.click("Make it");
  await p.sees("It isn't shown again");
  const pass = await copied(p, "the pass"), link = await copied(p, "the link");
  check("a new pass is shown once, with a link", /^cell_[0-9a-f]{64}$/.test(pass) && link === `https://${HOST}/.cell/#${pass}`);
  await p.picture("internet-pass");
  await p.click("Done");
  check("and then no more", await p.sees("Never used") && !(await p.run(() => document.documentElement.outerHTML)).includes(pass));
  check("it works", (await call(pass)) === 200);
  await p.tab("workers"); await p.tab("internet");
  check("and Cell shows that it was used", await p.sees("Last used"));
  await p.picture("internet-on");
  await p.click("New pass"); await p.fill("dialog input", "Claude"); await p.click("Make it");
  check("a mistake says what's wrong", await p.sees("there is a pass for Claude already"));
  await p.click("End the pass for Claude"); await p.click("End it");
  check("a pass can be ended", await p.sees("Nobody gets in yet") && (await call(pass)) === 401);

  await p.click("css:[data-page=settings]");
  check("the settings say what's shared, and how", await p.sees("Shared now\nOut"));
  await p.run(() => document.querySelector("[data-key='Tunnel/tailscale']").scrollIntoView({ block: "center" }));
  await p.picture("internet-settings");
  await p.click("Stop sharing everything");
  check("and can stop all of it", await p.sees("Shared now\nNothing") && await p.until("gone", () => !way("tailscale-443")));
  await p.click("css:[data-value=cloudflare]");
  await p.fill("[data-key='set/tunnel']", "cell");
  check("Cloudflare can be chosen, by the tunnel's name", await p.sees("A name of your own domain") && await p.until("kept", () => p.run(() => document.querySelector("[data-key='Tunnel/cloudflare']").checked && document.querySelector("[data-key='set/tunnel']").value === "cell")));
  await p.click("css:[data-app='dev.example.out']");
  await p.tab("internet");
  await p.click("Share");
  await p.fill("dialog input", "out.example.com"); await p.click("css:dialog button.ui-main");
  check("an app then asks for its name there", await p.sees("https://out.example.com/") && await p.until("up", () => !!way("cloudflared")) && await p.sees("On the internet"));
  await p.click("Stop sharing");
  check("stopping takes it off", await p.sees("Nobody outside this computer") && await p.until("gone", () => !way("cloudflared")));

  await p.click("css:[data-page=settings]"); await p.click("css:[data-value=tailscale]");
  await sleep(300);
  set("asks");
  await p.click("css:[data-app='dev.example.out']"); await p.tab("internet"); await p.click("Share"); await p.click("css:dialog button.ui-main");
  check("when Tailscale wants something first, it says what and where", await p.sees("Tailscale wants something first") && (await copied(p, "the address to allow it at")) === "https://login.tailscale.com/f/funnel?node=abc");
  await p.picture("internet-asks");
  const all = tree(c.pid).length;
  c.kill("SIGTERM");
  check("the page survives Cell's end", all > 1 && await p.sees("Cell has stopped"));
} catch (e) {
  await p?.picture("failure").catch(() => {});
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
}
await p?.leave();
c?.kill("SIGTERM");
await c?.code;
finish();

// The pages for backups, in Chrome: turning them on, an app's own, putting one back, a bucket, and what goes wrong.
import { cpSync, mkdirSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { cell, check, finish, temp, until } from "./lib.mjs";
import { s3 } from "./s3.mjs";

const K = "dev.example.kept", place = join(temp, "place"), dir = join(temp, "apps/kept");
cpSync("test/kept", dir, { recursive: true });
mkdirSync(place);
for (const name of ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"]) delete process.env[name];
const one = cell("one"), server = await s3();
let p;
try {
  await one.start(dir);
  await one.ask("start", { id: K });
  let get = await one.app(K);
  for (let i = 0; i < 5; i++) { await get("/add?pad=5000"); await get("/put?size=200000"); }
  const then = JSON.stringify(await get("/state"));
  p = await browse(one.p.address);
  const text = (q) => p.run((q) => document.querySelector(q)?.innerText.replace(/\s+/g, " ") ?? null, q);
  const has = (q, re, wait) => p.until(q, async () => re.test(await text(q) ?? ""), wait);
  const rows = () => p.run(() => document.querySelectorAll(".row.copy").length);
  /** Cell may be at one by itself, and then the button waits. */
  const now = async () => { await p.css("[data-key='backup/now']:not(:disabled)"); await p.click("Back up now"); };
  const settings = async () => { await p.click("css:[data-page=settings]"); await p.css("#settings"); };

  await p.tab("backups");
  check("without a place, an app's page says that they're off", await has("#backups", /Backups are off/));
  await p.picture("backups-off");
  await p.click("Turn on in Settings");
  check("and leads to the settings", await has("#settings", /Off\. Every app's data is only on this disk/));
  await p.click("Turn on backups");
  await p.fill("dialog .pick input", join(temp, "nowhere"));
  await p.click("css:dialog footer .ui-main");
  check("a folder that isn't there is told in the dialog", await has("dialog [role=alert]", /no such folder/), await text("dialog [role=alert]"));
  await p.picture("backups-folder");
  await p.fill("dialog .pick input", place);
  await p.click("css:dialog footer .ui-main");
  check("a folder turns them on", await p.until("on", async () => (await text("[data-folder=backup]")) === place));
  check("every hour and for 30 days at first", await p.run(() => document.querySelector("[data-key='backup/every']").value === "60" && document.querySelector("[data-key='backup/days']").value === "30"));
  await p.choose("[data-key='backup/every']", "Every 6 hours");
  await p.fill("[data-key='backup/days']", "90");
  check("both can be changed", !!await until(async () => { const s = await one.ask("backup_settings"); return s.every === 360 && s.days === 90 && s.to.folder === place; }, 30), JSON.stringify(await one.ask("backup_settings")));
  await p.picture("backups-settings");

  // The app's own page.
  await p.click(`css:[data-app="${K}"]`);
  await p.tab("backups");
  await now();
  check("Back up now makes one and says so", await has(".said", /^(Copied .*MB|Nothing changed since)/) && await rows() === 1, await text(".said"));
  for (let i = 0; i < 3; i++) await get("/add?pad=5000");
  await now();
  check("the next one sends only what changed", await p.until("2", async () => await rows() === 2) && await has(".said", /of which \d+ B had to be sent/), await text(".said"));
  await now();
  check("and none is made when nothing did", await has(".said", /^Nothing changed since/) && await rows() === 2, await text(".said"));
  await p.picture("backups");
  await get("/add?pad=5000");
  const changed = JSON.stringify(await get("/state"));
  const oldest = (await one.copies(K)).at(-1).check;
  await p.click(`css:[data-copy="${oldest}"] button`);
  check("putting one back asks first", await has("dialog", /The app stops, gets that data and starts again\. What it has now becomes a backup too/), await text("dialog"));
  await p.picture("backups-ask");
  await p.click("Cancel");
  check("and no means no", JSON.stringify(await get("/state")) === changed && await rows() === 2);
  await p.click(`css:[data-copy="${oldest}"] button`);
  await p.click("css:dialog .ui-danger");
  check("then the data is back, and the page says so", await has(".said", /^The data from .* is back\.$/, 20000), await text(".said"));
  get = await one.app(K);
  check("as it was then", JSON.stringify(await get("/state")) === then && then !== changed, JSON.stringify(await get("/state")));
  check("what was there before is a backup, with why", await p.until("3", async () => await rows() === 3) && /Before another was put back/.test(await text(".row.copy")), await text(".row.copy"));
  await p.picture("backups-back");

  // An app that's left out.
  await p.click("Back up this app");
  check("an app can be left out", await has("#backups", /This app is left out/) && (await one.ask("backup_settings")).without?.[0] === K);
  await settings();
  check("and the settings say which are", await has("#settings", /Left out: Kept\./));
  await p.click(`css:[data-app="${K}"]`);
  await p.tab("backups");
  await p.css("[data-key='backup/with']");
  await p.click("css:[data-key='backup/with']");
  check("and back in", !!await until(async () => !(await one.ask("backup_settings")).without, 30) && await p.until("in", async () => !/left out/.test(await text("#backups"))));

  // Somebody else's, and one with damage.
  await one.ask("backup_state");
  renameSync(place, `${place}-away`);
  await now();
  check("a folder that's gone is told", await p.until("gone", async () => /no such folder|isn't there/.test(await text("#backups") ?? "")), await text("#backups"));
  check("once, and the ones so far stay in sight", await p.run(() => document.querySelectorAll(".problem").length) === 1 && await rows() === 3);
  await p.picture("backups-gone");
  check("one evening without it is no alarm yet", await p.run(() => document.querySelector("[data-page=settings] .ui-dot") === null));
  const went = join(one.data, "backup", K, "went.json");
  const old = { good: Date.now() - 3 * 86400e3, tried: Date.now(), failed: "the folder isn't there", fails: 9 };
  writeFileSync(went, JSON.stringify(old));
  await settings();
  check("days without one are, in the settings and beside them", await has("#settings .problem", /Kept: the folder isn't there/) && await p.run(() => document.querySelector("[data-page=settings] .ui-dot") !== null));
  await p.picture("backups-late");
  renameSync(`${place}-away`, place);

  // A bucket.
  await p.click("Change where backups go");
  await p.click("A bucket");
  await p.choose("[data-key='backup/service']", "Another that speaks S3");
  check("only what the service needs is asked for", await p.run(() => document.querySelector("[data-key='backup/account']").closest("ui-field").hidden && !document.querySelector("[data-key='backup/endpoint']").closest("ui-field").hidden));
  await p.choose("[data-key='backup/service']", "Cloudflare R2");
  check("R2 wants an account and no region", await p.run(() => !document.querySelector("[data-key='backup/account']").closest("ui-field").hidden && document.querySelector("[data-key='backup/region']").closest("ui-field").hidden));
  await p.picture("backups-bucket");
  await p.choose("[data-key='backup/service']", "Another that speaks S3");
  await p.fill("[data-key='backup/endpoint']", server.endpoint);
  await p.fill("[data-key='backup/region']", server.region);
  await p.fill("[data-key='backup/bucket']", server.bucket);
  await p.fill("[data-key='backup/prefix']", "/cell/");
  await p.fill("[data-key='backup/id']", server.id);
  await p.fill("[data-key='backup/secret']", "wrong");
  await p.click("css:dialog footer .ui-main");
  check("a wrong key is told, and nothing is changed", await has("dialog [role=alert]", /secret/i) && (await one.ask("backup_settings")).to.folder === place, await text("dialog [role=alert]"));
  await p.fill("[data-key='backup/secret']", server.secret);
  await p.click("css:dialog footer .ui-main");
  check("the right one is taken", await p.until("bucket", async () => (await text("[data-folder=backup]")) === `${server.bucket}/cell`) && await has("#settings .place:has([data-folder=backup])", new RegExp(server.endpoint.slice(7))), await text("#settings .place:has([data-folder=backup])"));
  check("the key is nowhere on the page or in the settings", !(await p.run(() => document.documentElement.outerHTML)).includes(server.secret) && !JSON.stringify(await one.ask("backup_settings")).includes(server.secret));
  await p.click(`css:[data-app="${K}"]`);
  await p.tab("backups");
  await now();
  check("and holds the next one", await has(".said", /^(Copied|Nothing changed)/, 20000) && await rows() === 1 && server.objects.size > 2, `${server.objects.size} objects`);

  // The form knows what it had.
  await settings();
  await p.click("Change where backups go");
  check("a change starts with what it is now, without the key", await p.run((e) => document.querySelector("[data-key='backup/endpoint']").value === e && document.querySelector("[data-key='backup/secret']").value === "", server.endpoint));
  await p.fill("[data-key='backup/prefix']", "other");
  await p.click("css:dialog footer .ui-main");
  check("and needs the key only if that changed", await p.until("other", async () => (await text("[data-folder=backup]")) === `${server.bucket}/other`), await text("dialog [role=alert]"));
  await p.click("Turn off backups");
  await p.click("css:dialog footer .ui-main");
  check("they can be turned off again", await has("#settings", /Off\. Every app's data/) && !(await one.ask("backup_settings")).to);
} finally {
  await p?.leave();
  await one.stop().catch(() => {});
  server.close();
}
finish();

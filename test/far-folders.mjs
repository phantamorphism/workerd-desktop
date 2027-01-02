// A folder on another computer, over SSH: choosing one by clicking, what goes wrong on the way there, and that no line stays
// open. What an app gets from such a folder is in folders.mjs, which runs with one as well.
import { cpSync, existsSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { browse } from "./driver.mjs";
import { alive, cell, check, corePid, finish, gone, sleep, temp as made, until } from "./lib.mjs";
import { computer, lines } from "./sshd.mjs";

const temp = realpathSync(made), P = "dev.example.plain-text", notes = join(temp, "far/Notes"), dir = join(temp, "apps/plain-text");
mkdirSync(notes, { recursive: true });
writeFileSync(join(notes, "garden.md"), "Plant the lemon tree.\n");
cpSync("examples/plain-text", dir, { recursive: true });
const studio = await computer(), one = cell("one", studio.env), core = () => corePid(join(made, "one"));
const picked = () => JSON.parse(readFileSync(join(temp, "one/apps.json"))).find((a) => a.id === P)?.picked;
const look = (host, at = notes) => one.ask("look_at_folder", { dir: at, host }).then((r) => r, (e) => ({ error: String(e.message ?? e) }));
const fails = async (name, re, host = "studio", at) => { const r = await look(host, at); check(name, re.test(r?.error ?? ""), r?.error ?? JSON.stringify(r)); };
let p;
try {
  await one.start(dir);
  const get = await one.app(P), folder = async () => (await get("/folder")).folder;

  // What can be wrong there, and what someone hears of it.
  studio.known("");
  await fails("a computer that isn't known yet is refused, with what to do", /doesn't know studio yet\. Run `ssh studio` in a terminal once/);
  check("and isn't known after that either", !readFileSync(join(temp, "ssh/known"), "utf8"));
  studio.known(studio.otherKey);
  await fails("one with another key than before is too", /isn't the computer that it was/);
  studio.known();
  studio.mineIs("other");
  await fails("one that doesn't let Cell in says what has to work", /doesn't let you in by itself\. `ssh studio` has to work in a terminal without asking/);
  studio.mineIs();
  await fails("one that isn't there says so", /nowhere\.invalid can't be reached: .*resolve/i, "nowhere.invalid");
  for (const host of ["-oProxyCommand=touch /tmp/x", "me@-oX", "a b", "studio;id", "$(id)", "me@@studio", "studio:0", "studio:x", "../studio", ""]) {
    const r = await look(host);
    if (!/isn't a computer's name/.test(r.error)) check(`"${host}" isn't a name for a computer`, false, JSON.stringify(r));
  }
  check("only a name can be a computer", true);
  await fails("a folder that isn't there says so", /there is no \/nope\/it on studio/, "studio", "/nope/it");
  await fails("nor can a file be one", /isn't a folder on studio/, "studio", join(notes, "garden.md"));
  await fails("nor the home folder there", /your whole home folder on studio/, "studio", "");
  await fails("nor what it's in", /your whole home folder on studio/, "studio", "/");
  await fails("nor where Cell's own data is, if it's the same computer after all", /Cell's own data/, "studio", join(temp, "one"));
  check("none of that leaves a line open", await until(() => lines(core()).length <= 1));

  // By clicking.
  p = await browse(one.p.address);
  const has = (q, re) => p.until(q, () => p.run((q, re) => new RegExp(re).test(document.querySelector(q)?.innerText.replace(/\s+/g, " ") ?? ""), q, re.source));
  await p.click(`css:[data-app="${P}"]`);
  await p.click("Choose a folder for Plain text");
  check("the choice starts with this computer", await p.run(() => document.querySelector("[data-key='folder/host']").closest("ui-field").hidden));
  await p.click("css:dialog [data-value=ssh]");
  await p.fill("[data-key='folder/host']", "studio");
  await p.fill("dialog .pick input", notes);
  await p.picture("far-choose");
  await p.click("css:dialog footer .ui-main");
  check("one on another computer can be chosen", await p.until("closed", () => p.run(() => !document.querySelector("dialog"))) && JSON.stringify(picked()) === JSON.stringify({ texts: { ssh: { folder: notes, host: "studio" }, write: true } }), JSON.stringify(picked()));
  const text = () => p.inside(() => p.text()).catch(() => "");
  check("and the app has it, as any other", await p.until("garden", async () => (await text()).includes("garden.md")));
  await p.inside(async () => { await p.click("garden.md"); await p.until("text", () => p.run(() => document.querySelector("#text").value === "Plant the lemon tree.\n")); await p.type("#text", "And water it.\n"); await p.click("Save"); await p.sees("Saved"); });
  check("what it writes is there", readFileSync(join(notes, "garden.md"), "utf8").includes("And water it."));
  await p.tab("folders");
  check("its settings say where it is", await has("[data-chosen=texts]", new RegExp(`${notes} on studio`)));
  await p.picture("far-settings");
  await p.click("Change the folder for texts");
  check("another choice starts from there", await p.run(() => document.querySelector("[data-key='folder/host']").value === "studio" && !document.querySelector("[data-key='folder/host']").closest("ui-field").hidden));
  await p.click("Cancel");

  // One line for all, and none for longer than it's used.
  await Promise.all(Array.from({ length: 8 }, () => get("/folder")));
  const [line] = lines(core());
  check("all calls go over one line", lines(core()).length === 1);
  check("and nothing of ssh's own stays open beside it, whatever its settings say", !existsSync(studio.shared));
  await studio.stop();
  const t = Date.now(), lost = await get("/folder");
  check("a computer that goes away is out of reach at once", lost.folder?.available === false && Date.now() - t < 12_000, `${JSON.stringify(lost)} after ${Date.now() - t} ms`);
  check("and the app doesn't hear which one it was", !/studio|127\.0\.0\.1/.test(JSON.stringify(lost)), JSON.stringify(lost));
  await p.click("css:[data-tab=storage]"); await p.tab("folders");
  check("the settings say why", await has("[data-chosen=texts] [role=alert]", /studio can't be reached: .*refused/i));
  await p.picture("far-lost");
  await p.click("css:[data-key='f/texts/allow']");
  check("it can be held to reading all the same", await until(() => picked().texts.write === undefined) && picked().texts.ssh.host === "studio");
  await studio.start();
  check("once it's back the app has its folder again", await until(async () => (await folder()).available === true, 200));
  check("the line from before is gone", !alive(line) && lines(core()).length === 1);
  await p.click("Take away the folder for texts");
  await has("[data-chosen=texts]", /No folder yet/);
  check("taking the folder away ends the line", await until(() => lines(core()).length === 0) && (await folder()) === null);

  // However Cell ends.
  await one.ask("pick_folder", { id: P, name: "texts", dir: notes, host: "studio", write: false });
  await folder();
  const [left] = lines(core());
  process.kill(core(), "SIGKILL");
  check("Cell takes its line along when it's killed", left > 0 && await gone([left]));
  await one.stop().catch(() => {});
  await one.start();
  check("and has the folder again after that", await until(async () => (await one.app(P).then((get) => get("/folder"))).folder?.name === "Notes", 200));
  const [last] = lines(core());
  await one.stop();
  check("stopping Cell ends it too", last > 0 && await gone([last]));
} catch (e) {
  await p?.picture("failure").catch(() => {});
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
}
await p?.leave().catch(() => {});
await one.stop().catch(() => {});
await studio.stop();
finish();

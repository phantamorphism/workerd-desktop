// The same update by clicking, in the real window. Run it with test/ui.sh.
import { readlinkSync } from "node:fs";
import { dirname, join } from "node:path";
import { launch, shot, windowNamed, x } from "./driver.mjs";
import { app, ask, clone, count, data, env, git, home, push, until, withWindow } from "./clone.mjs";
import { check, corePid, coreTree, finish, gone, sleep } from "./lib.mjs";

const windowPid = async () => { const w = await windowNamed("Cell", 20_000); return w && +x("getwindowpid", w); };
const from = (pid) => { try { return dirname(readlinkSync(`/proc/${pid}/exe`)); } catch { return null; } };

withWindow();
try {
  const { tagged, version } = push("nothing"), second = tagged.slice(0, 7);
  let p = await launch(join(clone, "target/debug/Cell"), [app], { ...env, CELL_DATA: undefined });
  check("the app runs", await p.sees("1 running", 15_000) && (await count()) === 1);
  check("the sidebar says that there's a newer Cell", await p.until("the note", () => p.run(() => !!document.querySelector("#side .note")), 15_000));
  shot("update-note");
  await p.click("css:#side .note");
  check("Settings says which one", await p.sees(`Cell ${version} is out.`));
  await sleep(300);
  shot("update-settings");
  const was = await windowPid(), all = coreTree(data).map((t) => t.pid);
  await p.click("Update");
  await p.sees(`Update to Cell ${version}?`);
  await sleep(300);
  shot("update-ask");
  await p.click("css:dialog .ui-main");
  check("the old window goes, with its core", await gone([was, ...all]));
  await p.leave();
  const now = await until(async () => { const pid = await windowPid(); return pid !== was && pid; });
  check("the new version's window comes, from its own folder", from(now) === join(data, "versions", second), from(now)?.replace(home, ""));
  check("the clone is there too", await until(() => git(clone, "rev-parse", "HEAD") === tagged));
  check("with the app and its data", (await count()) === 2 && (await ask("hello")).window);
  await until(async () => (await ask("updates")).last);
  await sleep(1500);
  shot("update-done");
  await ask("quit").catch(() => {});
  check("nothing is left running", await gone([now, corePid(data)].filter(Boolean)));
} catch (e) { shot("update-failure"); check("the test ran to its end", false, e.stack); await ask("quit").catch(() => {}); }
finish();

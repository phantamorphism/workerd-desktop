// What someone sees of the programs that an app needs: the command before it runs, how it goes, and what stays. By
// clicking only. Run it with test/ui.sh.
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { launch, shot } from "./driver.mjs";
import { check, finish, sleep, temp } from "./lib.mjs";

const tools = join(temp, "tools"), env = { CELL_DATA: join(temp, "data"), PATH: `${process.env.PATH}:${tools}`, TOOLS: tools };
mkdirSync(tools);
const program = `#!/usr/bin/env node\nrequire("http").createServer((q, r) => r.setHeader("content-type", "text/html").end("<title>It</title>it works")).listen(process.argv[2]);\n`;
const tool = join(tools, "cell-test-tool"), ran = join(tools, "ran");
function app(name, run) {
  const dir = join(temp, name);
  mkdirSync(dir);
  writeFileSync(join(dir, "app.json"), JSON.stringify({
    id: `dev.test.${name.toLowerCase()}`, name, compatibilityDate: "2026-12-01", workers: { web: { main: "web.js", bindings: { TOOL: { service: "it" } } } },
    services: { it: { command: ["cell-test-tool", "{socket}"] } }, programs: { "cell-test-tool": [{ run }] }, windows: { main: {} },
  }));
  writeFileSync(join(dir, "web.js"), "export default { fetch: (req, env) => env.TOOL.fetch(req) };");
  writeFileSync(join(dir, "tool"), program);
  return dir;
}
const good = app("Good", `echo Fetching it && cp tool "$TOOLS/cell-test-tool" && chmod +x "$TOOLS/cell-test-tool" && echo x >> "$TOOLS/ran"`), bad = app("Bad", "echo This computer is too old && exit 1");
const times = () => (existsSync(ran) ? readFileSync(ran, "utf8").trim().split("\n").length : 0);

let p;
const listed = () => p.run(() => [...document.querySelectorAll("#side nav button")].map((b) => b.dataset.app).filter(Boolean));
const add = async (dir) => { await p.click("Add app"); await p.fill("dialog .pick input", dir); await p.click("Add"); };
try {
  p = await launch(resolve("target/debug/Cell"), [], env);
  await add(bad);
  check("the exact command is there to read, and who it comes from", await p.sees("To install that, this runs on your computer. The command comes from Bad") && await p.sees("echo This computer is too old && exit 1") && times() === 0);
  await p.click("Run this and add");
  check("one that fails shows what it printed", await p.sees("didn't work, so Bad isn't ready") && await p.sees("This computer is too old"));
  shot("needs-failed");
  await p.click("Close");
  check("and the app isn't added", (await listed()).length === 0, (await listed()).join());

  await add(good);
  await p.sees("Run this and add");
  await sleep(1000); // It fades in.
  shot("needs-command");
  await p.click("Cancel");
  check("a no runs nothing and adds nothing", times() === 0 && (await listed()).length === 0 && !existsSync(tool));
  await add(good);
  await p.click("Run this and add");
  check("a yes runs it once, and the app starts", await p.sees("1 running", 20000) && times() === 1);

  await p.tab();
  await p.click("Stop");
  await p.sees("Stopped");
  rmSync(tool);
  await p.click("Start");
  check("when the program is gone, Start asks again", await p.sees("Get what Good needs?") && times() === 1);
  await p.click("Cancel");
  check("and a no leaves it stopped", await p.sees("Stopped") && times() === 1);
  await p.click("Start");
  await p.click("Run this and start");
  check("a yes brings it back", await p.sees("1 running", 20000) && times() === 2);
  // It shows the app itself once that runs.
  await p.until("inside", () => p.run(() => !!document.querySelector("#stage")));
  await p.tab("services");
  check("the settings say where the program comes from", await p.sees("app.json says how to get cell-test-tool: with echo Fetching it"));
  await p.click("Remove");
  check("removing the app says what stays", await p.sees("cell-test-tool stays on this computer too"));
  await sleep(1000);
  shot("needs-remove");
  await p.click("css:dialog .ui-main");
  await p.until("gone", async () => (await listed()).length === 0);
  check("and it does", existsSync(tool));
  await p.quit("Cell");
} catch (e) {
  shot("failure");
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
  await p?.quit("Cell").catch(() => {});
}
finish();

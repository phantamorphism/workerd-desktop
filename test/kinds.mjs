// Milestone 11: an extension that adds a kind of binding to Cell, and two apps that share a bucket through
// it, by clicking only. Run it with test/ui.sh. With "versitygw" after its name it takes that extension, which
// needs the internet once, for its program.
import { execFileSync } from "node:child_process";
import { copyFileSync, cpSync, existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { launch, shot, windowNamed, x } from "./driver.mjs";
import { check, coreTree, finish, gone, sleep, temp } from "./lib.mjs";

const manager = resolve("target/debug/Cell"), data = join(temp, "data"), env = { CELL_DATA: data };
const picture = join(temp, "picture.png"), server = process.argv[2] === "versitygw", S = server ? "dev.example.versitygw" : "dev.example.shared-bucket", from = `${S}/bucket`;
const [called, kind, about] = server ? ["VersityGW", "VersityGW bucket", "Files for more than one app, on a storage server of your own. The same name means the same files."] : ["Shared bucket", "Shared bucket", "Files for more than one app. The same name means the same files."];
copyFileSync("examples/notes/icon.png", picture);
const app = (name) => {
  const dir = join(temp, name), file = join(dir, "app.json");
  cpSync("examples/files", dir, { recursive: true });
  writeFileSync(file, readFileSync(file, "utf8").replace("dev.example.files", `dev.example.${name.toLowerCase()}`).replaceAll('"Files"', `"${name}"`));
  return { dir, id: `dev.example.${name.toLowerCase()}`, bucket: () => JSON.parse(readFileSync(file)).workers.web.bindings.FILES.bucket };
};
const camera = app("Camera"), album = app("Album");
const pidOf = (id) => coreTree(join(temp, "data")).find((t) => t.args.includes("--control-fd") && t.args.includes(`/${id}/`))?.pid;

const programs = join(data, "programs"), got = () => (existsSync(programs) ? readdirSync(programs).filter((f) => f.length === 64) : []);
let p;
const launched = async () => { p = await launch(manager, [], env); };
/** Whether the picture, which is mostly yellow, shows where the app is. */
const yellow = async () => {
  const at = await p.run(() => { const r = document.querySelector("#stage").getBoundingClientRect(); return { x: r.x, y: r.y, w: r.width, h: r.height }; });
  const g = Object.fromEntries(x("getwindowgeometry", "--shell", await windowNamed("Cell")).split("\n").map((l) => l.split("=")));
  const rgb = execFileSync("import", ["-window", "root", "-crop", `${Math.round(at.w)}x${Math.round(at.h)}+${+g.X + Math.round(at.x)}+${+g.Y + Math.round(at.y)}`, "-depth", "8", "rgb:-"], { maxBuffer: 1 << 26 });
  let n = 0;
  for (let i = 0; i < rgb.length; i += 3) if (rgb[i] > 225 && rgb[i + 1] > 165 && rgb[i + 1] < 210 && rgb[i + 2] < 125) n++;
  return n > 3000;
};
const shows = () => p.until("the picture", yellow);

try {
  await launched();
  for (const { dir } of [camera, album]) { await p.click("Add app"); await p.fill("dialog .pick input", dir); await p.click("Add"); await p.click("Add and start"); await p.sees("1 running"); await p.tab(); await p.click("Stop"); await p.sees("Stopped"); }
  await p.tab("workers");
  await p.click("css:.choose[data-key='web/b/FILES/kind']");
  const kinds = () => p.run(() => [...document.querySelectorAll(".choices:popover-open [data-value]")].map((o) => o.innerText.trim().replace(/\s*\n\s*/g, ": ")));
  const before = await kinds();
  check("the list has Cell's own kinds at first", before.length === 14 && !before.some((k) => k.startsWith(kind)), before.length);
  x("windowactivate", await windowNamed("Cell")); await sleep(200); x("key", "Escape");

  await p.click("css:[data-page=market]");
  await p.click(`Install ${called}`);
  check("the extension says what it adds to Cell first", await p.sees(`Install ${called} in Cell?`) && await p.sees("a kind of binding that any app can use"));
  if (server) check("and what it downloads, and from where", await p.sees("from https://github.com/versity/versitygw/releases/") && await p.sees("35\u00a0MB to download, and 77\u00a0MB on this computer") && !existsSync(programs));
  await sleep(400); // It fades in.
  shot("kinds-install");
  await p.click("css:dialog .ui-main");
  if (server) { await p.until("on its way", () => p.run(() => /\d+.MB of \d+.MB/.test(document.querySelector("dialog .far")?.innerText ?? "")), 300); shot("kinds-getting"); }
  check("it runs once it's in", await p.sees("1 running", 60000));
  await p.until("done", () => p.run((n) => [...document.querySelectorAll("#market button")].some((b) => b.getAttribute("aria-label") === n), `Manage ${called}`)); await sleep(400);
  shot("kinds-runs");

  const share = async (which, others) => {
    await p.click(`css:#side [data-app="${which.id}"]`);
    await p.tab("workers");
    await p.click("css:.choose[data-key='web/b/FILES/kind']");
    await sleep(300);
    const now = await kinds();
    await p.run((v) => document.querySelector(`.choices:popover-open [data-value="${v}"]`).scrollIntoView({ block: "nearest" }), from);
    x("mousemove", "5", "5");
    await sleep(300);
    shot(`kinds-list-${which.id.split(".").at(-1)}`);
    await p.click(`css:.choices:popover-open [data-value="${from}"]`);
    await p.fill("[data-key='web/b/FILES/to']", "photos");
    if (others) check("it says who has the same one", await p.sees(`Shared with ${others}`));
    shot(`kinds-chosen-${which.id.split(".").at(-1)}`);
    await p.until("ready", async () => p.run(() => document.querySelector(".save .ui-main")?.disabled === false));
    await p.click("Save");
    await p.until("saved", async () => which.bucket().from === from);
    return now;
  };
  const after = await share(camera);
  check("its kind is in the list, with its own line", after.length === 15 && after.at(-1) === `${kind}: ${about}`, after.at(-1));
  check("choosing it is saved", JSON.stringify(camera.bucket()) === JSON.stringify({ from, name: "photos" }), JSON.stringify(camera.bucket()));
  await share(album, "Camera");

  await p.click("Back to Album");
  await p.click("Start Album");
  await p.sees("2 running");
  await sleep(1200);
  check("the second app starts out empty", !(await yellow()));
  await p.click(`css:#side [data-app="${camera.id}"]`);
  await p.click("Start Camera");
  await p.sees("3 running");
  await sleep(1200);
  x("key", "Tab"); await sleep(200); x("key", "space");
  await sleep(1500);
  x("key", "slash"); await sleep(500); x("type", "--delay", "15", picture.slice(1)); await sleep(300); x("key", "Return");
  check("a picture goes into the first", await shows());
  shot("kinds-camera");
  await p.click(`css:#side [data-app="${album.id}"]`);
  await p.tab("workers");
  await p.click("Restart");
  await p.sees("Running on port");
  await p.click("Back to Album");
  check("and is in the second", await shows());
  shot("kinds-album");
  await p.tab("storage");
  check("whose settings say who keeps it", await p.sees(`photos is shared, and ${called} keeps it.`));
  await p.click(`css:#side [data-app="${S}"]`);
  await p.tab("storage");
  check("the extension has the one copy", await p.until("one", async () => (server ? /server\s+Service\s+\d+.KB/ : /shared\s+Bucket\s+1.file\s+8.KB/).test(await p.text())));

  const pids = [camera.id, album.id, S].map(pidOf);
  check("closing Cell stops the extension too", await p.quit("Cell") && await gone(pids));
  await launched();
  await p.sees("3 running", 15000);
  await p.click(`css:#side [data-app="${album.id}"]`);
  check("the picture is there the next time", await shows());

  await p.click(`css:#side [data-app="${S}"]`);
  await p.tab("workers");
  await p.click("Remove");
  check("removing the extension says who uses it", await p.sees("What it gives Camera, Album stops working until it's back."));
  await p.click("css:dialog .ui-main");
  await p.until("gone", () => p.run((id) => !document.querySelector(`#side [data-app="${id}"]`), S));
  await p.click(`css:#side [data-app="${album.id}"]`);
  await p.tab("workers");
  check("then the kind is missing from there, and said to be", await p.sees(`${from} (missing)`));
  await p.click("Restart");
  await p.tab("logs");
  check("and the app's log says why it gets nothing", await p.sees(`comes from the extension ${S}, which isn't running`, 15000));
  check("the files stay", existsSync(join(data, "apps", S, server ? "services/server/files/cell/photos.~" : "buckets/shared/objects")));
  if (server) check("and its program is deleted", got().length === 0, got().join());
  await p.quit("Cell");
} catch (e) {
  shot("failure");
  check("the test ran to its end", false, `${e.stack}\n${await p?.text().catch(() => "")}`);
  await p?.quit("Cell").catch(() => {});
}
finish();

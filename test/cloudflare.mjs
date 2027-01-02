// Milestone 6: the Wrangler projects made from app.json, under a dry run and under `wrangler dev`.
// It needs no account. Wrangler isn't a dependency of this repo: npx fetches it, or set WRANGLER.
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { createHmac } from "node:crypto";
import { cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isDeepStrictEqual } from "node:util";
import { buckets, check, finish, nodeApp, nodeSays, queues, site, sleep, temp, until, wasmApp, wasmSays } from "./lib.mjs";

const wrangler = process.env.WRANGLER ? [process.env.WRANGLER] : ["npx", "--yes", "wrangler@4.177.0"];
const env = { ...process.env, WRANGLER_SEND_METRICS: "false", CI: "1" };
const make = (name, dir = `examples/${name}`) => {
  const said = execFileSync("node", ["scripts/cloudflare.mjs", dir]).toString();
  return { out: `dist/cloudflare/${name}`, said, configs: [...said.matchAll(/^ {2}npx wrangler deploy -c (\S+)/gm)].map((m) => m[1]) };
};
const deploys = (p) => p.configs.map((c) => spawnSync(wrangler[0], [...wrangler.slice(1), "deploy", "--dry-run", "-c", c], { cwd: p.out, env }))
  .every((r) => r.status === 0 || console.log(String(r.stderr)));
const dev = async (p, port, first) => {
  const args = [first, ...p.configs.filter((c) => c !== first)].flatMap((c) => ["-c", c]);
  const child = spawn(wrangler[0], [...wrangler.slice(1), "dev", ...args, "--port", port, "--ip", "127.0.0.1", "--inspector-port", port + 1, "--persist-to", join(temp, String(port))], { cwd: p.out, env, detached: true, stdio: ["ignore", "pipe", "pipe"] });
  let log = "";
  for (const s of [child.stdout, child.stderr]) s.on("data", (d) => (log += d));
  const origin = `http://127.0.0.1:${port}`;
  for (let i = 0; ; i++) {
    try { await fetch(origin); break; } catch { if (i > 200) throw new Error(`wrangler dev didn't start: ${log}`); await sleep(150); }
  }
  return { origin, stop: () => { try { process.kill(-child.pid, "SIGTERM"); } catch { /* it's gone */ } } };
};

const stops = [];
try {
  const notes = make("notes"), chat = make("chat");
  check("a stand-in replaces the native vault", notes.said.includes("src/vault.cloudflare.ts answers in place of the native service vault"));
  check("it says that the address is public", notes.said.includes("anyone with its address can"));
  check("each Worker comes after the ones it needs", notes.configs.at(-1) === "dev-example-notes.jsonc" && chat.configs.indexOf("dev-example-chat.jsonc") < chat.configs.indexOf("dev-example-chat-lines.jsonc"), chat.configs.join(" "));
  const vars = join(notes.out, ".dev.vars");
  writeFileSync(vars, "SIGNING_KEY=local-key\nAUTHOR=Ada\n");
  make("notes");
  check("making it again keeps .dev.vars", readFileSync(vars, "utf8").includes("local-key"));
  const refused = spawnSync("node", ["scripts/cloudflare.mjs", "examples/chat-tools"]);
  check("an extension isn't deployed on its own", refused.status === 1 && /is an extension of/.test(refused.stderr));
  check("both apps pass a dry run", deploys(notes) && deploys(chat));

  const bucket = make("bucket", "test/bucket"), files = make("files");
  check("it says which buckets to make first", files.said.includes("npx wrangler r2 bucket create dev-example-files-files ") && files.said.indexOf("bucket create") < files.said.indexOf("wrangler deploy"));
  check("apps with buckets pass a dry run", deploys(bucket) && deploys(files));
  const shared = join(temp, "shared"), binding = (b) => writeFileSync(join(shared, "app.json"), readFileSync("examples/files/app.json", "utf8").replace('{ "bucket": "files" }', JSON.stringify(b)));
  cpSync("examples/files", shared, { recursive: true });
  binding({ bucket: { from: "dev.example.shared-bucket/bucket", name: "photos" } });
  check("a bucket that apps share has the same name for all of them", make("shared", shared).said.includes("npx wrangler r2 bucket create photos "));
  binding({ added: { from: "dev.example.greeter/hello", name: "en" } });
  const none = spawnSync("node", ["scripts/cloudflare.mjs", shared]);
  check("what isn't there is refused", none.status === 1 && /what an extension of Cell adds isn't there, except buckets/.test(none.stderr));
  const clock = make("clock", "test/clock"), read = (f) => JSON.parse(readFileSync(join(clock.out, f)));
  check("schedules are Cron Triggers", read("dev-example-clock.jsonc").triggers.crons.join() === "* * * * *,0 0 1 1 *" && read("dev-example-clock-late.jsonc").triggers.crons.join() === "30 2 * * *" && clock.said.includes("Cron Triggers"));
  check("and pass a dry run", deploys(clock));
  const reach = make("reach", "test/reach"), news = make("reach-news", "test/reach-news");
  check("it says what doesn't hold there", ["gets the secret KEY itself there", "has no HERE: http://localhost:8803", "Deploy dev.example.news first", "\"network\" in app.json doesn't hold"].every((s) => reach.said.includes(s)), reach.said);
  // Only what the other app offers to all is there, so a binding to anything else has nothing to lead to.
  const file = join(reach.out, "dev-example-reach-keyed.jsonc"), keyed = JSON.parse(readFileSync(file));
  writeFileSync(file, JSON.stringify({ ...keyed, services: keyed.services.filter((s) => s.binding !== "HIDDEN") }));
  check("apps that ask each other pass a dry run", deploys(news) && deploys(reach));
  const both = await dev({ ...reach, configs: [...reach.configs, ...news.configs.map((c) => `../reach-news/${c}`)] }, 8857, "dev-example-reach.jsonc");
  stops.push(both.stop);
  const asked = await (await fetch(`${both.origin}/keyed?${new URLSearchParams({ to: "NEWS", url: "http://content/items?q=1", body: "hi" })}`)).json();
  check("one asks the other with the same code, which knows who asks", asked.text === "dev.example.reach POST /items?q=1 hi", JSON.stringify(asked));
  const boxes = make("containers"), agent = make("agent", "test/agent"), config = (p, f) => JSON.parse(readFileSync(join(p.out, f)));
  const one = config(boxes, "dev-example-boxes.jsonc"), many = config(agent, "dev-example-agent.jsonc");
  check("containers are Cloudflare's, by name or with one image", one.containers[0].images.base.dockerfile.endsWith("Dockerfile") && many.containers.find((c) => c.class_name === "Agent")?.image.endsWith("Dockerfile"), JSON.stringify([one.containers, many.containers]));
  const docker = spawnSync("docker", ["info"]).status === 0;
  check(docker ? "and pass a dry run" : "their dry run needs Docker, and waits", !docker || (deploys(boxes) && deploys(agent)));
  const b = await dev(bucket, 8851, "dev-example-bucket.jsonc");
  stops.push(b.stop);
  const wrong = await buckets(b.origin);
  check("the same code gets the same answers from buckets there", wrong.length === 0, wrong.join("\n"));

  const queue = make("queue", "test/queue");
  check("it says which queues to make first", queue.said.includes("npx wrangler queues create dev-example-queue-main ") && queue.said.includes("sends each event to the queues that follow it"));
  check("an app with queues passes a dry run", deploys(queue));
  const other = spawnSync("node", ["scripts/cloudflare.mjs", "test/follower"]);
  check("one that follows another app's topic is refused", other.status === 1 && /apps can't follow each other's topics there/.test(other.stderr));
  const q = await dev(queue, 8861, "dev-example-queue.jsonc");
  stops.push(q.stop);
  const answers = await queues((path, opts) => fetch(q.origin + path, opts)), right = JSON.parse(readFileSync("test/queue/expected.json"));
  const not = Object.keys(right).filter((k) => !isDeepStrictEqual(answers[k], right[k]));
  check("the same code gets the same from queues there", not.length === 0, not.map((k) => `${k} is ${JSON.stringify(answers[k])}`).join("\n"));

  const files2 = make("site", "test/site");
  check("an app with folders of files passes a dry run", deploys(files2));
  const s = await dev(files2, 8881, "dev-example-site.jsonc");
  stops.push(s.stop);
  const served = await site(s.origin), want = JSON.parse(readFileSync("test/site/expected.json"));
  const differs = Object.keys(want).filter((k) => !isDeepStrictEqual(served[k], want[k]));
  check("and they're served the same there", differs.length === 0, differs.map((k) => `${k} is ${JSON.stringify(served[k])}`).join("\n"));

  const node = make("node", nodeApp("node"));
  const nd = await dev(node, 8895, "dev-example-node.jsonc");
  stops.push(nd.stop);
  const said = await (await fetch(nd.origin)).json();
  check("packages get Node's modules by their short names there", deploys(node) && isDeepStrictEqual(said, nodeSays), JSON.stringify(said));

  const compiled = make("wasm", wasmApp());
  const cd = await dev(compiled, 8897, "dev-example-wasm.jsonc");
  stops.push(cd.stop);
  const sums = await (await fetch(cd.origin)).json();
  check("packages with a .wasm file work there too, and each Worker has its own", deploys(compiled) && isDeepStrictEqual(sums, wasmSays), JSON.stringify(sums));

  const loader = make("loader", "test/loader");
  check("an app that loads code passes a dry run, and it says what that needs", deploys(loader) && loader.said.includes("needs a paid Workers plan"));
  const l = await dev(loader, 8891, "dev-example-loader.jsonc");
  stops.push(l.stop);
  const calls = await (await fetch(`${l.origin}/calls`)).json(), known = JSON.parse(readFileSync("test/loader/expected.json"));
  const unlike = Object.keys(known).filter((k) => !isDeepStrictEqual(calls[k], known[k]));
  check("and loads it the same there", unlike.length === 0, unlike.map((k) => `${k} is ${JSON.stringify(calls[k])}`).join("\n"));

  // Classes that were renamed, moved and deleted, in the words that Cloudflare has for it.
  const moved = join(temp, "moved");
  mkdirSync(moved);
  const classes = (names) => `import { DurableObject } from "cloudflare:workers";\n${names.map((n) => `export class ${n} extends DurableObject {}`).join("\n")}\nexport default { fetch: () => new Response("ok") };`;
  writeFileSync(join(moved, "web.js"), classes(["Space"]));
  writeFileSync(join(moved, "api.js"), classes(["Log"]));
  writeFileSync(join(moved, "app.json"), JSON.stringify({ id: "dev.test.moved", name: "Moved", entry: "web", compatibilityDate: "2026-12-01", workers: {
    web: { main: "web.js", objects: { Space: {}, Room: { state: "renamed", renamedTo: "Space" }, Log: { state: "transferred", transferredTo: "api" }, Old: { state: "deleted" } }, bindings: { S: { object: "Space" } } },
    api: { main: "api.js", objects: { Log: {} }, bindings: { L: { object: "Log" } } },
  } }));
  const mv = make("moved", moved), its = (f) => JSON.parse(readFileSync(join(mv.out, f))), live = { type: "durable-object", storage: "sqlite" };
  check("what became of a class is in the same words there", isDeepStrictEqual(its("dev-test-moved.jsonc").exports, { Space: live, Room: { type: "durable-object", state: "renamed", renamed_to: "Space" }, Log: { type: "durable-object", state: "transferred", transferred_to: "dev-test-moved-api" }, Old: { type: "durable-object", state: "deleted" } }), JSON.stringify(its("dev-test-moved.jsonc").exports));
  const expects = its("dev-test-moved-api.transfer.jsonc");
  check("the Worker that gets one says first that it expects it, without a binding", expects.exports.Log.state === "expecting-transfer" && expects.exports.Log.transfer_from === "dev-test-moved" && expects.durable_objects.bindings.length === 0);
  check("the one that lets go comes before the other, and it says what's deleted", mv.configs.join() === "dev-test-moved.jsonc,dev-test-moved-api.jsonc" && mv.said.includes("-c dev-test-moved-api.transfer.jsonc` once before the others") && mv.said.includes("deletes all that the class Old has stored there"), mv.configs.join());
  check("all of them pass a dry run", deploys({ ...mv, configs: [...mv.configs, "dev-test-moved-api.transfer.jsonc"] }));

  // Nobody there asks an app what it's in the middle of.
  const busy = make("busy", "test/busy"), bz = await dev(busy, 8821, "dev-example-busy.jsonc");
  stops.push(bz.stop);
  // Wrangler starts the two workers in any order.
  await until(async () => (await fetch(bz.origin + "/stopping").then((r) => r.text())) === "false");
  const begun = [];
  for (const path of ["/begin", "/say?what=x", "/stopping", "/end", "/write?ms=10"]) begun.push(await (await fetch(bz.origin + path)).json());
  check("one that says what it's busy with goes on as usual there", deploys(busy) && isDeepStrictEqual(begun, [true, null, false, null, "written"]), JSON.stringify(begun));

  const job = make("job", "test/job");
  check("it says that jobs don't run there", job.said.includes("create() and get() throw"));
  const j = await dev(job, 8871, "dev-example-job.jsonc");
  stops.push(j.stop);
  const threw = await (await fetch(`${j.origin}/WORK/create`, { method: "POST", body: "{}" })).json();
  check("and a worker that starts one hears why", /native programs don't run on Cloudflare/.test(threw.threw), JSON.stringify(threw));

  const folder = make("folder", "test/folder");
  check("it says that there are no folders there", folder.said.includes("There are no folders of anyone's computer there"));
  const f = await dev(folder, 8911, "dev-example-folder.jsonc");
  stops.push(f.stop);
  const told = async (call, ...args) => (await fetch(`${f.origin}/FILES/${call}`, { method: "POST", body: JSON.stringify(args) })).json();
  check("and a worker can tell, as it can here before one is chosen", (await told("info")) === null && /no folder is chosen/.test((await told("list")).threw) && /no folder is chosen/.test((await told("delete", "x")).threw));

  const desk = make("desk", "test/desk");
  check("it says what of the desktop isn't there", ["Notifications don't show there", "no file dialogs", "no menus and no icon"].every((s) => desk.said.includes(s)), desk.said);
  const k = await dev(desk, 8921, "dev-example-desk.jsonc");
  stops.push(k.stop);
  const asks = async (path, ...args) => (await fetch(`${k.origin}/${path}`, { method: "POST", body: JSON.stringify(args) })).json();
  const standIns = [await asks("NOTES/show", { title: "x" }), await asks("NOTES/remove", "x"), await asks("FILES/available"), await asks("FILES/open", {}), await asks("FILES/save", {}), await asks("MENUS/setMenu", []), await asks("MENUS/setTray", null)];
  check("and a worker can tell, with the same calls", JSON.stringify(standIns) === "[false,false,false,[],null,false,false]", JSON.stringify(standIns));

  const n = await dev(notes, 8831, "dev-example-notes.jsonc");
  stops.push(n.stop);
  const post = (path, body) => fetch(n.origin + path, { method: "POST", body: JSON.stringify(body) }).then((r) => r.json());
  const [note] = await post("/api/notes", { text: "hello" });
  check("notes are signed with the stand-in's key", note.sig === createHmac("sha256", "local-key").update("hello").digest("hex"));
  check("a secret arrives under its name", note.author === "Ada");
  const tried = await post("/api/unbound", { fetches: ["http://vault/v1/signing-key"] });
  check("the unbound worker can't reach the vault", tried.bindings.length === 0 && !tried.binding.reached && !tried["fetch http://vault/v1/signing-key"].reached, tried.bindings.join());

  const c = await dev(chat, 8841, "dev-example-chat.jsonc");
  stops.push(c.stop);
  const got = [], ws = new WebSocket(c.origin.replace("http", "ws") + "/room");
  ws.onmessage = (e) => got.push(e.data);
  await new Promise((r, j) => { ws.onopen = r; ws.onerror = () => j(new Error("the WebSocket was refused")); });
  ws.send("/roll 2d6");
  for (let i = 0; i < 100 && got.length < 2; i++) await sleep(30);
  check("a room works, and finds no extensions", got.join() === "/roll 2d6,No commands are installed.", got.join());
  const opened = await fetch(`${c.origin}/open?room=tea`, { method: "POST" }).then((r) => r.json());
  check("opening a window does nothing, and says so", opened.opened === false && opened.path === "/?room=tea");
  ws.close();
} catch (e) {
  check("the test ran to its end", false, e.stack);
}
for (const stop of stops) stop();
await sleep(500);
finish();

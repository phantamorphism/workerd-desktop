// Folders that someone chose for an app: what a worker gets, and that nothing outside of them is in reach. With `ssh` after it
// the folder is on another computer, as far as Cell knows, and everything has to be the same.
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, realpathSync, renameSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { connect } from "node:net";
import { join } from "node:path";
import { check, finish, host, sleep, temp as made } from "./lib.mjs";
import { computer } from "./sshd.mjs";

// Where it really is, as on another computer there may be no link on the way.
const temp = realpathSync(made), far = process.argv[2] === "ssh" && await computer();
const F = "dev.example.folder", mine = join(temp, "mine"), root = join(mine, "Holiday");
mkdirSync(join(root, "2026"), { recursive: true });
writeFileSync(join(root, "a.txt"), "inside");
writeFileSync(join(root, "2026/é ü#?%41.txt"), "odd name");
writeFileSync(join(mine, "secret.txt"), "outside");
const h = await host(join(temp, "folders"), far?.env);
let w;
const ask = (binding, call, ...args) => w.json(`/${binding}/${call}`, args);
const at = (binding, call, path, more = "") => `/${binding}/${call}?path=${encodeURIComponent(path)}${more}`;
const read = async (path, range, binding = "FILES") => { const r = await w.get(at(binding, "read", path), range ? { headers: { range } } : {}); return { status: r.status, text: await r.text(), type: r.headers.get("content-type"), range: r.headers.get("content-range"), etag: r.headers.get("etag") }; };
const put = (path, body, binding = "FILES") => w.get(at(binding, "put", path), { method: "POST", body }).then((r) => r.json());
const choose = (name, how, dir) => h.ask(`folder ${F} ${name}${dir ? ` ${how} ${far ? "studio:" : ""}${dir}` : ""}`);
const says = (r, text) => r?.threw?.includes(text) || r?.text?.includes?.(text);

try {
  let r = await h.start("test/folder");
  check("an app that asks for folders starts without them", r.status?.state === "running", r.error);
  w = await h.window(F);
  check("it can tell that there is none", (await ask("FILES", "info")) === null && (await ask("PICTURES", "info")) === null);
  check("and the calls say so", says(await ask("FILES", "list"), "no folder is chosen for files") && says(await put("x", "x"), "no folder is chosen"));

  await choose("files", "w", root);
  r = await ask("FILES", "info");
  check("one that's chosen is there at once, by its own name alone", JSON.stringify(r) === '{"available":true,"name":"Holiday","write":true}', JSON.stringify(r));
  check("the other one isn't", (await ask("PICTURES", "info")) === null);
  r = await ask("FILES", "list");
  check("it lists what's in there", r.entries.map((e) => `${e.name} ${e.kind} ${e.size ?? ""}`).join("|") === "2026 folder |a.txt file 6" && r.cursor === null, JSON.stringify(r));
  check("a file comes back, and says nothing of what it is", (r = await read("a.txt")).text === "inside" && r.type === "application/octet-stream" && /^"/.test(r.etag), JSON.stringify(r));
  check("so does one with an odd name", (await read("2026/é ü#?%41.txt")).text === "odd name");
  check("and a part of one", (r = await read("a.txt", "bytes=2-3")).status === 206 && r.text === "si" && r.range === "bytes 2-3/6" && (await read("a.txt", "bytes=9-")).status === 416, JSON.stringify(r));
  check("one that isn't there is null", (await read("nope")).text === "null" && (await ask("FILES", "stat", "no/pe")) === null && (await ask("FILES", "list", "nope")) === null);
  check("no error and no answer says where it is", !JSON.stringify([await ask("FILES", "stat", ""), await ask("FILES", "read", "2026"), await ask("FILES", "delete", "2026"), await ask("FILES", "stat", "..")]).includes(temp));

  // Writing.
  r = await put("new/deep/b.txt", "hello");
  check("it writes, and makes the folders for it", r.size === 5 && readFileSync(join(root, "new/deep/b.txt"), "utf8") === "hello", JSON.stringify(r));
  const was = (await ask("FILES", "stat", "a.txt")).etag;
  await put("a.txt", "changed");
  check("a file that changed has another etag", was !== (await ask("FILES", "stat", "a.txt")).etag && readFileSync(join(root, "a.txt"), "utf8") === "changed");
  const t = Date.now();
  r = await w.json(at("FILES", "fill", "big.bin", "&chunks=200"));
  check("a large file streams in", statSync(join(root, "big.bin")).size === 200 * 1024 * 1024, `${Date.now() - t} ms`);
  const big = await w.get(at("FILES", "read", "big.bin"));
  let size = 0;
  for await (const part of big.body) size += part.length;
  check("and out", size === 200 * 1024 * 1024, `${Date.now() - t} ms for both`);
  check("it deletes a file, and only an empty folder", (await ask("FILES", "delete", "big.bin")) === true && !existsSync(join(root, "big.bin")) && says(await ask("FILES", "delete", "new"), "has something in it") && (await ask("FILES", "delete", "gone")) === false);

  // What breaks off. The server says that there's more to come, one way or the other, and goes away.
  const server = createServer((req, res) => { if (req.url === "/length") res.setHeader("content-length", 1_000_000); res.write("half"); setTimeout(() => res.destroy(), 150); }).listen(0, "127.0.0.1");
  await new Promise((r) => server.once("listening", r));
  const from = `http://127.0.0.1:${server.address().port}`, whole = readFileSync(join(root, "a.txt"), "utf8"), broke = [];
  for (const how of ["error&from=", `fetch&from=${from}/length`, `fetch&from=${from}/chunks`, `through&from=${from}/length`, `through&from=${from}/chunks`]) broke.push(await w.json(at("FILES", "broken", "a.txt", `&how=${how}`)));
  const gone = connect(new URL(w.origin).port, "127.0.0.1");
  gone.write(`POST ${at("FILES", "broken", "a.txt", "&how=upload")} HTTP/1.1\r\nHost: x\r\nCookie: ${w.cookie}\r\nContent-Length: 1000000\r\n\r\nhalf`);
  await sleep(300); gone.destroy(); await sleep(500);
  server.close();
  check("a write that breaks off says so, and leaves the file as it was", broke.every((b) => b.threw) && broke[0].threw === "no more" && readFileSync(join(root, "a.txt"), "utf8") === whole && !readdirSync(root).some((f) => f.startsWith(".cell")), JSON.stringify(broke));
  check("an empty file can be written", (await ask("FILES", "write", "empty.txt", "")).size === 0 && (await ask("FILES", "write", "none.txt", null)).size === 0 && (await ask("FILES", "delete", "empty.txt")) && (await ask("FILES", "delete", "none.txt")));

  // Out of the folder.
  const out = ["../secret.txt", "2026/../../secret.txt", "..", "/etc/passwd", join(mine, "secret.txt"), "./a.txt", "2026//x", "a.txt/", "..%2fsecret.txt", "%2e%2e/secret.txt", "%2e%2e%2fsecret.txt", "..%252fsecret.txt", "..\\secret.txt", "．．/secret.txt", "..%c0%afsecret.txt", "a.txt\0/../../secret.txt", "..;/secret.txt"];
  const leaks = [];
  for (const path of out) {
    for (const got of [(await read(path)).text, JSON.stringify(await ask("FILES", "stat", path)), JSON.stringify(await ask("FILES", "list", path))]) if (got !== "null" && !/isn't a path in the folder/.test(got)) leaks.push(`${path}: ${got}`);
    await put(path, "written");
    await ask("FILES", "delete", path);
  }
  check("no path leads out of it, encoded or not", leaks.length === 0 && readFileSync(join(mine, "secret.txt"), "utf8") === "outside" && readdirSync(mine).sort().join() === "Holiday,secret.txt", leaks.join(" | ") || readdirSync(mine).join());
  // The same as a page would send it: the address is all that it has.
  const raw = [];
  for (const q of ["..%2Fsecret.txt", "%2E%2E%2Fsecret.txt", "..%252Fsecret.txt", "%252e%252e%252fsecret.txt", "a.txt%2F..%2F..%2Fsecret.txt", "a.txt%26path%3D..%2Fsecret.txt", "a.txt%23%2F..%2F..%2Fsecret.txt"]) raw.push(await (await w.get(`/FILES/read?path=${q}`)).text());
  check("nor in an address", raw.every((t) => t === "null" || /isn't a path/.test(t)), raw.join(" | "));
  symlinkSync(join(mine, "secret.txt"), join(root, "link.txt"));
  symlinkSync(mine, join(root, "up"));
  symlinkSync("a.txt", join(root, "near.txt"));
  symlinkSync(join(mine, "made.txt"), join(root, "nowhere.txt"));
  const links = [await read("link.txt"), await read("up/secret.txt"), await read("near.txt"), await ask("FILES", "list", "up"), await put("link.txt", "x"), await put("nowhere.txt", "x"), await put("up/made.txt", "x"), await put("up/made/it.txt", "x"), await ask("FILES", "delete", "up/secret.txt")];
  check("no link is followed, to read or to write", links.every((l) => says(l, "is a link")) && readFileSync(join(mine, "secret.txt"), "utf8") === "outside" && readdirSync(mine).length === 2, JSON.stringify(links.filter((l) => !says(l, "is a link"))));
  check("a list says which ones they are", (await ask("FILES", "list")).entries.filter((e) => e.kind === "link").map((e) => e.name).join() === "link.txt,near.txt,nowhere.txt,up");
  execFileSync("mkfifo", [join(root, "pipe")]);
  check("a pipe isn't waited for", says(await read("pipe"), "isn't an ordinary file"));
  check("there's no such call for another name", (await h.ask(`folder ${F} other w ${mine}`)) && !JSON.stringify(await ask("FILES", "list", "")).includes("secret"));

  // To read only.
  await choose("pictures", "w", root);
  check("one that app.json only reads from stays that way, whatever was chosen", (await ask("PICTURES", "info")).write === false && says(await put("p.txt", "x", "PICTURES"), '"write": true') && (await read("a.txt", null, "PICTURES")).text === "changed");
  await choose("files", "r", root);
  check("so does one that someone only lets it read", (await ask("FILES", "info")).write === false && says(await put("p.txt", "x"), "until someone allows changes") && says(await ask("FILES", "delete", "a.txt"), "until someone allows changes") && existsSync(join(root, "a.txt")));
  r = await w.get(at("FILES", "put", "p.bin"), { method: "POST", body: new Uint8Array(30_000_000) }).then((r) => r.json());
  check("a large body that's refused says why", says(r, "until someone allows changes"), JSON.stringify(r).slice(0, 120));

  // Taken away, or gone.
  await choose("files", "w", root);
  const slow = w.json(at("FILES", "fill", "slow.bin", "&chunks=40&wait=50"));
  await sleep(600);
  await choose("files");
  r = await slow;
  check("taking it away ends a write that was under way, and leaves nothing of it", says(r, "taken away") && !readdirSync(root).some((f) => /slow|cell-write/.test(f)), JSON.stringify(r));
  check("and it's as if there had been none", (await ask("FILES", "info")) === null && says(await read("a.txt"), "no folder is chosen"));
  await choose("files", "w", root);
  await w.json(at("FILES", "fill", "large.bin", "&chunks=100"));
  const reads = (await w.get(at("FILES", "read", "large.bin"))).body.getReader();
  await reads.read();
  await choose("files");
  let got = 0;
  const cut = await (async () => { for (;;) { const { done, value } = await reads.read(); if (done) return got < 50 * 1024 * 1024; got += value.length; } })().catch(() => true);
  check("a read that was under way ends too", cut && got < 50 * 1024 * 1024, `after ${Math.round(got / 1024 / 1024)} of 100 MB`);
  await choose("files", "w", root);
  renameSync(root, `${root}-moved`);
  check("a folder that's gone says so", (await ask("FILES", "info")).available === false && says(await read("a.txt"), "isn't there now"));
  symlinkSync(mine, root);
  check("and a link in its place isn't the folder", (await ask("FILES", "info")).available === false && says(await read("secret.txt"), "isn't there now"));
  check("the app went on all the while", (await h.ask(`status ${F}`)).status.state === "running");
} catch (e) {
  check("no surprises", false, e.stack);
}
await h.quit();
await far?.stop?.();
finish();

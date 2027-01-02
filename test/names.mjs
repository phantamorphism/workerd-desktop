// Whose names get looked up. A name can carry something out by itself, so an app with no network may not have any asked for.
// It needs Linux, where it can have a network of its own with a name server that writes down what it's asked.
import { spawnSync } from "node:child_process";
import { createSocket } from "node:dgram";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, finish, host, temp } from "./lib.mjs";

const INSIDE = "NAMES_INSIDE", N = "dev.example.names";
if (!process.env[INSIDE]) {
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/_proxy$/i.test(k)));
  const own = (...args) => spawnSync("unshare", ["--user", "--map-root-user", "--mount", "--net", ...args], { stdio: "inherit", env: { ...env, [INSIDE]: "1" } });
  if (own("true").status !== 0) { console.log("skipped: there can't be a network of its own here"); process.exit(0); }
  process.exit(own(process.execPath, ...process.argv.slice(1)).status ?? 1);
}

const run = (...c) => spawnSync(c[0], c.slice(1), { stdio: ["ignore", "ignore", "inherit"] }).status === 0;
writeFileSync(join(temp, "resolv.conf"), "nameserver 127.0.0.1\n");
const up = "import fcntl,socket,struct; fcntl.ioctl(socket.socket(), 0x8914, struct.pack('16sH14x', b'lo', 0x41))";
if (!run("sh", "-c", `ip link set lo up 2>/dev/null || python3 -c "${up}"`) || !run("mount", "--bind", join(temp, "resolv.conf"), "/etc/resolv.conf")) throw new Error("the network of its own can't be set up");
const heard = new Set(), names = createSocket("udp4");
names.on("message", (m, from) => {
  const parts = [];
  let at = 12;
  for (; m[at]; at += m[at] + 1) parts.push(m.toString("latin1", at + 1, at + 1 + m[at]));
  heard.add(parts.join(".").toLowerCase());
  // There is no such name.
  names.send(Buffer.concat([m.subarray(0, 2), Buffer.from([0x81, 0x83, 0, 1, 0, 0, 0, 0, 0, 0]), m.subarray(12, at + 5)]), from.port, from.address);
});
await new Promise((r) => names.bind(53, "127.0.0.1", r));

try {
  const h = await host(), r = await h.start("test/names"), w = await h.window(N);
  check("the app starts", r.status?.state === "running", r.error);
  /** What the name server heard while the app asked this way. */
  const asked = async (path, from) => { heard.clear(); const said = await w.json(`${path}${path.includes("?") ? "&" : "?"}from=${from}`); return { said, heard: [...heard].sort() }; };
  for (const [who, path] of [["a worker", "/own"], ["code that it loads", "/load"]]) {
    const { heard: all } = await asked(path, "open.test");
    check(`${who} with a network has names looked up, so this test would see it`, ["http", "https", "connect", "socket"].every((n) => all.includes(`${n}.open.test`)), all.join());
  }
  for (const [who, path] of [["a worker with no network", "/none?then=own"], ["code that it loads", "/none?then=load"], ["code with no network in a worker that has one", "/shut"]]) {
    const { said, heard: all } = await asked(path, "shut.test");
    check(`${who} has none looked up`, all.length === 0, all.join());
    check("and every way says that it failed", Object.keys(said).length === 10 && Object.values(said).every((s) => s.startsWith("! ")), JSON.stringify(said));
  }
  for (const [who, then] of [["a worker with a list", "own"], ["code that it loads", "load"]]) {
    const other = await asked(`/list?then=${then}`, "shut.test");
    check(`${who} has no other name looked up`, other.heard.length === 0, other.heard.join());
    const [own, below] = [await asked(`/list?then=${then}`, "own.test"), await asked(`/list?then=${then}`, "a.below.test")];
    check("only the one that's listed", own.heard.join() === "http.own.test", own.heard.join());
    check("and those below one with a star, by the ways that go over http", below.heard.join() === "events.a.below.test,get.a.below.test,http.a.below.test,socket.a.below.test,upgrade.a.below.test", below.heard.join());
  }
  await h.quit();
} catch (e) {
  check("the test ran to its end", false, e.stack);
}
names.close();
finish();

// A computer to reach over SSH: a real server on this one, with a key and settings of its own that go with the test. The `ssh`
// that Cell starts is the system's own, told to go by those and not by anyone's own keys.
import { execFileSync, spawn } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer, connect } from "node:net";
import { userInfo } from "node:os";
import { delimiter, join } from "node:path";
import { gone, sleep, temp, tree } from "./lib.mjs";

const free = () => new Promise((r) => { const s = createServer().listen(0, "127.0.0.1", () => { const { port } = s.address(); s.close(() => r(port)); }); });
const open = (port) => new Promise((r) => { const s = connect(port, "127.0.0.1").once("connect", () => { s.destroy(); r(true); }).once("error", () => r(false)); });
const find = (name) => (process.env.PATH + delimiter + "/usr/sbin").split(delimiter).map((d) => join(d, name)).find(existsSync);

/** Starts the server. `studio` is its name for `ssh`, and `env` is what Cell needs to find it. */
export async function computer() {
  const at = join(temp, "ssh"), key = (name) => { execFileSync("ssh-keygen", ["-q", "-t", "ed25519", "-N", "", "-f", join(at, name)]); return readFileSync(join(at, `${name}.pub`), "utf8"); };
  mkdirSync(join(at, "bin"), { recursive: true, mode: 0o700 });
  const hostKey = key("host"), mine = key("mine"), port = await free(), me = userInfo().username;
  key("other");
  writeFileSync(join(at, "allowed"), mine, { mode: 0o600 });
  const known = (k = hostKey) => writeFileSync(join(at, "known"), k && `[127.0.0.1]:${port} ${k.split(" ").slice(0, 2).join(" ")}\n`);
  known();
  const sets = (more = "") => writeFileSync(join(at, "sshd.conf"), `Port ${port}\nListenAddress 127.0.0.1\nHostKey ${join(at, "host")}\nPidFile none\nAuthorizedKeysFile ${join(at, "allowed")}\nStrictModes no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nPermitRootLogin yes\n${more || "Subsystem sftp internal-sftp\n"}`);
  const mineIs = (name = "mine") => writeFileSync(join(at, "config"), `Host studio\n  HostName 127.0.0.1\n  Port ${port}\n  User ${me}\n  IdentityFile ${join(at, name)}\n  IdentitiesOnly yes\n  IdentityAgent none\n  UserKnownHostsFile ${join(at, "known")}\n  GlobalKnownHostsFile /dev/null\n  ForwardAgent yes\n  ControlMaster auto\n  ControlPath ${join(at, "shared")}\n  ControlPersist yes\n`);
  sets(); mineIs();
  writeFileSync(join(at, "bin/ssh"), `#!/bin/sh\nexec ${find("ssh")} -F '${join(at, "config")}' "$@"\n`);
  chmodSync(join(at, "bin/ssh"), 0o755);
  let p;
  const start = async () => {
    p = spawn(find("sshd"), ["-D", "-e", "-f", join(at, "sshd.conf")], { stdio: ["ignore", "ignore", "pipe"] });
    p.log = ""; p.stderr.on("data", (d) => (p.log += d));
    for (let i = 0; i < 100 && !(await open(port)); i++) await sleep(50);
  };
  /** Takes the server and all its connections away, as when it's switched off. */
  const stop = async () => { const all = [p.pid, ...tree(p.pid).map((t) => t.pid)]; for (const pid of all.reverse()) try { process.kill(pid, "SIGKILL"); } catch { /* gone */ } await gone(all); };
  await start();
  return { port, me, known, mineIs, sets, start, stop, shared: join(at, "shared"), log: () => p.log, hostKey, otherKey: readFileSync(join(at, "other.pub"), "utf8"), env: { PATH: join(at, "bin") + delimiter + process.env.PATH } };
}
/** The `ssh` processes that this process has started, by way of Cell. */
export const lines = (pid) => tree(pid).filter((t) => /\bssh\b.*-s -- /.test(t.args)).map((t) => t.pid);

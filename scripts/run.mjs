// Builds and runs one of the desktop programs: run.mjs manager, or run.mjs shell <app folder>.
import { spawn, spawnSync } from "node:child_process";

const [program, ...args] = process.argv.slice(2);
if (program === "shell" && !args.length) {
  console.error("Name an app's folder, for example: npm start examples/notes");
  process.exit(2);
}
for (const [cmd, ...rest] of [["node", "scripts/prepare.mjs"], ["cargo", "build", "--workspace", "--bins"]]) {
  const { status } = spawnSync(cmd, rest, { stdio: "inherit" });
  if (status) process.exit(status);
}
const child = spawn(`target/debug/${program}`, args, { stdio: "inherit" });
child.on("exit", (code) => process.exit(code ?? 1));
// Ctrl-C reaches the program by itself. This waits for it to finish.
process.on("SIGINT", () => {});

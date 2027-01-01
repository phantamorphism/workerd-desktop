// Backups to a bucket, on the small server in test/s3.mjs. With S3_ENDPOINT, S3_BUCKET and AWS_ACCESS_KEY_ID and
// AWS_SECRET_ACCESS_KEY the same goes to a real one, apart from what only a server that misbehaves can show.
import { cpSync, existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { cell, check, finish, sleep, temp } from "./lib.mjs";
import { s3 } from "./s3.mjs";

const K = "dev.example.kept", real = process.env.S3_ENDPOINT, keep = { ...process.env };
// Another server in this test's own process would otherwise be looked for at a proxy.
for (const name of ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy", "AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY", "AWS_REGION"]) if (!real || name.startsWith("AWS")) delete process.env[name];
const server = real ? { endpoint: real, bucket: keep.S3_BUCKET, region: keep.AWS_REGION ?? "us-east-1", id: keep.AWS_ACCESS_KEY_ID, secret: keep.AWS_SECRET_ACCESS_KEY, asked: [] } : await s3({ page: 3 });
const prefix = `cell-test-${Date.now()}`, to = `s3://${server.bucket}/${prefix}`, at = ["--endpoint", server.endpoint, "--region", server.region];
const keys = { AWS_ACCESS_KEY_ID: server.id, AWS_SECRET_ACCESS_KEY: server.secret };
const dir = join(temp, "apps/kept");
cpSync("test/kept", dir, { recursive: true });
const one = cell("one"), two = cell("two");
/** Everything in a folder, as one text. */
const all = (folder) => readdirSync(folder, { recursive: true }).map((f) => join(folder, f)).filter((f) => existsSync(f) && statSync(f).isFile() && !f.includes("secrets.json")).map((f) => readFileSync(f, "latin1")).join("\n");

try {
  await one.start(dir);
  await one.ask("start", { id: K });
  let get = await one.app(K);
  for (let i = 0; i < 6; i++) { await get("/add?pad=5000"); await get("/put?size=300000"); }

  // What can be wrong, in words that help.
  const says = async (env, ...args) => { one.says = env; const r = await one.cli("backup", ...args); one.says = {}; return r; };
  let r = await says({}, "--to", to, ...at);
  check("without a key it says so", r.code === 1 && /access key isn't set/.test(r.err), r.err.trim());
  r = await says({ ...keys, AWS_ACCESS_KEY_ID: "AKIDNOBODY" }, "--to", to, ...at);
  check("an unknown key", r.code === 1 && /doesn't know this access key/.test(r.err), r.err.trim());
  r = await says({ ...keys, AWS_SECRET_ACCESS_KEY: "wrong" }, "--to", to, ...at);
  check("a wrong secret", r.code === 1 && /isn't the one of this access key/.test(r.err) && !r.err.includes("wrong"), r.err.trim());
  r = await says(keys, "--to", "s3://no-such-bucket-here", ...at);
  check("no such bucket", r.code === 1 && /there is no bucket no-such-bucket-here/.test(r.err), r.err.trim());
  check("no region", /--region/.test((await says(keys, "--to", to)).err) && /go with/.test((await says(keys, "--region", "x")).err));
  check("nothing of that is kept", (await one.ask("backup_settings")).to === undefined && !existsSync(join(one.data, "settings.json")) && !existsSync(join(one.data, "secrets.json")));

  r = await says(keys, "--to", to, ...at);
  check("the right one takes every app there", r.code === 0 && r.out.includes(`the bucket ${server.bucket}/${prefix} at `) && /copied as/.test(r.out), r.err || r.out.trim());
  check("the secret key is with the secrets and nowhere else", !all(one.data).includes(server.secret) && readFileSync(join(one.data, "secrets.json"), "utf8").includes(server.secret));
  const first = (await one.copies(K))[0], before = { main: await get("/state"), files: await get("/files") };
  for (let i = 0; i < 3; i++) { await get("/add"); await get("/put?size=100000"); }
  const asked = server.asked.length, second = await one.ask("back_up", { id: K });
  check("only what changed goes there", second.copy && second.sent < 400_000, `${second.sent} bytes`);
  if (!real) check("and no request more than that takes", server.asked.slice(asked).filter((a) => a.startsWith("PUT")).length < 12, server.asked.slice(asked).join(", ").slice(0, 300));

  const back = await one.ask("restore", { id: K, by: first.by, check: first.check });
  get = await one.app(K);
  check("it comes back whole", back.before && JSON.stringify({ main: await get("/state"), files: await get("/files") }) === JSON.stringify(before), back.error);
  await two.start(dir);
  two.says = keys;
  r = await two.cli("backup", "--to", to, ...at);
  const over = await two.ask("restore", { id: K, by: first.by, check: first.check });
  await two.ask("start", { id: K });
  check("another Cell takes it over", !over.error && JSON.stringify(await (await two.app(K))("/state")) === JSON.stringify(before.main), over.error ?? r.err);

  // After a restart the key is still there.
  await one.stop();
  await one.start();
  await one.ask("start", { id: K });
  get = await one.app(K);
  await get("/add");
  check("it goes on after a start", (await one.ask("back_up", { id: K })).same === false);

  if (!real) {
    let n = 0;
    server.misbehave = () => (++n % 4 === 0 ? 503 : n % 7 === 0 ? "drop" : null);
    await get("/put?size=2500000");
    const shaky = await one.ask("back_up", { id: K }), restored = await one.ask("restore", { id: K, by: shaky.copy?.by, check: shaky.copy?.check });
    get = await one.app(K);
    const files = await get("/files");
    check("a server that fails now and then is no trouble", shaky.copy && !restored.error && !files.broken.length, shaky.error ?? restored.error ?? `${n} requests`);

    const count = (await one.copies(K)).length, was = await get("/state");
    await get("/put?size=3000000");
    let puts = 0;
    server.misbehave = (method, key) => (method === "PUT" && key.includes("/data/") && ++puts > 1 ? "drop" : null);
    const cut = await one.ask("back_up", { id: K });
    server.misbehave = () => null;
    check("one that goes away in the middle leaves no half copy", /can't be reached/.test(cut.error) && (await one.copies(K)).length === count, cut.error);
    check("and says when it was", /can't be reached/.test((await one.ask("backups", { id: K })).failed));
    server.misbehave = (method, key) => (method === "GET" && key.includes("/data/") ? "drop" : null);
    const no = await one.ask("restore", { id: K, by: first.by, check: first.check });
    server.misbehave = () => null;
    check("a restore that can't get everything changes nothing", /can't be reached/.test(no.error) && JSON.stringify(await get("/state")) === JSON.stringify(was) && (await one.status(K)) === "running", no.error);
    const ended = await one.ask("back_up", { id: K });
    check("the next one is whole again", ended.same === false && !(await one.ask("backups", { id: K })).failed, ended.error);

    // A bucket's list comes in pages, here of three.
    const mine = [...server.objects.keys()].filter((k) => k.startsWith(`${prefix}/${K}/${first.by}/data/`)).length;
    check("long lists come whole", mine > 9 && (await one.ask("back_up", { id: K })).same, `${mine} pieces`);
    const spoiled = [...server.objects.keys()].find((k) => k.includes(`/${first.by}/data/`) && server.objects.get(k).length > 90_000);
    server.objects.set(spoiled, Buffer.from("x"));
    const bad = [];
    for (const c of await one.copies(K)) if (c.own) bad.push((await one.ask("restore", { id: K, by: c.by, check: c.check })).error);
    check("a piece that someone changed is noticed", bad.some((e) => /is broken/.test(e)), bad.find(Boolean));
  }
  r = await one.cli("backup", "--to", "off");
  check("off is off", /Backups are off/.test(r.out));
} catch (e) {
  check("no surprises", false, e.stack);
}
for (const c of [one, two]) await c.stop().catch(() => {});
server.close?.();
await sleep(100);
finish();

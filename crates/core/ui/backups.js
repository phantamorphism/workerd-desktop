// Backups: where they go and how often, in Cell's settings, and the ones of an app, in the app's.
import { $, ask, button, bytes, check, code, desktop, empty, field, h, icon, invoke, oneOf, problem } from "./dom.js";

const many = (n, what) => `${n}\u00a0${what}${n === 1 ? "" : "s"}`;
const DAY = 86400e3;
/** What the settings say about backups, and how each app's went: `{ good, tried, failed, fails }`. */
let set = { every: 60, days: 30 }, went = {};
export async function load() {
  [set, went] = await Promise.all([invoke("backup_settings"), invoke("backup_state")]);
}
const on = () => !!set.to;

/** The apps that have gone without a backup for longer than a disk that's away for an evening explains. */
export const late = (apps) => !on() ? [] : apps.filter(({ id }) => {
  const w = went[id];
  return w?.failed && (w.good ? Date.now() - w.good > Math.max(DAY, 2 * set.every * 60e3) : w.fails >= 5);
});

// --- Where they go ---

const R2 = ".r2.cloudflarestorage.com";
/** What kind of place it is, and what each asks for. */
const host = (b) => b.endpoint.replace(/^https?:\/\//, "");
const kindOf = (b) => host(b).endsWith(R2) ? "r2" : host(b) === `s3.${b.region}.amazonaws.com` ? "s3" : "other";
const SERVICE = { r2: () => "Cloudflare R2", s3: (b) => `Amazon S3, ${b.region}`, other: (b) => host(b) };
const named = (to) => to.folder ?? [to.bucket?.bucket, to.bucket?.prefix].filter(Boolean).join("/");

/** Asks for a folder or a bucket, and takes it once Cell could write there. */
function placeForm(then) {
  const was = set.to?.bucket, text = (value, props) => h("input", { class: "ui-input", value: value ?? "", spellcheck: "false", autocomplete: "off", ...props });
  const kind = was ? kindOf(was) : "r2";
  const folder = text(set.to?.folder, { class: "ui-input ui-mono", placeholder: "/path/to/folder", autofocus: !was });
  const service = h("select", { class: "ui-input", "data-key": "backup/service", onchange: () => turn(way) }, h("option", { value: "r2" }, "Cloudflare R2"), h("option", { value: "s3" }, "Amazon S3"), h("option", { value: "other" }, "Another that speaks S3"));
  service.value = kind;
  const account = text(kind === "r2" && was ? host(was).slice(0, -R2.length) : "", { "data-key": "backup/account" });
  const endpoint = text(kind === "other" ? was.endpoint : "", { class: "ui-input ui-mono", placeholder: "https://", "data-key": "backup/endpoint" });
  const region = text(kind !== "r2" ? was.region : "", { placeholder: "eu-west-1", "data-key": "backup/region" });
  const bucket = text(was?.bucket, { "data-key": "backup/bucket" }), prefix = text(was?.prefix, { "data-key": "backup/prefix" });
  const id = text("", { "data-key": "backup/id", placeholder: was ? "The one from before" : "" }), secret = text("", { type: "password", "data-key": "backup/secret", placeholder: was ? "The one from before" : "" });
  const fields = {
    folder: h("ui-field", { class: "pick" }, h("label", {}, "Folder"), folder, desktop && button("Browse", async () => { folder.value = (await invoke("pick", { appFile: false })) ?? folder.value; })),
    service: field("Service", service), account: field("Account ID", account), endpoint: field("Address", endpoint), region: field("Region", region),
    bucket: field("Bucket", bucket, "It has to be there already, and shouldn't be public."), prefix: field("Folder in it, if you like", prefix),
    id: field("Access key ID", id), secret: field("Secret access key", secret, "Kept with the apps' secrets, and in no backup. It has to be allowed to read, write, list and delete objects in this bucket."),
  };
  let way = was ? "bucket" : "folder";
  const turn = (to) => {
    way = to;
    const at = service.value, here = { folder: way === "folder", account: at === "r2", endpoint: at === "other", region: at !== "r2" };
    for (const [name, el] of Object.entries(fields)) {
      el.hidden = name === "folder" ? way !== "folder" : way === "folder" || here[name] === false;
      const control = el.querySelector("input");
      if (control) control.required = !el.hidden && name !== "prefix" && !(name === "region" && at === "other") && !(was && ["id", "secret"].includes(name));
    }
  };
  turn(way);
  const value = (el) => el.value.trim();
  const place = () => {
    if (way === "folder") return { folder: value(folder) };
    const at = service.value, where = { r2: () => [`https://${value(account)}${R2}`, "auto"], s3: () => [`https://s3.${value(region)}.amazonaws.com`, value(region)], other: () => [value(endpoint), value(region) || "us-east-1"] }[at]();
    return { bucket: { endpoint: where[0], region: where[1], bucket: value(bucket), prefix: value(prefix).replace(/^\/+|\/+$/g, "") } };
  };
  ask({
    title: on() ? "Change where backups go" : "Where should backups go?", say: on() ? "The ones so far stay where they are, and aren't used any more." : "Another disk or a bucket, so that they're still there when this disk isn't.",
    more: [oneOf("Backups go to", [["folder", "A folder"], ["bucket", "A bucket"]], way, turn), Object.values(fields)],
    yes: on() ? "Change" : "Turn on",
    run: async () => {
      if (way === "bucket" && !value(id) !== !secret.value) throw new Error("A key has two parts: its ID and its secret.");
      await invoke("set_backup", { backup: { ...set, to: place() }, keys: way === "bucket" && value(id) ? { id: value(id), secret: secret.value } : null });
    },
    then,
  });
}

const EVERY = [[15, "Every 15 minutes"], [60, "Every hour"], [360, "Every 6 hours"], [1440, "Every day"]];

/** What Cell's own settings say about them. `tell` runs something, and draws the page again. */
export function part(apps, tell) {
  const change = (edit) => tell(() => invoke("set_backup", { backup: { ...set, ...edit }, keys: null }));
  if (!on()) return [h("p", { class: "ui-soft" }, "Off. Every app's data is only on this disk."), h("div", { class: "ui-row" }, button("Turn on", () => placeForm(() => tell(() => {})), { "aria-label": "Turn on backups" }))];
  const every = h("select", { class: "ui-input", "data-key": "backup/every", onchange: (e) => change({ every: +e.target.value }) },
    (EVERY.some(([n]) => n === set.every) ? EVERY : [...EVERY, [set.every, `Every ${set.every % 60 ? many(set.every, "minute") : many(set.every / 60, "hour")}`]].sort((a, b) => a[0] - b[0])).map(([n, name]) => h("option", { value: n }, name)));
  every.value = set.every;
  const behind = late(apps), left = apps.filter((a) => set.without?.includes(a.id));
  return [
    behind.length > 0 && problem(behind.map((a) => `${a.name}: ${went[a.id].failed}`).join("\n")),
    h("div", { class: "ui-card place" },
      h("div", { class: "ui-grow" }, h("code", { class: "ui-mono", "data-folder": "backup" }, named(set.to)), set.to.bucket && h("small", {}, SERVICE[kindOf(set.to.bucket)](set.to.bucket))),
      h("div", { class: "ui-row" },
        button("Change", () => placeForm(() => tell(() => {})), { "aria-label": "Change where backups go" }),
        button("Turn off", () => ask({ title: "Turn backups off?", say: "No more are made. The ones there are stay where they are, and you can turn this on again.", yes: "Turn off", then: () => change({ to: undefined }) }), { class: "ui-plain", "aria-label": "Turn off backups" }))),
    field("How often", every, "Only when something changed."),
    field("Keep them for, in days", h("input", { type: "number", class: "ui-input", min: 1, max: 3650, "data-key": "backup/days", value: set.days, onchange: (e) => change({ days: Math.min(3650, Math.max(1, Math.round(+e.target.value) || 30)) }) }), "All of the last day, and the last one of each day before it. The newest good one stays in any case."),
    left.length > 0 && h("p", { class: "hint" }, `Left out: ${left.map((a) => a.name).join(", ")}.`),
  ];
}

// --- The backups of one app ---

/** What's known of each app's: `now` is what Cell said last, and `said` what came of something done here. */
const known = new Map();
const of = (id) => known.get(id) ?? known.set(id, { now: null, problem: null, said: null, all: false }).get(id);
const FEW = 12;

/** Asks again, and then draws. A bucket may take a while to answer, so nothing waits for this. */
export async function look(id, draw) {
  const it = of(id), turn = it.turn = (it.turn ?? 0) + 1;
  let now = null, wrong = null;
  try {
    await load();
    now = await invoke("backups", { id });
  } catch (e) { wrong = String(e); }
  // A later one knows better.
  if (turn !== it.turn) return;
  [it.now, it.problem] = [now ?? it.now, wrong];
  draw();
}
export const busy = (id) => !!known.get(id)?.now?.busy;
/** Someone who comes back later has read it. */
export const forget = () => { for (const it of known.values()) [it.said, it.all] = [null, false]; };

const WHY = { asked: "You asked for it", restore: "Before another was put back", update: "Before an update" };
const full = (ms) => new Date(ms).toLocaleString([], { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit", ...(new Date(ms).getFullYear() === new Date().getFullYear() ? {} : { year: "numeric" }) });

/** Runs something with this app's backups, and looks again. What goes wrong shows with them. */
const doing = async ({ id, draw }, what) => {
  const it = of(id);
  it.said = null;
  draw();
  try { await what(it); } catch (e) { it.said = { tone: "bad", lines: [String(e)] }; }
  await look(id, draw);
};

/** Puts one back, after a yes, and says what whoever asked has to know then. */
function putBack(app, copy, does) {
  const { id } = does;
  const damaged = copy.damaged > 0 && `${many(copy.damaged, "database")} in it ${copy.damaged === 1 ? "was" : "were"} damaged already when it was made. `;
  ask({
    title: `Put back ${app.name}'s data from ${full(copy.made)}?`,
    say: [damaged, "The app stops, gets that data and starts again. What it has now becomes a backup too, so you can go back again."].filter(Boolean).join(""),
    yes: "Put back", danger: true,
    then: () => doing(does, async (it) => {
      const { aside, secrets, stopped } = await invoke("restore", { id, by: copy.by, check: copy.check });
      it.said = { tone: aside || secrets.length || stopped ? "wait" : "ok", lines: [
        `The data from ${full(copy.made)} is back.`,
        aside && ["What was there before isn't a backup yet. It's in ", code(aside[1]), `, and becomes one the next time. Now that failed: ${aside[0]}`],
        secrets.length > 0 && ["Backups have no secrets, and these aren't set here: ", code(secrets.join(", ")), "."],
        stopped && `The app didn't start again: ${stopped}`,
      ].filter(Boolean) };
    }),
  });
}

/** The tab. `when` says a time, `settings` opens Cell's own, and `draw` draws this again. */
export function draw(app, does) {
  const { id, when, settings, draw } = does, it = of(id), { now, said } = it, el = (...what) => h("div", { id: "backups", "data-app": id }, what);
  if (!now) return el(it.problem ? problem(it.problem) : h("p", { class: "ui-soft" }, "Looking…"));
  if (!on()) return el(empty("Backups are off", "Cell can keep copies of every app's data in another folder, or in a bucket on S3 or R2. An app can go back to any of them.", button("Turn on in Settings", settings, { class: "ui-main" })));
  const { copies, busy } = now, shown = it.all ? copies : copies.slice(0, FEW), last = now.good && `Up to date at ${when(now.good)}`;
  // Once is enough for what was just tried.
  const failed = said?.tone !== "bad" && (it.problem ?? (now.failed && `The last try, at ${when(now.tried)}, failed: ${now.failed}`));
  const working = busy && (busy[1] ? `${bytes(busy[0])} of ${bytes(busy[1])}` : "Working…");
  return el(
    problem(failed),
    said?.tone === "bad" ? problem(said.lines[0]) : said && h("div", { class: `ui-notice ui-is-${said.tone} said`, role: "status" }, icon(said.tone === "ok" ? "check" : "warn"), h("div", { class: "ui-grow" }, said.lines.map((l) => h("p", {}, l)))),
    h("div", { class: "going" }, h("small", { role: "status" }, working || (now.without ? "This app is left out" : last || "None yet. The first is made within a minute")),
      button("Back up now", () => doing(does, async () => {
        const made = await invoke("back_up", { id });
        const lines = [!made.copy ? "This app has no data yet." : made.same ? `Nothing changed since ${full(made.copy.made)}.` : `Copied ${bytes(made.copy.bytes)}${made.sent < made.copy.bytes ? `, of which ${bytes(made.sent)} had to be sent` : ""}.`, ...made.leftOut.map((l) => `Left out: ${l}`)];
        it.said = { tone: made.leftOut.length ? "wait" : "ok", lines };
      }), { disabled: !!busy, "data-key": "backup/now" })),
    check("backup/with", "Back up this app", !now.without, (yes) => doing(does, async () => {
      // As it is now, since another window may have changed it.
      await load();
      const without = new Set(set.without ?? []);
      without[yes ? "delete" : "add"](id);
      await invoke("set_backup", { backup: { ...set, without: [...without] }, keys: null });
    }), { hint: now.without ? "No more are made. The ones there are stay." : null }),
    h("section", {}, copies.length > 0 && h("h3", {}, many(copies.length, "backup")), h("div", { class: "rows" }, shown.map((c) => h("div", { class: "row copy", "data-copy": c.check },
      h("span", {}, full(c.made), h("small", {}, [WHY[c.why], !c.own && `From ${c.by}`].filter(Boolean).join(" · ")), c.damaged > 0 && h("small", { class: "ui-bad" }, `${many(c.damaged, "database")} damaged`)),
      h("small", {}, bytes(c.bytes)),
      button("Put back", () => putBack(app, c, does), { disabled: !!busy, "aria-label": `Put back the one from ${full(c.made)}` })))),
      copies.length > shown.length && button(`Show ${copies.length - shown.length} more`, () => { it.all = true; draw(); }, { class: "add ui-plain" }),
      copies.length > 0 && h("p", { class: "hint" }, "Backups have the app's data, not its secrets and not its code. They aren't encrypted.")));
}

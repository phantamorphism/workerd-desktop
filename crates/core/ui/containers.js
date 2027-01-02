// The containers of an app: those of its Durable Objects and its own, what Docker has of them, and what they left.
import { classes as kept, renameKey, free, renameService } from "./config.js";
import { button, bytes, check, code, field, glyph, h, icon, invoke } from "./dom.js";

const number = (v) => (/^\d+(\.\d+)?$/.test(v) ? +v : v || undefined);
const classes = (app) => Object.entries(app.workers).flatMap(([worker, w]) => kept(w).map(([name, o]) => ({ worker, name, container: o.container })));
/** What a class gets first. */
export const first = () => ({ image: { dockerfile: "Dockerfile" } });
const standing = (app) => Object.entries(app.services ?? {}).filter(([, s]) => s.container).map(([name, s]) => [name, s.container]);
export const has = (app) => classes(app).some((c) => c.container) || standing(app).length > 0;
/** One of an app's own, to begin with. */
export const add = (a) => { const s = (a.services ??= {}); s[free(s, "container")] = { container: { image: "nginx:1.29-alpine", port: 80 } }; };
/** What stays up though its app is stopped, in words. */
export const staying = (kept, id) => { const all = kept.filter((k) => k.app === id).map((k) => k.service); return all.length ? `${all.join(" and ")} ${all.length === 1 ? "stays" : "stay"} up, in Docker.` : null; };

/** What keeps an app from having its containers. It may pass by itself, so it's no error. */
export const trouble = (text) => text && h("div", { class: "ui-notice ui-is-wait trouble", role: "status" }, icon("warn"), h("span", { class: "ui-grow" }, text));

const NOW = { stopped: "Stopped", waiting: "Waits for Docker", starting: "Starting", running: "Running", failed: "Ended" };
const STATE = { waiting: "Not built yet", building: "Building", ready: "Ready", failed: "Can't be built" };

/** What Docker has of them now. */
export function live(now, { id, act, when, ask }) {
  const classes_ = now?.images.some((i) => i.worker);
  const of = (c, more) => h("span", {}, c.class.split(".").at(-1), h("small", {}, more));
  return h("div", { class: "live", id: "live" }, !now ? h("p", { class: "ui-soft" }, "Looking at Docker…") : [
    now.trouble ? trouble(now.trouble) : h("p", { class: "ui-soft" }, `${now.engine} runs, and Cell uses it for this app's containers.`),
    now.beside.length > 0 && [
      h("h4", {}, "The app's own"),
      h("div", { class: "rows" }, now.beside.map((b) => h("div", { class: "row beside", "data-beside": b.service, "data-state": b.now.state },
        h("span", {}, b.service, h("small", { title: b.digest }, b.image)),
        h("span", { class: b.now.state === "failed" ? "ui-bad" : null }, b.built.state === "building" ? "Getting its image" : NOW[b.now.state],
          b.built.state === "building" && b.built.line ? h("small", {}, b.built.line) : b.now.state === "running" ? h("small", {}, `Since ${when(b.now.since)}`) : b.now.state === "failed" && h("small", {}, `Again at ${when(b.now.again)}`)),
        h("small", {}, b.memory ? `${bytes(b.memory)} of memory` : ""),
        h("small", {}, b.now.state === "running" && code(b.name)),
        b.now.state === "failed" && h("pre", { class: "ui-code" }, b.now.reason)))),
    ],
    classes_ && [h("h4", {}, "Images"),
    h("div", { class: "rows" }, now.images.filter((i) => i.worker).map((i) => h("div", { class: "row image", "data-image": [i.class, i.name].filter(Boolean).join("."), "data-state": i.built.state },
      of(i, i.name ?? `in ${i.worker}`),
      h("span", { class: i.built.state === "failed" ? "ui-bad" : null }, STATE[i.built.state], i.built.state === "building" && i.built.line && h("small", {}, i.built.line)),
      h("small", {}, i.built.bytes ? bytes(i.built.bytes) : ""))))],
    classes_ && h("h4", {}, "Running"),
    classes_ && (now.running.length ? h("div", { class: "rows" }, now.running.map((c) => h("div", { class: "row box" }, of(c, code(c.id.slice(0, 12))), h("small", {}, `Since ${when(c.since)}`), h("small", {}, c.bytes ? `${bytes(c.bytes)} of memory` : "")))) : h("small", {}, "None. One starts when the app asks for it.")),
    now.saved.length > 0 && [
      h("h4", {}, "Saved"),
      h("div", { class: "rows" }, now.saved.map((s) => h("div", { class: "row box" }, of(s, `Saved ${when(s.since)}`), h("small", {}, `${bytes(s.bytes)} of its own`), glyph("trash", `Delete what ${s.class.split(".").at(-1)} saved ${when(s.since)}`, () => ask({
        title: "Delete this?", say: "The app can't start a container from it any more.", yes: "Delete", danger: true,
        then: () => act(id, () => invoke("delete_saved", { id, name: s.id })),
      }))))),
      h("p", { class: "hint" }, "The app saved these from its containers, and they stay until you delete them. Cloudflare deletes them after 30 days. They aren't in backups."),
    ],
  ]);
}

export function draw(app, now, does) {
  const { input, edit, pick, remove } = does, some = classes(app).some((c) => c.container);
  return [
    standing(app).map(([name, c]) => own(app, name, c, does)),
    h("section", {}, button("Add container", () => edit(add), { class: "add" })),
    some && h("p", { class: "hint" }, "Each Durable Object of a class here can have a Linux container of its own, which its code starts with ctx.container, as on Cloudflare. They stop with the app. They reach the internet only as far as the code lets them, and this computer and its network only if that's chosen here, whatever its worker may."),
    classes(app).filter((c) => c.container).map(({ worker, name, container: c }) => {
      const at = (a) => a.workers[worker].objects[name].container, key = (k) => `c/${worker}/${name}/${k}`;
      const limit = (label, k, usual, hint) => field(label, input(key(k), c[k], (a, v) => { at(a)[k] = number(v); }, { placeholder: usual }), hint);
      const file = (i, of, k, label) => [
        field(label, input(key(`${k}/file`), i.dockerfile, (a, v) => { of(a).dockerfile = v; }, { mono: true })),
        field("It can copy from", input(key(`${k}/context`), i.context, (a, v) => { of(a).context = v; }, { mono: true, placeholder: "The Dockerfile's folder" })),
      ];
      return h("section", { "data-container": name },
        h("header", {}, h("h3", {}, name, " ", h("small", { class: "ui-faint" }, `in ${worker}`)), remove(`the container of ${name}`, (a) => { delete a.workers[worker].objects[name].container; })),
        h("div", { class: "grid" },
          c.image && file(c.image, (a) => at(a).image, "image", "Dockerfile"),
          Object.entries(c.images ?? {}).map(([n, i]) => file(i, (a) => at(a).images[n], n, `Dockerfile of ${n}`)),
          limit("Memory, in MB", "memory", "Any amount"), limit("Processors", "cpus", "All of them"),
          limit("Seconds to finish in", "grace", "None"),
          field("What it can reach", pick(key("network"), c.network ?? "public", [["public", "The internet"], ["all", "The internet, this computer and its network"]], (a, v) => { at(a).network = v; })),
          check(key("fuse"), "Can mount folders (FUSE)", c.fuse, (on) => edit((a) => { at(a).fuse = on; }), { hint: "A program in it can then get out, if it wants to" })));
    }),
    h("section", {}, h("h3", {}, "On this computer"), live(now, does)),
  ];
}

/** One that runs beside the app, as one of its services. */
function own(app, name, c, { input, pick, edit, remove }) {
  const at = (a) => a.services[name].container, key = (k) => `s/${name}/${k}`, built = typeof c.image !== "string";
  const put = (k, read = (v) => v || undefined) => (a, v) => { at(a)[k] = read(v); };
  /** What has a name and a value, one in each row. */
  const rows = (k, title, [left, right], show, read, fresh) => h("div", {},
    h("h4", {}, title),
    Object.keys(c[k] ?? {}).length > 0 && h("div", { class: "rows" }, Object.entries(c[k]).map(([n, v]) => h("div", { class: "row pair" },
      input(key(`${k}/${n}/name`), n, (a, to, el) => { if (!renameKey(at(a)[k], n, to)) el.value = n; }, { mono: true, "aria-label": `${left} ${n}` }),
      input(key(`${k}/${n}`), show(v), (a, to) => { at(a)[k][n] = v.secret === undefined ? read(to) : { secret: to }; }, { mono: true, "aria-label": `${right} ${n}` }),
      k === "env" ? button(v.secret === undefined ? "Make it a secret" : "Make it text", () => edit((a) => { at(a).env[n] = v.secret === undefined ? { secret: n } : ""; }), { class: "ui-plain", "aria-label": `${v.secret === undefined ? "Make" : "No longer make"} ${n} a secret` }) : h("span"),
      remove(`${title.toLowerCase()} ${n}`, (a) => { delete at(a)[k][n]; })))),
    button(`Add ${fresh.label}`, () => edit((a) => { const all = (at(a)[k] ??= {}); all[fresh.name(all)] = fresh.value; }), { class: "add", "aria-label": `Add ${fresh.label} to ${name}` }));
  const port = (all) => { let p = 10_000; while (all[p]) p++; return p; };
  return h("section", { "data-container": name },
    h("header", {}, h("h3", {}, name, " ", h("small", { class: "ui-faint" }, "beside the app")), remove(`the container ${name}`, (a) => { delete a.services[name]; })),
    h("div", { class: "grid" },
      field("Name", input(key("name"), name, (a, v, el) => { if (!renameService(a, name, v)) el.value = name; }, { mono: true })),
      built ? [field("Dockerfile", input(key("file"), c.image.dockerfile, (a, v) => { at(a).image.dockerfile = v; }, { mono: true })),
        field("It can copy from", input(key("context"), c.image.context, (a, v) => { at(a).image.context = v || undefined; }, { mono: true, placeholder: "The Dockerfile's folder" }))]
        : field("Image, with its tag or digest", input(key("image"), c.image, (a, v) => { at(a).image = v; }, { mono: true })),
      field("Arguments", input(key("command"), (c.command ?? []).join(" "), put("command", (v) => v.split(/\s+/).filter(Boolean)), { mono: true, placeholder: "The image's own" })),
      field("Port that workers call", input(key("port"), c.port, put("port", number), { placeholder: "None" })),
      field("It speaks", pick(key("protocol"), c.protocol ?? "http", [["http", "HTTP"], ["tcp", "Something else, over TCP"]], put("protocol"))),
      field("It can reach", pick(key("network"), c.network ?? "public", [["public", "The internet"], ["none", "Only the app's other containers"], ["all", "The internet and your local network"]], put("network"))),
      field("Memory, in MB", input(key("memory"), c.memory, put("memory", number), { placeholder: "Any amount" })),
      field("Processors", input(key("cpus"), c.cpus, put("cpus", number), { placeholder: "All of them" })),
      field("Seconds to finish in", input(key("grace"), c.grace, put("grace", number), { placeholder: "10" })),
      check(key("keep"), "Stays up", c.keep, (on) => edit((a) => { at(a).keep = on || undefined; }), { hint: "Also when the app stops and Cell quits" })),
    rows("volumes", "Folders that it keeps", ["Name of the folder", "Where it is for"], (v) => v, (v) => v, { label: "folder", name: (all) => free(all, "data"), value: "/data" }),
    rows("ports", "Ports for other programs on this computer", ["Port here", "Port in it for"], String, (v) => +v || v, { label: "port", name: port, value: c.port ?? 80 }),
    rows("env", "Its environment", ["Name of the variable", "Value of"], (v) => v.secret ?? v, (v) => v, { label: "variable", name: (all) => free(all, "NAME"), value: "" }));
}

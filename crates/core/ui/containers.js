// The containers of an app: which of its Durable Objects have one, what Docker has of them, and what they left.
import { button, bytes, check, code, field, glyph, h, icon, invoke } from "./dom.js";

const number = (v) => (/^\d+(\.\d+)?$/.test(v) ? +v : v || undefined);
/** Every class that has a container, and those that could. */
const classes = (app) => Object.entries(app.workers).flatMap(([worker, w]) => Object.entries(w.objects ?? {}).map(([name, o]) => ({ worker, name, container: o.container })));
export const has = (app) => classes(app).some((c) => c.container);

/** What keeps an app from having its containers. It may pass by itself, so it's no error. */
export const trouble = (text) => text && h("div", { class: "ui-notice ui-is-wait trouble", role: "status" }, icon("warn"), h("span", { class: "ui-grow" }, text));

const STATE = { waiting: "Not built yet", building: "Building", ready: "Ready", failed: "Can't be built" };

/** What Docker has of them now. */
export function live(now, { id, act, when, ask }) {
  const of = (c, more) => h("span", {}, c.class.split(".").at(-1), h("small", {}, more));
  return h("div", { class: "live", id: "live" }, !now ? h("p", { class: "ui-soft" }, "Looking at Docker…") : [
    now.trouble ? trouble(now.trouble) : h("p", { class: "ui-soft" }, `${now.engine} runs, and Cell uses it for this app's containers.`),
    h("h4", {}, "Images"),
    h("div", { class: "rows" }, now.images.map((i) => h("div", { class: "row image", "data-image": [i.class, i.name].filter(Boolean).join("."), "data-state": i.built.state },
      of(i, i.name ?? `in ${i.worker}`),
      h("span", { class: i.built.state === "failed" ? "ui-bad" : null }, STATE[i.built.state], i.built.state === "building" && i.built.line && h("small", {}, i.built.line)),
      h("small", {}, i.built.bytes ? bytes(i.built.bytes) : "")))),
    h("h4", {}, "Running"),
    now.running.length ? h("div", { class: "rows" }, now.running.map((c) => h("div", { class: "row box" }, of(c, code(c.id.slice(0, 12))), h("small", {}, `Since ${when(c.since)}`), h("small", {}, c.bytes ? `${bytes(c.bytes)} of memory` : "")))) : h("small", {}, "None. One starts when the app asks for it."),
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
  const { input, edit, remove } = does, all = classes(app), without = all.filter((c) => !c.container);
  return [
    h("p", { class: "hint" }, "Each Durable Object of a class here can have a Linux container of its own, which its code starts with ctx.container, as on Cloudflare. They stop with the app. They reach the internet only as far as the code lets them, and this computer's network only when the worker may."),
    all.filter((c) => c.container).map(({ worker, name, container: c }) => {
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
          limit("Seconds to finish when it stops", "grace", "0"),
          check(key("fuse"), "Can mount folders (FUSE)", c.fuse, (on) => edit((a) => { at(a).fuse = on; }), { hint: "Makes its walls weaker" })));
    }),
    without.length > 0 ? h("div", { class: "ui-row" }, without.map((c) => button(`Give ${c.name} a container`, () => edit((a) => { a.workers[c.worker].objects[c.name].container = { image: { dockerfile: "Dockerfile" } }; }), { class: "add" })))
      : !all.length && h("p", { class: "ui-soft" }, "This app has no Durable Object classes. Add one to a worker first."),
    has(app) && h("section", {}, h("h3", {}, "On this computer"), live(now, does)),
  ];
}

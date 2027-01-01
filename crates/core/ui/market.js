// The marketplace: every source and what it has, or one app with all that it says about itself.
import * as art from "./art.js";
import { $, ask, button, folderForm, h, invoke } from "./dom.js";

let shelves = [], kind = "all", query = "", notice = null;
/** The folder of the one that's open, or nothing for the whole list. */
let at = null;
/** What an install is under way for. */
let busy = null;

/** Of an app, or of Cell itself. */
export const isExtension = (x) => !!x.extends || x.kinds.length > 0;
const KINDS = { all: ["All", () => true], apps: ["Apps", (x) => !isExtension(x)], extensions: ["Extensions", isExtension] };
const all = () => shelves.flatMap((s) => s.items);

/** Reads every source again, and starts at the top of the list. */
export async function load(show = "all") {
  shelves = await invoke("market");
  [at, notice, kind, query] = [null, null, show, ""];
  await art.load(all(), true);
}

// --- What an app says about itself. The dialog before an install uses this too ---

export const called = (a) => a.info?.name ?? a.info?.title ?? a.worker;
const list = (l) => l.join(", ");

const nameOf = (id) => all().find((y) => y.id === id)?.name ?? id;
/** What it adds and what it can reach. `app` is the one it extends, if that's known. */
export function facts(x, app) {
  const adds = {};
  for (const a of x.extends?.adds ?? []) (adds[a.to] ??= []).push(called(a));
  const refused = (p) => app && !app.accepts.includes(p) ? ` (${app.name} doesn't accept this)` : "";
  return h("dl", { class: "facts" },
    x.kinds.map((k) => [h("dt", {}, "Adds to Cell"), h("dd", {}, `${k.name}, a kind of binding that any app can use. ${k.about}`)]),
    x.shares.length > 0 && [h("dt", {}, "Shares"), h("dd", {}, `${list(x.shares.map((s) => s.name))}, with every app that uses the same name in ${list([...new Set(x.shares.map((s) => all().flatMap((y) => y.kinds).find((k) => k.from === s.from)?.name ?? s.from))])}`)],
    Object.entries(adds).map(([p, l]) => [h("dt", {}, `Adds ${p}`), h("dd", {}, list(l) + refused(p))]),
    x.extends && [h("dt", {}, "Can call"), h("dd", {}, x.uses.length ? `${list(x.uses)} from ${app?.name ?? x.extends.app}` : "Nothing in the app")],
    x.follows.length > 0 && [h("dt", {}, "Follows"), h("dd", {}, list(x.follows.map((f) => { const [id, topic] = f.split("/"); return `${topic} from ${nameOf(id)}`; })) + ". It gets every event there")],
    h("dt", {}, "Network"), h("dd", {}, { public: "The public internet", all: "The internet and your local network", none: "None" }[x.network]),
    x.public.length > 0 && [h("dt", {}, "Open to all"), h("dd", {}, `${list(x.public)}. Whoever reaches its address can ask for what's there, with no need to be one of its windows. The app decides what they get.`)],
    x.secrets.length > 0 && [h("dt", {}, "Asks for"), h("dd", {}, `Secrets: ${list(x.secrets)}`)],
    x.services.length > 0 && [h("dt", {}, "Runs"), h("dd", { class: "bad" }, `${list(x.services)}. A native program can do anything that you can on this computer.`)]);
}

// --- Drawing. `does` is what the rest of the page can do ---

/** The app that this one extends, installed or here to install. */
const host = (x, does) => x.extends && (does.apps().find((a) => a.id === x.extends.app) ?? all().find((y) => y.id === x.extends.app));
const what = (x, does) => x.extends ? `Extension for ${host(x, does)?.name ?? x.extends.app}` : x.kinds.length ? "Extension for Cell" : "App";

function action(x, does, install) {
  const here = does.apps().find((a) => a.id === x.id);
  if (here) return button(x.windows ? "Open" : "Manage", () => does.open(x.id), { "aria-label": `${x.windows ? "Open" : "Manage"} ${x.name}` });
  return button(busy === x.dir ? "Installing" : "Install", install, { class: "main", disabled: busy !== null, "aria-label": `Install ${x.name}` });
}

/** What it needs comes along, when that isn't installed but is in the marketplace: the app that an
 * extension extends, or the extension that keeps what an app shares. */
const along = (x, does) => {
  const missing = [x.extends?.app, ...x.shares.map((s) => s.from.split("/")[0])].filter((id) => id && !does.apps().some((a) => a.id === id));
  return all().find((y) => missing.includes(y.id));
};

async function install(x, does) {
  const other = along(x, does);
  [busy, notice] = [x.dir, null];
  does.render();
  try { await does.install(other ? [other, x] : [x]); } catch (e) { notice = String(e); }
  busy = null;
  does.render();
}

function askFirst(x, does) {
  const other = along(x, does), app = host(x, does);
  ask({
    title: `Install ${x.name}${app ? ` in ${app.name}` : x.kinds.length ? " in Cell" : ""}?`,
    say: other ? `${other.name} isn't installed yet, so you get both.` : x.extends && !app ? `It extends ${x.extends.app}, which isn't here. It can run, but it adds nothing until that app is added.` : null,
    more: [facts(x, app), other && [h("h3", {}, other.name), facts(other)]],
    yes: other ? "Install both" : "Install",
    then: () => install(x, does),
  });
}

function card(x, does) {
  const here = does.apps().find((a) => a.id === x.id);
  return h("article", { class: "card", "data-item": x.id },
    art.draw(x),
    h("div", {}, h("h4", {}, button(x.name, () => { at = x.dir; does.render(); }, { class: "title" })), h("small", {}, what(x, does))),
    h("p", {}, x.description),
    h("footer", {}, h("small", {}, here && h("span", { class: "tick" }, here.dir === x.dir ? "Installed" : "Another copy")), action(x, does, () => askFirst(x, does))));
}

function shelf(s, does) {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const text = (x) => [x.name, x.description, x.id, what(x, does)].join(" ").toLowerCase();
  const found = s.items.filter((x) => KINDS[kind][1](x) && words.every((w) => text(x).includes(w)));
  if (!found.length && (words.length || kind !== "all") && s.items.length) return null;
  const remove = () => ask({
    title: `Remove the source ${s.name}?`, say: "What you installed from it stays, and so does the folder.", yes: "Remove",
    then: async () => { await invoke("remove_source", { source: s.source }); await load(); does.render(); },
  });
  return h("section", { class: "shelf", "data-source": s.name },
    h("header", {}, h("div", {}, h("h3", {}, s.name), h("small", {}, s.builtIn ? "Comes with Cell" : s.source.folder ?? "")),
      !s.builtIn && button("Remove source", remove, { class: "plain", "aria-label": `Remove the source ${s.name}` })),
    s.problem ? h("p", { class: "bad" }, `This source can't be read. ${s.problem}`)
      : found.length ? h("div", { class: "cards" }, found.map((x) => card(x, does))) : h("p", { class: "dim" }, "Nothing here now."),
    s.broken.length > 0 && h("details", {}, h("summary", {}, s.broken.length > 1 ? `${s.broken.length} apps can't be read` : "1 app can't be read"), s.broken.map((b) => h("p", { class: "mono" }, b))));
}

function shown(does) {
  const some = shelves.map((s) => shelf(s, does)).filter(Boolean);
  return h("div", { id: "shelves" }, some.length ? some : h("div", { class: "empty" },
    h("h2", {}, shelves.length ? "Nothing matches" : "No sources yet"),
    !shelves.length && h("p", { class: "dim" }, "A source is a folder with apps and extensions in it."),
    !shelves.length && h("div", {}, button("Add source", () => addSource(does), { class: "main" }))));
}

function addSource(does) {
  folderForm({
    title: "Add a source", say: "Every app and extension in this folder, or in a folder right inside it, shows in the marketplace. They run from there, so keep the folder.",
    label: "Folder", action: "Add",
    run: (dir) => invoke("add_source", { dir }), then: async () => { await load(); does.render(); },
  });
}

const problem = () => notice && h("div", { class: "problem", role: "alert" }, notice);

function drawList(does) {
  const again = () => $("shelves").replaceWith(shown(does));
  const kinds = h("div", { class: "kinds", role: "group", "aria-label": "Show" }, Object.entries(KINDS).map(([k, [name]]) =>
    button(name, () => { kind = k; does.render(); }, { "aria-pressed": k === kind, "data-kind": k })));
  return h("div", { class: "body", id: "market" },
    h("header", {}, h("h2", {}, "Marketplace"), button("Add source", () => addSource(does))),
    h("div", { class: "find" }, kinds,
      h("input", { type: "search", placeholder: "Search", "aria-label": "Search the marketplace", "data-key": "market/search", spellcheck: "false", value: query, oninput: (e) => { query = e.target.value; again(); } })),
    problem(), shown(does));
}

function drawOne(x, does) {
  const here = does.apps().find((a) => a.id === x.id), other = along(x, does), from = shelves.find((s) => s.items.includes(x));
  const extensions = all().filter((y) => y.extends?.app === x.id);
  return h("div", { class: "body", id: "market" },
    button("Marketplace", () => { [at, notice] = [null, null]; does.render(); }, { class: "plain back" }),
    h("div", { class: "hero" }, art.draw(x),
      h("div", {}, h("h2", {}, x.name), h("small", {}, what(x, does)), h("p", {}, x.description)),
      h("div", { class: "buttons" }, here && button("Remove", () => does.remove(here), { class: "plain" }), action(x, does, () => install(x, does)))),
    problem(),
    other && !here && h("p", { class: "about" }, `${other.name} isn't installed yet, so you get both.`),
    here && here.dir !== x.dir && h("p", { class: "about" }, `The one you have installed is in ${here.dir}.`),
    h("section", {}, h("h3", {}, isExtension(x) ? "What it adds and can reach" : "What it can reach"), facts(x, host(x, does)),
      other && !here && [h("h4", {}, other.name), facts(other)]),
    extensions.length > 0 && h("section", {}, h("h3", {}, `Extensions for ${x.name}`), h("div", { class: "cards" }, extensions.map((y) => card(y, does)))),
    h("section", {}, h("h3", {}, "About"), h("dl", { class: "facts" },
      x.version && [h("dt", {}, "Version"), h("dd", {}, x.version)],
      h("dt", {}, "Source"), h("dd", {}, from.name),
      h("dt", {}, "Id"), h("dd", {}, h("code", {}, x.id)),
      h("dt", {}, "Folder"), h("dd", {}, h("code", {}, x.dir)))));
}

export function draw(does) {
  const one = at && all().find((x) => x.dir === at);
  return one ? drawOne(one, does) : drawList(does);
}

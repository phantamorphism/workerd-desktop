// The marketplace: every source and what it has, or one app with all that it says about itself.
import * as art from "./art.js";
import { $, ask, bar, button, check, code, crumb, dialog, empty, facts, folderForm, h, icon, invoke, large, oneOf, problem, title } from "./dom.js";
import { nameOf as service } from "./connections.js";
import * as folders from "./folders.js";
import * as git from "./git.js";

let shelves = [], kind = "all", query = "", notice = null;
/** The folder of the one that's open, or nothing for the whole list. */
let at = null;
/** What an install is under way for. */
let busy = null;

/** Of an app, or of Cell itself. */
export const isExtension = (x) => !!x.extends || x.kinds.length > 0;
const KINDS = { all: ["All", () => true], apps: ["Apps", (x) => !isExtension(x)], extensions: ["Extensions", isExtension] };
const all = () => shelves.flatMap((s) => s.items);

/** Reads every source again, and leaves the list as someone has it. */
export async function again() {
  shelves = await invoke("market");
  await art.load(all());
}
/** Reads every source again, and starts at the top of the list. */
export async function load(show = "all") {
  shelves = await invoke("market");
  [at, notice, kind, query] = [null, null, show, ""];
  await art.load(all(), true);
}

// --- What an app says about itself. The dialog before an install uses this too ---

export const called = (a) => a.info?.name ?? a.info?.title ?? a.worker;
const list = (l) => l.join(", ");

/** The apps that are here, for what one says about another. */
let installed = () => [];
export const knows = (apps) => { installed = apps; };
const find = (id) => installed().find((a) => a.id === id) ?? all().find((y) => y.id === id);
const nameOf = (id) => find(id)?.name ?? id;
const and = (l) => (l.length > 1 ? `${l.slice(0, -1).join(", ")} and ${l.at(-1)}` : l[0]);
/** Where an address in the house is. */
export const placeOf = (address) => (/^https?:\/\/(localhost|127\.|\[::1\]|[^/:]*\.localhost)/.test(address) ? "on this computer" : "on your home network");
/** What a worker's `network` lets it reach. */
export const sites = (network) => (Array.isArray(network) ? `Only ${and(network)}` : { public: "Any site on the internet", all: "Any site, this computer and your home network", none: "None" }[network ?? "public"]);
/** Who gets a secret that isn't simply the app's. */
export const keyOf = (k, loose = []) => (k.seen ? `${k.name}: its code can read it, and is kept to ${and(k.for)}${loose.includes(k.name) ? ". Another part of the app can reach more, and could be handed it" : ""}` : `${k.name}: only ${and(k.for)} gets it, and the app's own code never sees it`);
/** What one app asks others, by the app. Where that one reaches more, this one can too, by asking. */
function asked(x) {
  const width = (n) => (Array.isArray(n) ? 1 : { none: 0, public: 2, all: 3 }[n ?? "public"]), by = {};
  for (const a of x.asks) (by[a.split("/")[0]] ??= []).push(a.split("/")[1]);
  return h("span", {}, Object.entries(by).map(([id, what]) => {
    const other = find(id), wider = other && (width(other.network) > width(x.network) || (width(other.network) === 1 && other.network.some((s) => !x.network.includes(s))));
    return h("span", { class: "line" }, `${nameOf(id)}, for ${and(what)}${other ? "" : ". That app isn't here"}${wider ? `. It can reach more than this app: ${sites(other.network).toLowerCase()}` : ""}`);
  }));
}
/** How it gets the programs and the data that it needs here. A command can do anything, so that stands apart. */
export function needed(x, choice = false) {
  const steps = x.needs.map((n) => n.step).filter(Boolean), from = shelves.find((s) => s.items.includes(x));
  const gets = steps.filter((s) => s.how === "download"), sum = (of) => large(gets.reduce((n, s) => n + of(s), 0));
  return [facts(...gets.map((s) => ["Downloads", [`${s.name}, ${large(s.bytes)}, from `, code(s.url)]]),
    gets.length > 0 && ["Size", `${sum((s) => s.bytes)} to download, and ${sum((s) => s.unpacked ?? s.bytes)} on this computer. Cell checks that it's what ${x.name} names, and deletes it when no app needs it any more.`],
    ...steps.filter((s) => s.how === "packages").map((s) => ["Packages", [`${and(s.names)}${s.count > s.names.length ? `, ${s.count} packages with all that they need` : ""}, from ${and(s.from)}. npm puts them in `, code(s.folder), s.scripts.length && !choice ? `. The install scripts of ${and(s.scripts)} don't run.` : "."]]),
    ...x.needs.filter((n) => n.why).map((n) => ["Needs", `${n.name}. ${n.why}.`, { class: "ui-bad" }])),
  // Cell's own copy of a repository is made ready as the repository says, and nobody chooses for that.
  ...steps.filter((s) => choice && s.how === "packages" && s.scripts.length && !x.build).map((s) => check(`scripts/${x.id}`, `Also run the install scripts of ${and(s.scripts)}`, s.run_scripts, (on) => { s.run_scripts = on; }, { hint: "They can do anything that you can on this computer. Most packages work without." })),
  ...steps.filter((s) => s.how === "run").map((s) => h("div", { class: "ui-stack runs", "data-gets": s.name },
    h("div", { class: "ui-notice ui-is-wait" }, icon("warn"), h("span", { class: "ui-grow" }, `It needs ${s.name}. To install that, this runs on your computer. The command comes from ${x.name}${from ? `, in ${from.name}` : ""}, and can do anything that you can. What it installs stays when you remove ${x.name}.`)),
    h("pre", { class: "ui-code" }, s.command)))];
}
/** Whether a command runs to get it ready, which the button then says. */
export const runs = (x) => x.needs.some((n) => n.step?.how === "run");

/** What it adds and what it can reach. `app` is the one it extends, if that's known. */
export function reach(x, app, choice = false) {
  const adds = {};
  for (const a of x.extends?.adds ?? []) (adds[a.to] ??= []).push(called(a));
  const refused = (p) => app && !app.accepts.includes(p) ? ` (${app.name} doesn't accept this)` : "";
  const sharedBy = () => [...new Set(x.shares.map((s) => all().flatMap((y) => y.kinds).find((k) => k.from === s.from)?.name ?? s.from))];
  return [facts(
    ...x.kinds.map((k) => ["Adds to Cell", `${k.name}, a kind of binding that any app can use. ${k.about}`]),
    x.shares.length > 0 && ["Shares", `${list(x.shares.map((s) => s.name))}, with every app that uses the same name in ${list(sharedBy())}`],
    ...Object.entries(adds).map(([p, l]) => [`Adds ${p}`, list(l) + refused(p)]),
    x.extends && ["Can call", x.uses.length ? `${list(x.uses)} from ${app?.name ?? x.extends.app}` : "Nothing in the app"],
    x.follows.length > 0 && ["Follows", `${list(x.follows.map((f) => { const [id, topic] = f.split("/"); return `${topic} from ${nameOf(id)}`; }))}. It gets every event there`],
    // What its workers fetch is all that Cell can hold to it. A page loads what it likes, as in any browser.
    ["Sites", x.windows && (Array.isArray(x.network) || x.network === "none") ? `${sites(x.network)}. That holds for its workers, and its pages can load from any site, as in a browser` : sites(x.network)],
    (x.notifies || x.tray) && ["Shows you", `${and([x.notifies && "Notifications", x.tray && `${x.notifies ? "an" : "An"} icon in the menu bar or tray`].filter(Boolean))}. You can turn that off in its settings`],
    x.menus && ["Menus", "Its own, beside Cell's, while it's in front"],
    x.dialogs && ["Files", "Only those that you pick when it asks. It doesn't learn where they are"],
    x.asks.length > 0 && ["Asks", asked(x)],
    x.addresses.length > 0 && ["Reaches", list(x.addresses.map((a) => `${a}, ${placeOf(a)}`))],
    x.connects.length > 0 && ["Your account", `It asks to use yours at ${and(x.connects.map(service))}, to act there as you. It can't until you let it, and its code never sees the key`],
    x.loads && ["Loads code", "It can run code that isn't in its repository, such as a plugin that it gets later. You aren't asked each time. That code can reach no more than the app can."],
    x.frames.length > 0 && ["Shows", `Pages of ${list(x.frames)}, in frames in its windows`],
    x.open && ["Open to", "Anything on this computer can call it"],
    x.public.length > 0 && ["Open to all", `${list(x.public)}. Whoever reaches its address can ask for what's there, with no need to be one of its windows. The app decides what they get.`],
    x.openOffers.length > 0 && ["Answers", `Any app here that asks for ${list(x.openOffers)}`],
    x.secrets.length > 0 && ["Secrets", h("span", {}, x.secrets.map((name) => x.keys.find((k) => k.name === name) ?? { name }).map((k) => h("span", { class: "line" }, k.for ? keyOf(k, x.loose) : `${k.name}: its code can read it, and send it wherever it reaches`)))],
    ...x.folders.map((f) => ["Asks for a folder", folders.wish(f)]),
    ...x.beside.map((b) => ["Runs in Docker", `${b}.`]),
    x.classes && ["Containers", `Runs Linux containers on this computer, with Docker. ${x.fuse ? "They can mount folders (FUSE). A program that wants to can get out of one with that, and then reach your files and your network." : "They can't get to your files."}`, { class: x.fuse ? "ui-bad" : null }],
    x.services.length > 0 && ["Runs", `${list(x.services)}. A native program can do anything that you can on this computer.`, { class: "ui-bad" }]), needed(x, choice)];
}

// --- Drawing. `does` is what the rest of the page can do ---

/** The app that this one extends, installed or here to install. */
const host = (x, does) => x.extends && (does.apps().find((a) => a.id === x.extends.app) ?? all().find((y) => y.id === x.extends.app));
const what = (x, does) => x.extends ? `Extension for ${host(x, does)?.name ?? x.extends.app}` : x.kinds.length ? "Extension for Cell" : "App";

function action(x, does, install) {
  const here = does.apps().find((a) => a.id === x.id);
  if (here) return button(x.windows ? "Open" : "Manage", () => does.open(x.id), { "aria-label": `${x.windows ? "Open" : "Manage"} ${x.name}` });
  return button(busy === x.dir ? "Installing" : "Install", install, { class: "ui-main", disabled: busy !== null, "aria-busy": busy === x.dir || null, "aria-label": `Install ${x.name}` });
}

/** What it needs comes along, when that isn't installed but is in the marketplace: the app that an
 * extension extends, or the extension that keeps what an app shares. */
const along = (x, does) => {
  const missing = [x.extends?.app, ...x.shares.map((s) => s.from.split("/")[0])].filter((id) => id && !does.apps().some((a) => a.id === id));
  return all().find((y) => missing.includes(y.id));
};

async function install(x, does, more = []) {
  const other = along(x, does);
  [busy, notice] = [x.dir, null];
  does.render();
  try { await does.install([other, x, ...more].filter(Boolean), x); } catch (e) { notice = String(e); }
  busy = null;
  does.render();
}

/** The extensions that come with an app and aren't here yet, each with a box to leave it out. `chosen` says which are in. */
export function bringing(x, brings, does, more = () => null) {
  const left = new Set(), mine = brings.filter((b) => !does.apps().some((a) => a.id === b.id));
  return {
    chosen: () => mine.filter((b) => !left.has(b)),
    draw: () => [mine.length > 0 && h("h3", { class: "ui-title" }, "Comes with"),
      ...mine.map((b) => h("div", { class: "ui-stack brought", "data-brings": b.id },
        check(`brings/${b.id}`, b.name, true, (on) => { if (on) left.delete(b); else left.add(b); }, { hint: b.description }), reach(b, x, true), more(b))),
      x.brings_broken.length > 0 && h("details", { class: "ui-bad" }, h("summary", {}, "Some of what comes with it can't be used"), x.brings_broken.map((b) => h("pre", { class: "ui-code" }, b)))],
  };
}

function askFirst(x, does) {
  const other = along(x, does), app = host(x, does), with_ = bringing(x, x.brings, does);
  ask({
    title: `Install ${x.name}${app ? ` in ${app.name}` : x.kinds.length ? " in Cell" : ""}?`,
    say: other ? `${other.name} isn't installed yet, so you get both.` : x.extends && !app ? `It extends ${x.extends.app}, which isn't here. It can run, but it adds nothing until that app is added.` : null,
    more: [reach(x, app, true), other && [h("h3", { class: "ui-title" }, other.name), reach(other, null, true)], with_.draw()],
    yes: runs(x) || (other && runs(other)) ? "Run this and install" : other ? "Install both" : "Install",
    then: () => install(x, does, with_.chosen()),
  });
}

function card(x, does) {
  const here = does.apps().find((a) => a.id === x.id);
  return h("article", { class: "ui-card", "data-item": x.id },
    h("div", { class: "what" }, art.draw(x), h("div", {}, h("button", { type: "button", class: "ui-cover ui-title", onclick: () => { at = x.dir; does.render(); } }, x.name), h("small", { class: "ui-faint" }, what(x, does)))),
    h("p", { class: "ui-soft" }, x.description),
    h("footer", { class: "ui-row" }, h("small", { class: "ui-grow ui-faint" }, here && [icon("check"), here.dir === x.dir ? "Installed" : "Another copy"]), action(x, does, () => askFirst(x, does))));
}

/** An app that a list in Git names. What it can do is in its own repository, so a look at that comes first. */
function linked(x, does) {
  const on = (a) => !x.at || [a.git.follows.branch, a.git.follows.tag].includes(x.at);
  const came = does.apps().find((a) => a.git?.address === x.url && (!x.folder || a.git.folder === x.folder) && on(a));
  // Or it runs from a folder that was cloned from there.
  const here = came ?? does.apps().find((a) => !a.git && a.id === x.here), look = () => git.look(x.address, does);
  // There may be more apps in it than the one that's here.
  const more = came && !x.folder && came.git.folder;
  const from = `${git.shortly(x.url)}${x.folder ? `, ${x.folder}` : ""}`;
  return h("article", { class: "ui-card", "data-link": x.address },
    h("div", { class: "what" }, art.draw(x), h("div", {}, h("button", { type: "button", class: "ui-cover ui-title", onclick: here ? () => does.open(here.id) : look }, x.name), h("small", { class: "ui-faint from", title: x.address }, from))),
    h("p", { class: "ui-soft" }, x.description),
    h("footer", { class: "ui-row" }, h("small", { class: "ui-grow ui-faint", title: !here || came ? null : here.dir }, here && [icon("check"), came ? "Installed" : "From a folder"]),
      more && button("Look", look, { class: "ui-plain", "aria-label": `Look at what's in ${x.name}` }),
      here ? button("Open", () => does.open(here.id), { "aria-label": `Open ${here.name}` }) : button("Install", look, { class: "ui-main", "aria-label": `Install ${x.name}` })));
}

/** The sources that Cell looks at again just now. */
const looks = new Set();
async function lookAgain(s, does) {
  looks.add(s.git.address);
  does.render();
  try { await invoke("look_at_market", { address: s.git.address }); await again(); } catch (e) { notice = String(e); }
  looks.delete(s.git.address);
  does.render();
}

function shelf(s, does) {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const text = (x) => [x.name, x.description, x.id, what(x, does)].join(" ").toLowerCase();
  const found = s.items.filter((x) => KINDS[kind][1](x) && words.every((w) => text(x).includes(w)));
  // Whether one in Git is an app or an extension isn't known before a look at it.
  const links = (s.git?.links ?? []).filter((x) => kind === "all" && words.every((w) => `${x.name} ${x.description ?? ""} ${x.address}`.toLowerCase().includes(w)));
  if (!found.length && !links.length && (words.length || kind !== "all") && (s.items.length || s.git)) return null;
  const remove = () => ask({
    title: `Remove the source ${s.name}?`, say: s.git ? "What you installed from it stays." : "What you installed from it stays, and so does the folder.", yes: "Remove",
    then: async () => { await invoke("remove_source", { source: s.source }); await load(); does.render(); },
  });
  return h("section", { "data-source": s.name },
    h("header", {}, h("div", {}, h("h3", {}, s.name), h("small", {}, s.builtIn ? "Comes with Cell" : s.git ? [code(git.shortly(s.git.address)), s.git.checked && ` · ${s.git.at} · looked ${git.ago(s.git.checked)}`] : s.source.folder && code(s.source.folder))),
      s.git && button("Look again", () => lookAgain(s, does), { class: "ui-plain", disabled: looks.has(s.git.address), "aria-busy": looks.has(s.git.address) || null, "data-key": `look/${s.git.address}`, "aria-label": `Look at ${s.name} again` }),
      !s.builtIn && button("Remove source", remove, { class: "ui-plain", "aria-label": `Remove the source ${s.name}` })),
    s.git?.problem && h("details", { class: "ui-bad broken old" }, h("summary", {}, `The last look didn't work. ${s.git.problem.split("\n")[0]}`), h("pre", { class: "ui-code" }, s.git.problem.split("\n").slice(1).join("\n").trim())),
    s.problem ? h("p", { class: "ui-bad" }, `This source can't be read. ${s.problem}`)
      : found.length || links.length ? h("div", { class: "ui-grid" }, found.map((x) => card(x, does)), links.map((x) => linked(x, does))) : h("p", { class: "ui-soft" }, "Nothing here now."),
    s.broken.length > 0 && h("details", { class: "broken" }, h("summary", {}, s.broken.length > 1 ? `${s.broken.length} apps can't be read` : "1 app can't be read"), s.broken.map((b) => h("pre", { class: "ui-code" }, b))));
}

function shown(does) {
  const some = shelves.map((s) => shelf(s, does)).filter(Boolean);
  return h("div", { id: "shelves" }, some.length ? some : shelves.length ? empty("Nothing matches")
    : empty("No sources yet", "A source is a folder with apps and extensions in it, or a Git repository with a list of them.", button("Add source", () => addSource(does), { class: "ui-main" })));
}

const WAYS = {
  folder: ["Folder", "Add", "/path/to/folder", "Every app and extension in this folder, or in a folder right inside it, shows in the marketplace. They run from there, so keep the folder."],
  git: ["Address of the repository", "Continue", "https://github.com/someone/market", "A repository with a list of others shows its apps in the marketplace. Adding it installs nothing and runs nothing."],
};
function addSource(does) {
  let way = "folder";
  const say = h("p");
  const turn = (to) => {
    way = to;
    const [label, action, like, about] = WAYS[way], at = dialog(), input = at.querySelector(".pick input"), browse = at.querySelector(".pick .ui-button");
    if (browse) browse.hidden = way === "git";
    at.querySelector(".pick label").textContent = label;
    at.querySelector("footer .ui-main").textContent = action;
    say.textContent = about;
    input.placeholder = like;
    input.focus();
  };
  folderForm({
    title: "Add a source", top: [oneOf("Kind", [["folder", "Folder"], ["git", "From Git"]], way, turn), say], label: WAYS[way][0], action: WAYS[way][1],
    run: async (it) => (way === "git" ? () => git.addMarket(it, does) : invoke("add_source", { dir: it })),
    then: (next) => (typeof next === "function" ? next() : does.sourced()),
  });
  turn(way);
}

const page = (top, ...what) => [bar(top), h("div", { id: "scroll" }, h("div", { class: "column wide", id: "market" }, what))];

function drawList(does) {
  const again = () => $("shelves").replaceWith(shown(does));
  const search = h("input", { type: "search", class: "ui-input", placeholder: "Search", "aria-label": "Search the marketplace", "data-key": "market/search", spellcheck: "false", value: query, oninput: (e) => { query = e.target.value; again(); } });
  return page([title("Marketplace"), search, button("Install from Git", () => git.addressForm(does)), button("Add source", () => addSource(does))],
    h("header", { class: "top" }, h("h1", { class: "ui-head" }, "Marketplace"), oneOf("Show", Object.entries(KINDS).map(([k, [name]]) => [k, name]), kind, (k) => { kind = k; does.render(); })),
    problem(notice), git.shelf(does), shown(does));
}

function drawOne(x, does) {
  const here = does.apps().find((a) => a.id === x.id), other = along(x, does), from = shelves.find((s) => s.items.includes(x));
  const extensions = all().filter((y) => y.extends?.app === x.id);
  return page([crumb("Marketplace", () => { [at, notice] = [null, null]; does.render(); }), title(x.name)],
    h("header", { class: "top hero" }, art.draw(x),
      h("div", {}, h("h1", { class: "ui-head" }, x.name), h("small", { class: "ui-faint" }, what(x, does))),
      h("div", { class: "ui-row" }, here && button("Remove", () => does.remove(here), { class: "ui-plain" }), action(x, does, () => (x.brings.length || x.needs.length ? askFirst(x, does) : install(x, does))))),
    problem(notice),
    x.description && h("p", { class: "says" }, x.description),
    other && !here && h("p", { class: "ui-soft" }, `${other.name} isn't installed yet, so you get both.`),
    here && here.dir !== x.dir && h("p", { class: "ui-soft" }, `The one you have installed is in ${here.dir}.`),
    h("section", {}, h("h3", {}, isExtension(x) ? "What it adds and can reach" : "What it can reach"), reach(x, host(x, does)),
      other && !here && [h("h4", {}, other.name), reach(other)]),
    extensions.length > 0 && h("section", {}, h("h3", {}, `Extensions for ${x.name}`), h("div", { class: "ui-grid" }, extensions.map((y) => card(y, does)))),
    h("section", {}, h("h3", {}, "About"), facts(x.version && ["Version", x.version], ["Source", from.name], ["Id", code(x.id)], ["Folder", code(x.dir)])));
}

export function draw(does) {
  const one = at && all().find((x) => x.dir === at);
  return one ? drawOne(one, does) : drawList(does);
}

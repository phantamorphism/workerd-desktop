// Apps from Git: installing one by its address, and new versions of those that are here. What takes a while goes
// on in a dialog that says how far it is.
import * as art from "./art.js";
import { button, field, h, icon, invoke, large, listen } from "./dom.js";
import { bringing, isExtension, reach, runs } from "./market.js";

/** A name for what's under way, to go on with it or to cancel it. */
const newJob = () => Array.from(crypto.getRandomValues(new Uint8Array(12)), (b) => b.toString(16).padStart(2, "0")).join("");
const drop = (job) => invoke("git_drop", { job }).catch(() => {});

/** For people: without what every address has. */
export const shortly = (address) => address.replace(/^https:\/\/|^ssh:\/\/(git@)?|^git@/, "").replace(/\.git$/, "");
const lines = (l) => h("ul", { class: "plain" }, l.map((x) => h("li", {}, x)));

// --- One dialog, from an address to an app that runs ---

let box = null;
const close = () => box?.close();
/** Shows this in the dialog, in place of what was there. `no` is what the Escape key does, and false keeps it from closing. */
function show(title, { class: more, submit, no }, ...what) {
  if (!box) {
    box = h("dialog", { class: "ui-dialog", onclose: (e) => { e.target.remove(); if (box === e.target) box = null; } });
    document.body.append(box);
    box.showModal();
  }
  box.oncancel = (e) => { if (no === false) e.preventDefault(); else no?.(); };
  const form = h("form", { class: more, onsubmit: (e) => { e.preventDefault(); submit?.(); } }, h("h2", { class: "ui-title", id: "git-title" }, title), what);
  box.setAttribute("aria-labelledby", "git-title");
  box.replaceChildren(form);
  (form.querySelector("[autofocus]") ?? form.querySelector("footer .ui-main:not(:disabled)") ?? form.querySelector("footer button"))?.focus();
  return form;
}
const main = (label, props) => h("button", { class: "ui-button ui-main", ...props }, label);
/** What went wrong. The first line says it, and the rest is what a program printed. */
const bad = (text) => {
  const [first, ...rest] = text.trim().split("\n"), more = rest.join("\n").trim();
  return h("div", { class: "ui-stack", role: "alert" }, h("p", { class: "ui-bad" }, first), more && h("pre", { class: "ui-code" }, more));
};

/** Where the lines go that a job prints, and how far a download is. */
let hears = null;
await listen("git", ({ payload: { job, line, done, total } }) => { if (hears?.job === job) total ? hears.part(done, total) : hears.say(line); });

/** Something that takes a while. `run` gets its name, and what it throws shows here. */
async function wait({ title, say, job = newJob(), run, then }) {
  const log = h("ui-log", { class: "ui-mono steps", style: { "--ui-gap": "2px" }, label: "What it prints", hidden: true });
  const stop = button("Cancel", () => { stop.disabled = true; drop(job); });
  // The Escape key would only hide it.
  const far = h("progress", { "aria-label": title }), count = h("p", { class: "ui-soft far", hidden: true });
  const form = show(title, { class: "waits", no: false }, say && h("p", {}, say), far, count, log, h("footer", {}, stop));
  hears = { job, part: (done, total) => {
    [far.max, far.value, count.hidden] = [total, done, false];
    count.textContent = `${large(done)} of ${large(total)}`;
  }, say: (line) => {
    far.removeAttribute("value");
    count.hidden = true;
    log.hidden = false;
    log.append(h("div", {}, line));
    if (log.childElementCount > 500) log.firstElementChild.remove();
  } };
  let result;
  try { result = await run(job); } catch (e) {
    if (String(e) === "It was cancelled.") return close();
    form.querySelector("progress").replaceWith(bad(String(e)));
    stop.replaceWith(button("Close", close));
    box.oncancel = null;
    return;
  } finally { hears = null; }
  await then(result, job);
}

// --- Installing ---

/** Asks for an address. `does` is what the rest of the page can do, and `go` gets what someone gave. */
function form({ title, say, placeholder, go }, does, given, problem) {
  const input = h("input", { class: "ui-input ui-mono", required: true, autofocus: true, spellcheck: "false", autocapitalize: "off", autocomplete: "off", placeholder, value: given });
  show(title, { submit: () => go(input.value.trim(), does) },
    h("p", {}, say),
    field("Address of the repository", input, "Private ones work too, with the sign-in that Git on this computer has already."),
    problem && bad(problem), h("footer", {}, button("Cancel", close), main("Continue")));
}

export const addressForm = (does, given = "", problem = "") => form({
  title: "Install from Git", say: "Cell gets the repository and shows what the app does. Nothing of it runs until you say so.", placeholder: "https://github.com/someone/app", go: look,
}, does, given, problem);

/** Adds a marketplace by its address. */
export function addMarket(address, does) {
  const job = newJob();
  return wait({
    title: "Getting the list", say: shortly(address), job,
    run: () => tries(() => invoke("add_market", { job, address })),
    then: async (got) => {
      if (got?.problem) {
        return form({ title: "Add a marketplace", say: "A repository with a list of others. Adding it installs nothing and runs nothing.", placeholder: "https://github.com/someone/market", go: addMarket }, does, address, got.problem);
      }
      close();
      await does.sourced();
    },
  });
}

/** What went wrong comes back, so that the address can be put right. Who cancels has no more to say. */
async function tries(what) {
  try { return await what(); } catch (e) {
    if (String(e) !== "It was cancelled.") return { problem: String(e) };
    throw e;
  }
}

/** Gets what's at an address, and asks what to install from it. */
export function look(address, does) {
  const job = newJob();
  return wait({
    title: "Getting the repository", say: shortly(address), job,
    run: () => tries(() => invoke("git_look", { job, address })),
    then: async (got) => {
      if (got.problem) return addressForm(does, address, got.problem);
      await art.load(got.apps);
      choose(got, got.apps[0], job, does);
    },
  });
}

/** What it takes to get one ready. This runs outside of any sandbox, so it says that. */
const steps = (x) => x.build.length > 0 && h("div", { class: "ui-stack runs" },
  h("div", { class: "ui-notice ui-is-wait" }, icon("warn"), h("span", { class: "ui-grow" }, "To get it ready, this runs on your computer. It can do anything that you can.")), h("pre", { class: "ui-code" }, x.build.join("\n")));

const had = (x) => x.data && h("p", { class: "ui-bad" }, `An app with the same id, ${x.id}, left data here. This one gets that data, and the secrets saved for it.`);

/** One that needs secrets waits for them, unless it's an extension, which has no page to wait on. */
export const asksFirst = (x) => !isExtension(x) && x.secrets.length > 0;

function choose(got, x, job, does) {
  const host = x.extends && does.apps().find((a) => a.id === x.extends.app), here = does.apps().find((a) => a.id === x.id);
  const several = got.apps.length > 1 && h("ul", { class: "ui-list several", "aria-label": "Apps in this repository" }, got.apps.map((y) => h("li", {},
    h("button", { type: "button", class: "ui-item", "aria-current": y === x, "data-folder": y.folder, onclick: () => choose(got, y, job, does) }, art.draw(y), h("span", { class: "ui-item-text" }, y.name, h("small", {}, y.folder || "At the top"))))));
  const no = () => drop(job), comes = bringing(x, x.with, does, (b) => [had(b), steps(b)]);
  const open = () => { no(); close(); return does.open(here.id); }, one = here ? `${here.name} is here already` : `Install ${x.name}?`;
  show(got.apps.length > 1 ? `Install from ${got.name}` : one, { no, submit: here ? open : () => install(x, job, does, comes.chosen()) }, several,
    h("div", { class: "what" }, art.draw(x), h("div", {}, h("b", {}, x.name), h("small", {}, `${got.at} · ${shortly(got.address)}`))),
    got.waits && h("p", { class: "ui-soft" }, `This is the newest version that runs here. ${got.waits}`),
    x.description && h("p", {}, x.description),
    // What it would take to install says nothing about the one that's here.
    here ? h("p", {}, `You have it ${here.git ? `from ${shortly(here.git.address)}` : `from the folder ${here.dir}`}. There's nothing to install, and nothing that you have to remove.`) : [
      x.extends && !host && h("p", {}, `It extends ${x.extends.app}, which isn't here. It can run, but it adds nothing until that app is added.`),
      had(x),
      asksFirst(x) && h("p", {}, "It asks for secrets, so it doesn't start yet. Fill them in, then press Start."),
      reach(x, host), steps(x), comes.draw()],
    got.broken.length > 0 && h("details", {}, h("summary", {}, "Some of it can't be read"), got.broken.map((b) => h("pre", { class: "ui-code" }, b))),
    h("footer", {}, button("Cancel", () => { no(); close(); }), main(here ? `Open ${here.name}` : [x, ...x.with].some((w) => w.build.length || runs(w)) ? "Run this and install" : "Install")));
}

const install = (x, job, does, more) => wait({
  title: `Installing ${x.name}`, job,
  run: () => invoke("git_install", { job, folder: x.folder, agreed: true, with: more.map((w) => w.folder) }),
  then: async ({ id, with: came, failed }) => { close(); await does.came(id, x, came, failed); },
});

/** Gets the programs and the data that an app in a folder needs, as someone saw and agreed to. Gives back whether they're here now. */
export async function gets(x) {
  const sure = x.needs.filter((n) => n.sure);
  let here = !sure.length;
  if (!here) {
    await wait({
      title: `Getting ${sure.map((n) => n.name).join(" and ")}`, say: `${x.name} needs ${sure.length > 1 || sure[0].kind === "packages" ? "them" : "it"}.`,
      run: (job) => invoke("get_programs", { job, dir: x.dir, agreed: sure.map((n) => n.step).filter(Boolean) }),
      then: () => { here = true; close(); },
    });
  }
  return here;
}

// --- New versions ---

/** Gets a new version, and asks first if it does more than the one that's here. */
export function update(app, does) {
  return wait({
    title: `Getting ${app.name} ${app.newer}`, say: app.status.state === "running" ? `${app.at} goes on meanwhile.` : null,
    run: (job) => invoke("git_look_update", { job, id: app.id }),
    then: async (change, job) => {
      if (!change) { close(); return does.changed(); }
      const go = () => wait({
        title: `Updating ${app.name} to ${change.to}`, say: "It restarts when the new version is ready. If that doesn't start, this one comes back with its data.", job,
        run: () => invoke("git_update", { job, id: app.id, agreed: true }),
        then: async () => { close(); await does.changed(app.id); },
      });
      if (![change.grown, change.lost, change.deletes, change.changed].some((l) => l.length)) return go();
      show(`Update ${app.name} to ${change.to}?`, { no: () => drop(job), submit: go },
        change.grown.length > 0 && [h("p", {}, "This version does more than the one you have:"), lines(change.grown)],
        change.lost.length > 0 && [h("p", {}, "It has no name for some of what's saved now. That stays on the disk, and the app won't see it:"), lines(change.lost)],
        change.deletes.length > 0 && [h("p", {}, "It deletes this for good, once it has started. Backups from before still have it:"), lines(change.deletes)],
        change.changed.length > 0 && [h("p", {}, "You changed these files in Cell's copy. The new version's take their place:"), lines(change.changed)],
        h("footer", {}, button("Cancel", () => { drop(job); close(); }), main("Update")));
    },
  });
}

/** The button for a new version, where there is one. */
export const updateButton = (app, does) => app.newer && h("span", { class: "ui-row" }, app.large && h("small", { class: "ui-soft", title: "Its maker raised the number that says so. See what's new before you update." }, "May need attention"), button(`Update to ${app.newer}`, () => update(app, does), { class: "ui-main update", "data-update": app.id, "data-key": `update/${app.id}`, "aria-label": `Update ${app.name} to ${app.newer}` }));

export const ago = (ms) => {
  const minutes = Math.round((Date.now() - ms) / 60000), say = new Intl.RelativeTimeFormat("en", { numeric: "auto" });
  return minutes < 1 ? "just now" : minutes < 60 ? say.format(-minutes, "minute") : minutes < 1440 ? say.format(-Math.round(minutes / 60), "hour") : say.format(-Math.round(minutes / 1440), "day");
};

let looks = false;
/** The apps here that came from Git, for the marketplace. */
export function shelf(does) {
  const mine = does.apps().filter((a) => a.git);
  if (!mine.length) return null;
  const check = async () => {
    looks = true;
    does.render();
    try { await invoke("git_check", { id: null }); } finally { looks = false; }
    await does.changed();
  };
  const last = Math.min(...mine.map((a) => a.git.checked ?? 0));
  return h("section", { "data-source": "git" },
    h("header", {}, h("div", {}, h("h3", {}, "From Git"), h("small", {}, last ? `Looked for new versions ${ago(last)}` : "Not looked for new versions yet")),
      button("Check for updates", check, { disabled: looks, "aria-busy": looks || null, "data-key": "git/check" })),
    h("div", { class: "rows" }, mine.map((a) => h("div", { class: "row mine", "data-mine": a.id },
      art.draw(a),
      h("div", {}, h("b", {}, a.name), h("small", {}, `${a.at} · ${shortly(a.git.address)}${a.git.folder ? `, ${a.git.folder}` : ""}`),
        a.git.problem && h("details", { class: "ui-bad" }, h("summary", {}, a.git.problem.split("\n")[0]), h("pre", { class: "ui-code" }, a.git.problem.split("\n").slice(1).join("\n").trim())),
        a.waits && h("small", { class: "waits" }, a.waits)),
      updateButton(a, does) ?? h("small", {}, a.git.follows.tag ? "Stays at this version" : a.waits ? "Newest that runs here" : a.git.checked ? "Up to date" : ""),
      button("Open", () => does.open(a.id), { "aria-label": `Open ${a.name}` })))));
}

/** Before an app from Git goes: what goes with it. */
export async function removal(app) {
  const mine = await invoke("git_changed", { id: app.id }).catch(() => []);
  return [`It stops and leaves this list, and Cell deletes its copy of the repository. Its data stays.`, mine.length > 0 && `You changed ${mine.join(", ")} in that copy, and that goes too.`].filter(Boolean).join(" ");
}

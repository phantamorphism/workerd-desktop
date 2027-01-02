// Apps on the internet: what's shared, through which tunnel, and who has a pass.
import { lent } from "./connections.js";
import { ask, button, code, facts, field, glyph, h, invoke, oneOf } from "./dom.js";
import { shows } from "./folders.js";

let now = null;
export const load = async () => { now = await invoke("outside"); };
/** Does something to what's shared, and knows how it is after that. */
const change = async (what, given) => { const made = await invoke(what, given); await load(); return made; };
const of = (id) => now?.apps.find((a) => a.id === id);
export const shared = (id) => !!of(id)?.on;

const many = (n, what) => `${n.toLocaleString()}\u00a0${what}${n === 1 ? "" : "s"}`;
const WAYS = [["tailscale", "Tailscale"], ["cloudflare", "Cloudflare"]];
const nameOf = (way) => WAYS.find(([w]) => w === way)[1];

/** Puts it on the clipboard, or where that isn't allowed, selects it. */
async function copy(text, at) {
  try { await navigator.clipboard.writeText(text); } catch {
    getSelection().selectAllChildren(at);
    return false;
  }
  return true;
}
/** Something to take elsewhere, such as an address. */
function toCopy(text, what) {
  const shown = h("code", { class: "ui-mono ui-grow" }, text);
  const go = button("Copy", async () => { if (await copy(text, shown)) { go.textContent = "Copied"; setTimeout(() => { go.textContent = "Copy"; }, 1500); } }, { "aria-label": `Copy ${what}` });
  return h("div", { class: "taken" }, shown, go);
}

/** What someone outside can do once they have a pass. */
const reach = (app, paths) => paths?.includes("/") ? `Whoever has a pass can do all that you can in ${app.name}.` : paths?.length ? [`Whoever has a pass reaches what ${app.name} has for others: `, paths.flatMap((p, n) => [n ? ", " : "", code(p)]), "."] : `${app.name} has nothing for others any more, so nobody gets to it.`;
/** Whether the app says that it's made for this. */
const isFor = (app) => app.outside?.length > 0;

function shareDialog(app, { act }) {
  const host = h("input", { class: "ui-input ui-mono", required: true, autofocus: true, spellcheck: "false", autocomplete: "off", placeholder: "notes.example.com", value: of(app.id)?.host ?? "" });
  const cloudflare = now.way === "cloudflare";
  ask({
    title: `Share ${app.name} on the internet?`, say: "Anyone can find its address, and only who has a pass gets in. It's there while Cell runs and this computer is awake.",
    more: [h("p", {}, reach(app, app.outside)), lent(app) && h("p", {}, lent(app)), shows(app) && h("p", {}, shows(app)), cloudflare && field("Its name at Cloudflare", host, "One that leads to your tunnel.")], yes: "Share",
    then: () => act(app.id, () => change("share", { id: app.id, host: cloudflare ? host.value : null })),
  });
}

/** A new pass, which can't be shown again. */
function shown(app, made) {
  const tools = app.outside?.some((p) => p === "/mcp" || p === "/");
  ask({
    title: `A pass for ${made.name}`, say: "Copy what you need now. It isn't shown again, and whoever has it gets in.", no: "Done",
    more: [
      field("Pass, for Authorization: Bearer", toCopy(made.pass, "the pass")),
      made.link && field("Link, for a browser", toCopy(made.link, "the link")),
      made.address && tools && field("Command, for Claude Code", toCopy(`claude mcp add --transport http ${app.name.toLowerCase().replace(/[^a-z0-9]+/g, "-")} ${made.address}mcp --header "Authorization: Bearer ${made.pass}"`, "the command"), "When the app has tools at /mcp."),
    ],
  });
}

async function passDialog(app, does) {
  const name = h("input", { class: "ui-input", required: true, autofocus: true, autocomplete: "off", maxlength: 60, placeholder: "Claude" });
  const days = h("select", { class: "ui-input" }, [[1, "A day"], [30, "30 days"], [90, "90 days"], [365, "A year"]].map(([v, t]) => h("option", { value: v }, t)));
  days.value = 90;
  await ask({
    title: `New pass for ${app.name}`, say: "Give each agent or browser its own, so that you can see what it does and end it alone.",
    more: h("div", { class: "grid" }, field("Who it's for", name), field("Good for", days)), yes: "Make it",
    then: async () => {
      let made;
      if (await does.act(app.id, async () => { made = await change("make_pass", { id: app.id, name: name.value, days: +days.value }); })) shown(app, { ...made, name: name.value.trim() });
    },
  });
}

/** How its tunnel is. */
function going(a) {
  const t = a.tunnel;
  if (t?.state === "up") return [h("i", { class: "ui-dot ui-is-ok" }), "On the internet"];
  if (t?.state === "asks") return [h("i", { class: "ui-dot ui-is-wait" }), `${nameOf(now.way)} wants something first: ${t.text}`];
  if (t?.state === "failed") return [h("i", { class: "ui-dot ui-is-bad" }), h("span", { class: "ui-bad" }, t.reason)];
  return [h("i", { class: "ui-dot ui-is-wait" }), "Starting"];
}

/** The part of an app's settings about this. */
export function draw(app, does) {
  const a = of(app.id), { act, when } = does, on = !!a?.on, passes = a?.passes ?? [];
  const row = (p) => h("div", { class: "row pass", "data-pass": p.name },
    h("span", {}, p.name, h("small", { class: p.until < Date.now() ? "ui-bad" : null }, p.until < Date.now() ? "Has run out" : `Until ${new Date(p.until).toLocaleDateString([], { day: "numeric", month: "long", year: "numeric" })}`)),
    h("small", {}, [p.used ? `Last used ${when(p.used)}` : "Never used", p.calls > 0 && many(p.calls, "call"), p.open > 0 && `${p.open} open now`].filter(Boolean).join(" · ")),
    glyph("trash", `End the pass for ${p.name}`, () => ask({
      title: `End the pass for ${p.name}?`, say: "It opens nothing from then on, and what it has open closes.", yes: "End it", danger: true,
      then: () => act(app.id, () => change("end_pass", { id: app.id, pass: p.id })),
    })));
  return h("div", { id: "internet" }, [
    h("h2", { class: "part" }, "On the internet"),
    h("p", { class: "hint" }, on ? reach(app, a.paths) : !isFor(app) ? [`Nobody outside this computer can reach ${app.name}, and it isn't made for that. An app that is says what's for others in its app.json, in `, code("outside"), "."] : `Nobody outside this computer can reach ${app.name}. You can share it through ${nameOf(now.way)}, for example with an agent in the cloud.`),
    on && lent(app) && h("p", { class: "hint" }, lent(app)),
    on && h("div", { class: "ui-card sharing" },
      h("p", { class: "state" }, going(a)),
      a.tunnel?.state === "asks" && toCopy(a.tunnel.link, "the address to allow it at"),
      a.address && toCopy(a.address, "the address")),
    on ? button("Stop sharing", () => act(app.id, () => change("unshare", { id: app.id })), { class: "add" })
      : isFor(app) && button("Share", () => shareDialog(app, does), { class: "ui-main add" }),
    (on || passes.length > 0) && [
      h("h2", { class: "part" }, "Passes"),
      h("p", { class: "hint" }, passes.length ? on ? null : "They open nothing while the app isn't shared." : "Nobody gets in yet. Make a pass for each agent or browser that should."),
      h("div", { class: "rows passes" }, passes.map(row)),
      button("New pass", () => passDialog(app, does), { class: "add" }),
      a.refused > 0 && h("p", { class: "hint" }, `${many(a.refused, "call")} without a good pass turned away since Cell started. Who got in is in ${now.log}.`),
    ],
  ].flat().filter(Boolean));
}

/** The part of Cell's own settings about this. */
export function choose({ tell }) {
  const on = now.apps.filter((a) => a.on);
  const tunnel = h("input", { class: "ui-input ui-mono", "data-key": "set/tunnel", spellcheck: "false", autocomplete: "off", value: now.tunnel ?? "", placeholder: "cell", onchange: (e) => tell(() => invoke("choose_tunnel", { way: "cloudflare", tunnel: e.target.value })) });
  // Without a tunnel yet, there's its name to fill in first.
  const way = choose.way ?? now.way;
  return [
    oneOf("Tunnel", WAYS, way, (to) => tell(async () => {
      choose.way = to === "cloudflare" && !now.tunnel ? to : undefined;
      if (!choose.way) await invoke("choose_tunnel", { way: to, tunnel: null });
    })),
    way === "cloudflare" && field("Name of your tunnel there", tunnel, "The one from `cloudflared tunnel create`."),
    h("small", { class: "ui-soft" }, way === "tailscale" ? "Your computer's own name at Tailscale, for three apps at once." : "A name of your own domain for each app."),
    facts(["Shared now", on.length ? on.map((a) => a.name).join(", ") : "Nothing"]),
    on.length > 0 && h("div", { class: "ui-row" }, button("Stop sharing everything", () => tell(async () => { for (const a of on) await invoke("unshare", { id: a.id }); }))),
  ];
}

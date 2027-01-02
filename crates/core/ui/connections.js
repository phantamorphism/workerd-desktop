// Accounts that are linked with Cell, and which apps may use them. Linking is in Cell's settings. An app that asks says so
// over its own page, and its settings have a switch under Reach.
import { ask, away, button, check, code, field, h, icon, invoke, problem } from "./dom.js";

let all = [];
export const load = async () => { all = await invoke("connections"); };
const of = (id) => all.find((s) => s.id === id);
export const nameOf = (id) => of(id)?.name ?? id;

const day = (ms) => new Date(ms).toLocaleDateString([], { day: "numeric", month: "long", year: "numeric" });
const over = (l) => l.refused || (l.until && l.until < Date.now());
const and = (l) => (l.length > 1 ? `${l.slice(0, -1).join(", ")} and ${l.at(-1)}` : l[0]);
/** The accounts that an app uses now, by the names of their services. */
export const uses = (app) => (app.connects ?? []).filter((id) => app.connections?.[id] && of(id)?.linked).map(nameOf);
/** What someone outside gets along with an app that they can reach. */
export const lent = (app) => uses(app).length > 0 && `It can use your ${and(uses(app))} account, so whoever has a pass can have it do things there.`;

/** Links an account with a token. */
const tokenDialog = (s, done) => {
  const el = h("input", { type: "password", class: "ui-input ui-mono", required: true, autofocus: true, autocomplete: "off", spellcheck: "false", "data-key": "connection/token" });
  return ask({
    title: `${s.linked ? "Change" : "Link"} your ${s.name} account`,
    say: `Make a token at ${s.name}, and paste it here. You choose there what it may do${s.id === "github" ? ", and in which repositories" : ""}. Every app that you let use it can do all of that.`,
    more: [h("div", {}, away(`Make a token at ${s.name}`, s.makes)), field("Token", el, "It's kept with the apps' secrets. No app sees it, and it's in no backup.")],
    yes: "Link", run: () => invoke("link", { service: s.id, token: el.value }), then: done,
  });
};

/** One service, in Cell's settings. */
function card(s, apps, tell) {
  const l = s.linked, asks = apps.filter((a) => a.connects?.includes(s.id));
  const link = () => tokenDialog(s, () => tell(async () => {}));
  const signIn = () => tell(() => invoke("sign_in", { service: s.id }));
  const state = !l ? "Not linked" : over(l) ? h("span", { class: "ui-bad" }, `${l.who}. ${s.name} doesn't take its key any more, so link it again`) : [l.who, l.until && `, until ${day(l.until)}`];
  return h("div", { class: "ui-card account", "data-service": s.id },
    h("div", { class: "what" }, h("div", { class: "ui-grow" }, h("b", {}, s.name), h("small", { "data-key": `connection/${s.id}/state` }, state)),
      h("div", { class: "ui-row" },
        l && !over(l) && button("Check", () => tell(() => invoke("check_connection", { service: s.id })), { class: "ui-plain", "aria-label": `Check the ${s.name} account`, title: `Ask ${s.name} whether it still takes the key` }),
        !s.doing && (s.signsIn
          ? [button(l ? "Sign in again" : "Sign in", signIn, { class: !l && "ui-main", "aria-label": `Sign in at ${s.name}` }), button("Use a token", link, { class: "ui-plain", "aria-label": `Use a token for ${s.name}` })]
          : button(l ? "Change" : "Link", link, { class: !l && "ui-main", "aria-label": `${l ? "Change" : "Link"} the ${s.name} account` })),
        l && button("Unlink", () => ask({
          title: `Unlink ${s.name}?`, say: `No app can use ${l.who} any more, and Cell forgets the key. The key itself goes on at ${s.name} until you end it there.`, yes: "Unlink", danger: true,
          more: h("div", {}, away(`Your keys at ${s.name}`, s.manages)), then: () => tell(() => invoke("unlink", { service: s.id })),
        }), { class: "ui-plain", "aria-label": `Unlink the ${s.name} account` }))),
    s.doing && h("div", { class: "ui-stack doing", role: "status" },
      h("p", {}, `Type this code on ${s.name}'s own page, and say yes there:`), h("div", { class: "code" }, code(s.doing.code)),
      h("div", { class: "ui-row" }, away(`Open ${s.name}`, s.doing.page, { class: "ui-main" }), button("Cancel", () => tell(() => invoke("stop_sign_in", { service: s.id })), { "aria-label": `Cancel the sign-in at ${s.name}` }))),
    problem(s.problem),
    l && (asks.length > 0 || s.id === "github") && h("div", { class: "ui-stack" },
      asks.map((a) => check(`connection/${s.id}/${a.id}`, a.name, !!a.connections?.[s.id], (on) => tell(() => invoke("let_use", { id: a.id, service: s.id, on })), { hint: s.id in (a.connections ?? {}) ? null : "It asks to use this account" })),
      s.id === "github" && check("connection/git", "Cell itself, to get apps from Git", l.git, (on) => tell(() => invoke("let_git", { on })), { hint: "Only for what Git on this computer isn't signed in to see." })),
    l && !asks.length && h("small", { class: "ui-soft" }, "No app asks for it yet."));
}

/** The part of Cell's own settings about this. */
export const part = (apps, tell) => all.map((s) => card(s, apps, tell));

/** Over an app that asks for an account and has no answer yet. `by` is the app that shows, and `app` may be an extension of it. */
function request(app, by, id, { act, settings }) {
  const s = of(id), answer = (on) => act(by.id, () => invoke("let_use", { id: app.id, service: id, on })), key = `connection/${app.id}/${id}`;
  return h("div", { class: "ui-notice trouble asks", role: "status", "data-asks": `${app.id}/${id}` }, icon("person"),
    h("span", { class: "ui-grow" }, `${app.name} asks to use your ${s.name} account${s.linked ? `, ${s.linked.who}. It could do there what your key may do, and never sees the key itself.` : ". None is linked yet."}`),
    h("span", { class: "ui-row" },
      s.linked ? button("Allow", () => answer(true), { class: "ui-main", "data-key": `${key}/yes` }) : button(`Link ${s.name}`, settings, { class: "ui-main", "data-key": `${key}/link` }),
      button("Don't allow", () => answer(false), { "data-key": `${key}/no` })));
}
export const notices = (app, apps, does) => [app, ...apps.filter((a) => a.extends?.app === app.id)]
  .flatMap((a) => (a.connects ?? []).filter((id) => of(id) && !(id in (a.connections ?? {}))).map((id) => request(a, app, id, does)));

/** The switches in an app's own settings, under Reach. */
export const switches = (app, { act, settings }) => (app.connects ?? []).filter(of).map((id) => {
  const s = of(id);
  return s.linked ? check(`reach/connection/${id}`, `${s.name}, as ${s.linked.who}`, !!app.connections?.[id], (on) => act(app.id, () => invoke("let_use", { id: app.id, service: id, on })), { hint: "Switched off, it stops at once." })
    : h("div", { class: "ui-row" }, h("span", {}, `${s.name}. No account is linked.`), button(`Link ${s.name}`, settings));
});

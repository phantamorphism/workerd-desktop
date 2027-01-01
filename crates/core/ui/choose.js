// A list to choose from where each choice says what it is. A <select> has room for names only.

import { h } from "./dom.js";

/** A field that shows what's chosen, and a menu under it. `options` are `{ value, name, says }`. */
export function choose(key, value, options, set, { label }) {
  const now = options.find((o) => o.value === value);
  const at = h("button", { type: "button", class: "ui-input choose", tabindex: 0, "data-key": key, "aria-label": `${label}: ${now?.name ?? value}`, title: now?.says }, h("span", {}, now?.name ?? value));
  const take = (o) => {
    // Before the change, which draws the page again and gives the focus back to the same key.
    menu.close();
    at.focus();
    if (o.value !== value) set(o.value);
  };
  const menu = h("ui-menu", { class: "choices", "aria-label": label, "data-for": key }, h("div", { role: "group" }, options.map((o) =>
    h("button", { type: "button", "aria-checked": o === now, "data-key": `${key}/${o.value}`, "data-value": o.value, onclick: () => take(o) }, h("span", {}, h("b", {}, o.name), " ", h("small", {}, o.says))))));
  menu.button = at;
  return h("div", {}, at, menu);
}

// As the list of a <select> does. The field may have moved out of sight.
addEventListener("resize", () => document.querySelector(".choices:popover-open")?.close());

/** Which list is open. */
export const opened = () => document.querySelector(".choices:popover-open")?.dataset.for;
/** Opens it again after the page was drawn, for example because the field before it had changed. */
export const reopen = (key) => document.querySelector(`.choices[data-for="${CSS.escape(key)}"]`)?.show();

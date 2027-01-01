// A list to choose from where each choice says what it is. A <select> has room for names only.

import { h } from "./dom.js";

const BESIDE = 4, EDGE = 8;
let count = 0;
/** Puts the list that's open in its place. */
let place = () => {};
for (const what of ["scroll", "resize"]) addEventListener(what, () => place(), true);

/**
 * A button that shows what's chosen and opens the list. `options` are `{ value, name, says }`.
 * The keys are those of a <select>: arrows, Home, End, the first letters of a name, Enter and Escape.
 */
export function choose(key, value, options, set, { label, ...props }) {
  const id = `choices-${count++}`, now = options.find((o) => o.value === value);
  const close = () => list.hidePopover();
  const take = (o) => {
    close();
    // Before the change, which draws the page again and gives the focus back to the same key.
    at.focus();
    if (o.value !== value) set(o.value);
  };
  // A list that opens under a mouse at rest gets these as well.
  const follow = (e) => (e.movementX || e.movementY) && e.currentTarget.focus({ preventScroll: true });
  const items = options.map((o) => h("div", { role: "option", tabindex: -1, "aria-selected": o === now, "data-key": `${key}/${o.value}`, "data-value": o.value, onclick: () => take(o), onpointermove: follow },
    h("b", {}, o.name), " ", h("small", {}, o.says)));

  let typed = "", forget;
  /** The next name that starts with what was typed. One letter again and again goes through its names. */
  const named = (letter) => {
    clearTimeout(forget);
    forget = setTimeout(() => { typed = ""; }, 700);
    typed += letter.toLowerCase();
    const same = [...typed].every((c) => c === typed[0]), start = items.indexOf(document.activeElement) + (same ? 1 : 0);
    const next = options.map((_, i) => (start + i) % options.length).find((i) => options[i].name.toLowerCase().startsWith(same ? typed[0] : typed));
    return items[next];
  };
  const onkeydown = (e) => {
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    const i = items.indexOf(document.activeElement);
    // The button has the focus again by the time that Tab moves on from it.
    if (e.key === "Tab") return close();
    // A space can be part of a name that's being typed.
    if (e.key === "Enter" || (e.key === " " && !typed)) { e.preventDefault(); return options[i] && take(options[i]); }
    const to = { ArrowDown: items[Math.min(i + 1, items.length - 1)], ArrowUp: items[Math.max(i - 1, 0)], Home: items[0], End: items.at(-1) }[e.key] ?? (e.key.length === 1 && named(e.key));
    if (to === false) return;
    e.preventDefault();
    to?.focus();
  };

  const list = h("div", { id, class: "choices", role: "listbox", popover: "auto", "aria-label": label, "data-for": key, onkeydown, ontoggle: (e) => {
    at.setAttribute("aria-expanded", e.newState === "open");
    if (e.newState !== "open") place = () => {};
  } }, items);
  /** Under the button, or over it, or wherever all of it fits. */
  const here = () => {
    const b = at.getBoundingClientRect(), { offsetWidth: w, offsetHeight: tall } = list;
    const under = b.bottom + BESIDE, over = b.top - BESIDE - tall, last = innerHeight - EDGE - tall;
    list.style.left = `${Math.max(EDGE, Math.min(b.left, innerWidth - EDGE - w))}px`;
    list.style.top = `${Math.max(EDGE, under <= last ? under : over < EDGE ? last : Math.min(over, last))}px`;
  };
  const show = () => {
    typed = "";
    // Safari doesn't focus a button that's clicked, and closing gives the focus back to what had it.
    at.focus({ preventScroll: true });
    list.showPopover();
    place = here;
    place();
    (items[options.indexOf(now)] ?? items[0]).focus();
  };
  // Without a tabindex of its own, Safari's Tab key would pass over a button, but not over a <select>.
  const at = h("button", { type: "button", class: "choose", tabindex: 0, "data-key": key, "aria-haspopup": "listbox", "aria-expanded": false, "aria-controls": id, "aria-label": `${label}: ${now?.name ?? value}`, title: now?.says, ...props,
    popovertarget: id, onclick: (e) => { e.preventDefault(); if (list.matches(":popover-open")) close(); else show(); },
    onkeydown: (e) => { if (["ArrowDown", "ArrowUp"].includes(e.key)) { e.preventDefault(); show(); } } }, h("span", {}, now?.name ?? value));
  return h("div", {}, at, list);
}

/** Which list is open. */
export const opened = () => document.querySelector(".choices:popover-open")?.dataset.for;
/** Opens it again after the page was drawn, for example because the field before it had changed. */
export const reopen = (key) => document.querySelector(`.choose[data-key="${CSS.escape(key)}"]`)?.click();

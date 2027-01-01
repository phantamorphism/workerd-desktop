// An app's picture: its own, or its first letter on a color that stays the same for it.
import { h, invoke } from "./dom.js";

/** By folder. One that can't be read is null, and drawn like one that isn't there. */
const pictures = new Map();

/** Reads the pictures of these apps that aren't here yet, or all of them `again`. */
export async function load(apps, again = false) {
  await Promise.all(apps.filter((x) => x.icon && (again || !pictures.has(x.dir))).map(async ({ dir }) => {
    const old = pictures.get(dir);
    try { pictures.set(dir, URL.createObjectURL(new Blob([await invoke("icon", { dir })], { type: "image/png" }))); } catch (e) { pictures.set(dir, null); console.warn(e); }
    if (old) URL.revokeObjectURL(old);
  }));
}

export function draw(x) {
  const url = x.icon && pictures.get(x.dir);
  if (url) return h("img", { class: "art", src: url, alt: "" });
  const letter = h("span", { class: "art", "aria-hidden": true }, [...x.name.trim()][0]?.toUpperCase() ?? "?");
  letter.style.setProperty("--hue", [...x.id].reduce((n, c) => (n * 31 + c.codePointAt(0)) % 360, 7));
  return letter;
}

const drawn = new Map();
/** The same element each time for one place on the page, since a new picture blinks when it's drawn. */
export function keep(place, x) {
  const key = `${place}/${x.id}`, looks = JSON.stringify([x.name, x.icon && pictures.get(x.dir)]);
  if (drawn.get(key)?.looks !== looks) drawn.set(key, { looks, element: draw(x) });
  return drawn.get(key).element;
}

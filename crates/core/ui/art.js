// An app's picture: the one that someone chose for it, its own, or its first letter on a color that stays the same for it.
import { h, invoke } from "./dom.js";

/** One that can't be read is null, and drawn like one that isn't there. */
const pictures = new Map();
/** An app's own picture goes by its folder, and one that someone chose by when that was. */
const source = (x) => x.display?.icon ? `${x.id} ${x.display.icon}` : x.icon ? x.dir : null;

/** Reads the pictures of these apps that aren't here yet, or all of them `again`. */
export async function load(apps, again = false) {
  await Promise.all(apps.filter((x) => source(x) && (again || !pictures.has(source(x)))).map(async (x) => {
    const from = source(x), old = pictures.get(from);
    const read = () => x.display?.icon ? invoke("chosen_icon", { id: x.id }) : invoke("icon", { dir: x.dir });
    try { pictures.set(from, URL.createObjectURL(new Blob([await read()], { type: "image/png" }))); } catch (e) { pictures.set(from, null); console.warn(e); }
    if (old) URL.revokeObjectURL(old);
  }));
}

const picture = (x) => pictures.get(source(x)) || null;
export const draw = (x) => h("ui-avatar", { name: x.name, kind: "app", src: picture(x) });

const drawn = new Map();
/** The same element each time for one place on the page, since a new picture blinks when it's drawn. */
export function keep(place, x) {
  const key = `${place}/${x.id}`, looks = JSON.stringify([x.name, picture(x)]);
  if (drawn.get(key)?.looks !== looks) drawn.set(key, { looks, element: draw(x) });
  return drawn.get(key).element;
}

// How an app shows in Cell: its name, its icon and its group in the sidebar. Cell keeps what someone chose here,
// over what app.json says, and saves each change as it's made.
import * as art from "./art.js";
import { button, code, field, h, invoke } from "./dom.js";

/** More than the page needs. It is what a phone wants for an app on its home screen. */
const SIZE = 512;

/** Any picture that the browser can read, as a small square PNG with all of it in there. */
async function small(file) {
  const img = new Image(), src = URL.createObjectURL(file);
  try {
    img.src = src;
    await img.decode().catch(() => { throw `Cell can't read ${file.name} as a picture. A PNG, a JPEG or an SVG works.`; });
    // A drawing may have no size of its own.
    const [w, high] = [img.naturalWidth || SIZE, img.naturalHeight || SIZE], scale = SIZE / Math.max(w, high);
    const canvas = h("canvas", { width: SIZE, height: SIZE }), on = canvas.getContext("2d");
    on.imageSmoothingQuality = "high";
    on.drawImage(img, (SIZE - w * scale) / 2, (SIZE - high * scale) / 2, w * scale, high * scale);
    const png = await new Promise((done) => canvas.toBlob(done, "image/png"));
    return [...new Uint8Array(await png.arrayBuffer())];
  } finally { URL.revokeObjectURL(src); }
}

/** `x` is the app in Cell's list, and `app` is its app.json. `change` runs what it's given and then draws this again. */
export function draw(x, app, { groups, host, change }) {
  const set = (what) => change(() => invoke("set_display", { id: x.id, ...what }));
  const icon = (picture) => change(async () => invoke("set_icon", { id: x.id, picture: picture && await small(picture) }));
  const file = h("input", { type: "file", accept: "image/*", hidden: true, "aria-label": "Picture for the icon", onchange: () => file.files[0] && icon(file.files[0]) });
  const text = (key, value = "", props) => h("input", { class: "ui-input", "data-key": `display/${key}`, "data-sent": value, value, autocomplete: "off", onchange: ({ target }) => { target.dataset.sent = target.value; set({ [key]: target.value }); }, ...props });
  const chosen = x.display?.icon, renamed = x.display?.insteadOf !== undefined;
  const from = chosen ? "The picture that you chose." : app.icon ? ["From app.json: ", code(app.icon)] : "app.json names no icon, so this is its first letter.";
  return h("section", { id: "display", "data-app": x.id },
    h("div", { class: "looks" }, art.draw(x), h("div", {},
      h("h3", {}, "Icon"), h("small", {}, from),
      h("div", { class: "ui-row" },
        button("Choose a picture", () => file.click(), { "data-key": "display/icon" }),
        chosen && button(app.icon ? "Use the app's own icon" : "Use its first letter", () => icon(null), { class: "ui-plain", "data-key": "display/own-icon" })), file)),
    h("div", { class: "grid" },
      field("Name", text("name", x.name, { placeholder: app.name }), renamed && [`app.json says ${app.name}. `, button("Use that", () => set({ name: "" }), { class: "ui-plain", "data-key": "display/own-name" })]),
      field("Group in the sidebar", text("group", (host ?? x).display?.group, { list: "groups", placeholder: "None", disabled: !!host }), host ? `It shows under ${host.name}, and goes where that goes.` : "Apps with the same group are together, under its name."),
      h("datalist", { id: "groups" }, groups.map((value) => h("option", { value })))),
    h("p", { class: "hint" }, "Only how it shows in Cell, saved as you change it. app.json stays as it is, so a Git pull or an update has nothing in its way."));
}

/** Puts what `next` says in the place of what's here, around the text fields. Saving one takes a moment, and someone
 * may be typing in the other by then. */
export function again(here, next) {
  for (const part of [".looks", "datalist"]) here.querySelector(part).replaceWith(next.querySelector(part));
  for (const at of here.querySelectorAll("ui-field")) {
    const had = at.querySelector("input"), made = next.querySelector(`[data-key="${had.dataset.key}"]`), hint = made.parentNode.querySelector("small");
    // Only if it differs, since this takes away what's selected.
    if (had.value === had.dataset.sent && had.value !== made.value) had.value = had.dataset.sent = made.value;
    had.placeholder = made.placeholder;
    at.querySelector("small")?.remove();
    if (hint) at.append(hint);
  }
}

// How the page reaches Cell in a browser: over HTTP, with the token that came with its address. Each app
// shows in a frame here, where the desktop window has a webview. A frame stays as it is while others show.
import { h } from "./palette/palette.js";

const KEY = "token";

const heard = new Map();
const tell = (event, payload) => { for (const f of heard.get(event) ?? []) f({ payload }); };
async function listen(event, f) { heard.set(event, [...(heard.get(event) ?? []), f]); }

const request = (path, more) => fetch(`/api/${path}`, { ...more, headers: { authorization: `Bearer ${localStorage.getItem(KEY)}` } });

async function call(command, args = {}) {
  const r = await request(command, { method: "POST", body: JSON.stringify(args) }).catch(() => null);
  if (!r) { lost(); throw "Cell doesn't answer"; }
  if (r.status === 401) { signIn(); return new Promise(() => {}); }
  if (r.headers.get("content-type") === "application/octet-stream") return r.arrayBuffer();
  const answer = await r.json();
  if (!r.ok) throw answer;
  return answer;
}

/** In place of everything else, since nothing works without Cell. */
const instead = (title, text, ...more) => document.body.replaceChildren(h("main", { class: "ui-empty instead" }, h("h1", { class: "ui-head" }, title), h("p", {}, text), more));

function signIn() {
  const input = h("input", { class: "ui-input", type: "password", placeholder: "http://cell.localhost:4400/#…", "aria-label": "Address", autocomplete: "off", autofocus: true });
  const onsubmit = (e) => {
    e.preventDefault();
    localStorage.setItem(KEY, input.value.trim().split("#").at(-1));
    location.reload();
  };
  instead("Open Cell with its whole address", ["It ends in a # and a long code. The command ", h("code", { class: "ui-mono" }, "cell status"), " shows it."], h("form", { onsubmit }, input, h("button", { class: "ui-button ui-main" }, "Open")));
  input.focus();
  // The whole address, pasted over this one, is the same page to a browser.
  addEventListener("hashchange", () => location.reload());
}

let gone = false, build = null;
function lost() {
  if (gone) return;
  gone = true;
  instead("Cell has stopped", "This page comes back when Cell does.");
  const again = setInterval(async () => { if (await fetch("/style.css", { cache: "no-store" }).catch(() => null)) { clearInterval(again); location.reload(); } }, 1000);
}

// --- Windows, as frames ---

const frames = h("div", { id: "frames" });
/** Each app's open windows, by id and then by name. */
const open = new Map();
/** What was last asked to show. */
let shown = null;

/** Puts right which windows are open: those that open with an app that runs, and those that someone opened. */
async function settle() {
  const pages = await call("pages");
  for (const [id, windows] of open) if (!pages[id]) { for (const w of windows.values()) w.frame?.remove(); open.delete(id); }
  for (const [id, all] of Object.entries(pages)) {
    if (!open.has(id)) open.set(id, new Map(all.filter((w) => w.opens).map((w) => [w.name, w])));
    for (const w of all) {
      const had = open.get(id).get(w.name);
      if (!had) continue;
      // The app may be called something else since.
      had.title = w.title;
      // What a frame may do is settled when its page loads.
      if (had.microphone !== w.microphone) {
        had.microphone = w.microphone;
        had.frame?.remove();
        had.frame = null;
        if (shown?.which?.[0] === id && shown.which[1] === w.name) await own.show_window({ ...shown, focus: false });
      }
    }
  }
  return pages;
}

const address = async (id, path) => {
  const to = await call("way_in", { id, path });
  return `http://${to.host}${location.port && `:${location.port}`}${to.path}`;
};

const own = {
  async windows() {
    await settle();
    return Object.fromEntries([...open].map(([id, windows]) => [id, [...windows.values()].map(({ name, title }) => ({ name, title, place: "inside", stays: true }))]));
  },
  async open_window({ id, name }) {
    const w = (await settle())[id]?.find((w) => w.name === name);
    if (!w) throw `there is no window "${name}"`;
    if (!open.get(id).has(name)) open.get(id).set(name, w);
    tell("windows", id);
  },
  /** Its page opens once more in a tab. The one here stays. */
  async place_window({ id, name }) {
    const tab = window.open("about:blank");
    tab.opener = null;
    tab.location = await address(id, open.get(id).get(name).path);
  },
  async show_window({ which, margins, focus }) {
    shown = { which, margins };
    const w = which && open.get(which[0])?.get(which[1]);
    for (const f of frames.children) f.classList.toggle("away", f !== w?.frame);
    if (!w) return;
    w.frame?.classList.remove("away");
    if (!w.frame) {
      w.frame = h("iframe", { title: w.title });
      // All but leading this page somewhere else.
      w.frame.sandbox = "allow-scripts allow-same-origin allow-forms allow-modals allow-popups allow-popups-to-escape-sandbox allow-downloads allow-pointer-lock";
      w.frame.allow = `clipboard-read; clipboard-write; fullscreen${w.microphone ? "; microphone; on-device-speech-recognition" : ""}`;
      w.frame.src = await address(which[0], w.path);
      frames.append(w.frame);
    }
    // The margins count from the edges of the page, and the frames lie in the sheet.
    const sheet = frames.parentNode.getBoundingClientRect();
    Object.assign(frames.style, { left: `${margins.left - sheet.left}px`, top: `${margins.top - sheet.top}px`, right: `${margins.right - innerWidth + sheet.right}px`, bottom: `${margins.bottom - innerHeight + sheet.bottom}px` });
    if (focus) w.frame.focus();
  },
};

const invoke = (command, args) => (own[command] ?? ((args) => call(command, args)))(args ?? {});

// --- What happens ---

async function watch() {
  const r = await request("events").catch(() => null);
  if (!r) return lost();
  if (r.status === 401) return signIn();
  build ??= (await call("hello")).build;
  const lines = r.body.pipeThrough(new TextDecoderStream()).getReader();
  for (let rest = ""; ;) {
    const { value, done } = await lines.read().catch(() => ({ done: true }));
    if (done) {
      // Cell cuts off a page that can't keep up, and then that one reads everything again.
      const hello = await request("hello", { method: "POST" }).then((r) => r.ok && r.json(), () => null);
      if (!hello) return lost();
      // Another version has another page.
      if (hello.build !== build) return location.reload();
      watch();
      await settle();
      return tell("again");
    }
    const all = (rest + value).split("\n");
    rest = all.pop();
    for (const line of all.filter(Boolean)) {
      const { event, payload } = JSON.parse(line);
      // A frame of an app that stopped shows an old page, and the next start has another session.
      if (event === "status" && payload[1].state !== "stopping") { await settle(); tell("windows", payload[0]); }
      tell(event, payload);
    }
  }
}
/** Takes the token from the address, and leaves it out of what the browser shows and remembers. */
export function connect() {
  if (location.hash.length > 32) {
    localStorage.setItem(KEY, location.hash.slice(1));
    history.replaceState(null, "", location.pathname);
  }
  document.getElementById("sheet").append(frames);
  watch();
  return { invoke, listen };
}

// Drives a Tauri window through WebKitWebDriver: real clicks and keys, in the app as built.
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { gone, sleep, tree } from "./lib.mjs";

const ELEMENT = "element-6066-11e4-a52e-4f735466cecf";

export async function launch(binary, args = [], env = {}) {
  const port = 4500 + Math.floor(Math.random() * 400), at = `http://127.0.0.1:${port}`;
  const driver = spawn("WebKitWebDriver", [`--port=${port}`], {
    env: { ...process.env, TAURI_AUTOMATION: "true", TAURI_WEBVIEW_AUTOMATION: "true", ...env }, stdio: ["ignore", "ignore", process.env.VERBOSE ? "inherit" : "ignore"],
  });
  const call = async (method, path, body) => {
    const r = await fetch(at + path, { method, body: body && JSON.stringify(body), headers: { "content-type": "application/json" } });
    const { value } = await r.json();
    if (value?.error) throw new Error(`${value.error}: ${value.message}`);
    return value;
  };
  for (let i = 0; ; i++) {
    try { await fetch(at + "/status"); break; } catch (e) { if (i > 50) throw e; await sleep(100); }
  }
  const { sessionId } = await call("POST", "/session", { capabilities: { alwaysMatch: { "webkitgtk:browserOptions": { binary, args } } } });
  const s = `/session/${sessionId}`;
  const find = async (using, value, wait = 5000) => {
    for (const end = Date.now() + wait; ;) {
      try { return (await call("POST", `${s}/element`, { using, value }))[ELEMENT]; } catch (e) {
        if (Date.now() > end) throw new Error(`not on the page: ${value}`);
        await sleep(50);
      }
    }
  };
  const lit = (t) => (t.includes('"') ? `'${t}'` : `"${t}"`);
  const page = {
    css: (q, wait) => find("css selector", q, wait),
    button: (t, wait) => find("xpath", `//button[normalize-space()=${lit(t)} or @aria-label=${lit(t)}]`, wait),
    async click(what) {
      for (let i = 0; ; i++) {
        const el = await (what.startsWith("css:") ? page.css(what.slice(4)) : page.button(what));
        // The page may be drawn again between finding and clicking.
        try { return await call("POST", `${s}/element/${el}/click`, {}); } catch (e) { if (i > 5) throw new Error(`can't click ${what}: ${e.message}`); await sleep(100); }
      }
    },
    /** Opens the settings of the app that shows, at one of the tabs there. */
    async tab(name) {
      if (await page.run(() => !document.querySelector("#head"))) await page.click("css:[data-setup]");
      if (name) await page.click(`css:[data-tab=${name}]`);
    },
    /** Replaces a field's text by typing, and leaves the field. */
    async fill(q, text) {
      const el = await page.css(q);
      // Selects the text and types over it. WebDriver's own "clear" would count as an edit.
      await page.run((q) => { const e = document.querySelector(q); e.focus(); e.select(); }, q);
      await call("POST", `${s}/element/${el}/value`, { text: `${text || "\ue017"}\ue004` });
      await sleep(80);
    },
    async type(q, text) { await call("POST", `${s}/element/${await page.css(q)}/value`, { text }); },
    async choose(q, option) {
      await page.run((q, option) => {
        const el = document.querySelector(q), o = [...el.options].find((o) => o.textContent === option || o.value === option);
        if (!o) throw new Error(`no option ${option} in ${[...el.options].map((o) => o.textContent)}`);
        el.value = o.value;
        el.dispatchEvent(new Event("change"));
      }, q, option);
      await sleep(80);
    },
    /** Chooses the kind of a binding, by its name in the list. */
    async kind(binding, name) {
      await page.click(`css:.choose[data-key='${binding}/kind']`);
      const el = await find("xpath", `//*[@data-for="${binding}/kind"]/*[b=${lit(name)}]`);
      await call("POST", `${s}/element/${el}/click`, {});
      await sleep(80);
    },
    run: (f, ...args) => call("POST", `${s}/execute/sync`, { script: `return (${f}).apply(null, arguments)`, args }),
    text: () => page.run(() => document.body.innerText),
    async until(what, test, wait = 8000) {
      for (const end = Date.now() + wait; ;) {
        if (await test()) return true;
        if (Date.now() > end) return false;
        await sleep(100);
      }
    },
    sees: (t, wait) => page.until(t, async () => (await page.text()).includes(t), wait),
    /** Closes the main window as a person would, and waits for the program to end. */
    async quit(title) {
      const pids = [driver.pid, ...tree(driver.pid).map((t) => t.pid)].slice(1);
      x("windowactivate", await windowNamed(title));
      await sleep(300);
      x("key", "alt+F4");
      const ended = await gone(pids);
      await Promise.race([call("DELETE", s).catch(() => {}), sleep(1000)]);
      driver.kill();
      return ended;
    },
  };
  return page;
}

/** A data folder for a manager whose apps open in windows of their own. */
export function ownWindows(data) {
  mkdirSync(data, { recursive: true });
  writeFileSync(`${data}/settings.json`, '{ "place": "own" }');
  return { CELL_DATA: data };
}

const shots = process.env.SHOTS;
if (shots) mkdirSync(shots, { recursive: true });
/** A picture of the whole screen, when SHOTS names a folder. */
export function shot(name) { if (shots) execFileSync("import", ["-window", "root", `${shots}/${name}.png`]); }

export const x = (...args) => execFileSync("xdotool", args).toString().trim();
/** Types into a window as a person would, and presses Enter. */
export async function typeInto(window, text) {
  x("windowactivate", window);
  await sleep(300);
  x("type", "--delay", "15", text);
  x("key", "Return");
  await sleep(400);
}
export const windowNamed = async (name, wait = 8000) => {
  for (const end = Date.now() + wait; ;) {
    try { return x("search", "--onlyvisible", "--name", `^${name}$`).split("\n").at(-1); } catch { /* not there yet */ }
    if (Date.now() > end) return null;
    await sleep(100);
  }
};

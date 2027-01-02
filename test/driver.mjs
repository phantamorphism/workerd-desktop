// Drives Cell's page with real clicks and keys: in the window as built, through WebKitWebDriver, or in Chrome.
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { coreTree, gone, sleep, tree } from "./lib.mjs";

const ELEMENT = "element-6066-11e4-a52e-4f735466cecf";

/** The desktop window. */
export const launch = (binary, args = [], env = {}) =>
  drive("WebKitWebDriver", { TAURI_AUTOMATION: "true", TAURI_WEBVIEW_AUTOMATION: "true", ...env }, { "webkitgtk:browserOptions": { binary, args } });

/** A page in Chrome, with no screen. CHROME names the browser, when it isn't where chromedriver looks. */
export async function browse(url, more = []) {
  const args = ["--headless=new", "--no-sandbox", "--disable-dev-shm-usage", "--window-size=1080,760", ...more];
  const page = await drive(process.env.CHROMEDRIVER || "chromedriver", {}, { browserName: "chrome", "goog:chromeOptions": { args, ...(process.env.CHROME && { binary: process.env.CHROME }) } });
  await page.go(url);
  return page;
}

async function drive(program, env, capabilities) {
  const port = 20000 + Math.floor(Math.random() * 10000), at = `http://127.0.0.1:${port}`;
  const driver = spawn(program, [`--port=${port}`], { env: { ...process.env, ...env }, stdio: ["ignore", "ignore", process.env.VERBOSE ? "inherit" : "ignore"] });
  const call = async (method, path, body) => {
    const r = await fetch(at + path, { method, body: body && JSON.stringify(body), headers: { "content-type": "application/json" } });
    const { value } = await r.json();
    if (value?.error) throw new Error(`${value.error}: ${value.message}`);
    return value;
  };
  for (let i = 0; ; i++) {
    try { await fetch(at + "/status"); break; } catch (e) { if (i > 50) throw e; await sleep(100); }
  }
  const { sessionId } = await call("POST", "/session", { capabilities: { alwaysMatch: capabilities } });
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
    button: (t, wait) => find("xpath", `(//button | //label[input])[normalize-space()=${lit(t)} or @aria-label=${lit(t)}]`, wait),
    async click(what) {
      for (let i = 0; ; i++) {
        const el = await (what.startsWith("css:") ? page.css(what.slice(4)) : page.button(what));
        // The page may be drawn again between finding and clicking.
        try {
          // WebKit takes one that's half outside the window for one in sight, and clicks at its middle.
          await page.run((e) => e.scrollIntoView({ block: "nearest" }), { [ELEMENT]: el });
          return await call("POST", `${s}/element/${el}/click`, {});
        } catch (e) { if (i > 5) throw new Error(`can't click ${what}: ${e.message}`); await sleep(100); }
      }
    },
    /** Opens the settings of the app that shows, at one of the tabs there. */
    async tab(name) {
      if (await page.run(() => !document.querySelector("#head"))) await page.click("css:[data-setup]");
      if (!name) return;
      await page.click(`css:[data-tab=${name}]`);
      await page.css(`[data-part=${name}]`);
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
      const list = `.choices:popover-open[data-for="${binding}/kind"]`;
      await page.css(list);
      // WebKit's driver doesn't scroll in a list that lies over the page.
      await page.run((list, name) => [...document.querySelectorAll(`${list} button`)].find((b) => b.querySelector("b").textContent === name).scrollIntoView({ block: "nearest" }), list, name);
      const el = await find("xpath", `//*[@data-for="${binding}/kind"]//button[.//b=${lit(name)}]`);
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
    go: (url) => call("POST", `${s}/url`, { url }),
    url: () => call("GET", `${s}/url`),
    tabs: () => call("GET", `${s}/window/handles`),
    to: (handle) => call("POST", `${s}/window`, { handle }),
    /** Goes into the app's frame that shows, and back out. */
    async inside(f) {
      await call("POST", `${s}/frame`, { id: { [ELEMENT]: await page.css("#frames iframe:not(.away)") } });
      try { return await f(); } finally { await call("POST", `${s}/frame`, { id: null }); }
    },
    async picture(name) { if (shots) writeFileSync(`${shots}/${name}.png`, Buffer.from(await call("GET", `${s}/screenshot`), "base64")); },
    async leave() { await call("DELETE", s).catch(() => {}); driver.kill(); },
    /** Closes the main window as a person would, and waits for the program to end. The core goes on. */
    async close(title) {
      // The window that started the core is its parent.
      const core = coreTree(env.CELL_DATA).map((t) => t.pid), pids = tree(driver.pid).map((t) => t.pid).filter((pid) => !core.includes(pid));
      x("windowactivate", await windowNamed(title));
      await sleep(300);
      x("key", "alt+F4");
      const ended = await gone(pids);
      await Promise.race([call("DELETE", s).catch(() => {}), sleep(1000)]);
      driver.kill();
      return ended;
    },
    /** Closes the window, and then stops the core. */
    async quit(title) {
      const all = coreTree(env.CELL_DATA).map((t) => t.pid), closed = await page.close(title);
      stopCore(env.CELL_DATA);
      return closed && await gone(all);
    },
  };
  return page;
}

export const stopCore = (data) => execFileSync("target/debug/cell-core", ["stop"], { env: { ...process.env, CELL_DATA: data } }).toString();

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

import { DurableObject } from "cloudflare:workers";
import type { Dialogs, MenuItem, Menus, Notifications, PressHandler } from "@phantamorphism/cell";
import palette from "@phantamorphism/palette/palette.css";
import page from "./page.html";

interface Env {
  TIMERS: DurableObjectNamespace<Timer>;
  NOTIFICATIONS: Notifications;
  DIALOGS: Dialogs;
  MENUS: Menus;
}
type Done = { at: number; minutes: number };

const MINUTE = 60_000;
const CSV = [{ name: "Table", extensions: ["csv"] }];

/** The one timer. It's an object of its own, so that it goes on when no page is open. */
export class Timer extends DurableObject<Env> {
  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    ctx.storage.sql.exec("CREATE TABLE IF NOT EXISTS done (at INTEGER PRIMARY KEY, minutes INTEGER NOT NULL)");
  }
  #now() {
    return this.ctx.storage.kv.get<{ ends: number; minutes: number }>("now") ?? null;
  }
  state() {
    return { now: this.#now(), done: this.ctx.storage.sql.exec<Done>("SELECT at, minutes FROM done ORDER BY at DESC LIMIT 100").toArray() };
  }
  async start(minutes: number) {
    this.ctx.storage.kv.put("now", { ends: Date.now() + minutes * MINUTE, minutes });
    await this.env.NOTIFICATIONS.remove("done");
    await this.#go();
  }
  async stop() {
    this.ctx.storage.kv.delete("now");
    await this.ctx.storage.deleteAlarm();
    await this.#show(null);
  }
  /** Comes back when a minute is over, or the whole time. */
  async #go() {
    const now = this.#now();
    if (!now) return;
    const left = now.ends - Date.now();
    await this.ctx.storage.setAlarm(now.ends - Math.max(0, Math.ceil(left / MINUTE) - 1) * MINUTE);
    await this.#show(Math.ceil(left / MINUTE));
  }
  async alarm() {
    const now = this.#now();
    if (!now || now.ends - Date.now() > 500) return this.#go();
    this.ctx.storage.kv.delete("now");
    this.ctx.storage.sql.exec("INSERT OR IGNORE INTO done VALUES (?, ?)", now.ends, now.minutes);
    await this.#show(null);
    await this.env.NOTIFICATIONS.show({
      id: "done", title: "Time's up", body: now.minutes === 1 ? "1 minute is over." : `${now.minutes} minutes are over.`,
      buttons: [{ id: "5", label: "5 more minutes" }, { id: "25", label: "Start 25" }],
    });
  }
  /** What's left goes beside the icon, and Stop can be chosen only while there's something to stop. */
  async #show(left: number | null) {
    const stop: MenuItem = { id: "stop", label: "Stop", enabled: left !== null };
    const start: MenuItem[] = [{ id: "25", label: "Start 25 minutes", key: "CmdOrCtrl+Shift+1" }, { id: "5", label: "Start 5 minutes", key: "CmdOrCtrl+Shift+2" }];
    await this.env.MENUS.setMenu([{ label: "Timer", items: [...start, stop, "-", { id: "save", label: "Save the list", key: "CmdOrCtrl+Shift+S" }] }]);
    await this.env.MENUS.setTray({ icon: "tray.png", title: left === null ? "" : `${left} min`, items: [...start, stop] });
  }
  csv() {
    return ["ended,minutes", ...this.state().done.map((d) => `${new Date(d.at).toISOString()},${d.minutes}`)].join("\n") + "\n";
  }
}

const timer = (env: Env) => env.TIMERS.get(env.TIMERS.idFromName("one"));

/** Asks where to save the list, and says under which name. */
async function save(env: Env) {
  const file = await env.DIALOGS.save({ title: "Save the list of timers", name: "Timers.csv", types: CSV });
  await file?.write(await timer(env).csv());
  return file?.name ?? null;
}

export default {
  async fetch(req, env) {
    const { pathname } = new URL(req.url);
    if (req.method === "POST") {
      if (pathname === "/start") {
        const minutes = Number(await req.text());
        if (!Number.isInteger(minutes) || minutes < 1 || minutes > 600) return new Response("give whole minutes, from 1 to 600", { status: 400 });
        await timer(env).start(minutes);
      } else if (pathname === "/stop") await timer(env).stop();
      // In a browser there's no dialog, and the page downloads the list.
      else if (pathname === "/save") return Response.json((await env.DIALOGS.available()) ? { saved: await save(env) } : { download: "/Timers.csv" });
      else return new Response("not found", { status: 404 });
      return new Response(null, { status: 204 });
    }
    switch (pathname) {
      case "/": return new Response(page, { headers: { "content-type": "text/html; charset=utf-8" } });
      case "/palette.css": return new Response(palette, { headers: { "content-type": "text/css; charset=utf-8" } });
      case "/state": return Response.json(await timer(env).state());
      case "/Timers.csv": return new Response(await timer(env).csv(), { headers: { "content-type": "text/csv; charset=utf-8", "content-disposition": "attachment" } });
    }
    return new Response("not found", { status: 404 });
  },

  // The notification's buttons, the menu and the icon all say the same things: minutes to start, stop, or save.
  async pressed(press, env) {
    const what = press.on === "notification" ? press.button : press.id;
    if (what === "stop") await timer(env).stop();
    else if (what === "save") await save(env);
    else if (what) await timer(env).start(Number(what));
  },
} satisfies ExportedHandler<Env> & PressHandler<Env>;

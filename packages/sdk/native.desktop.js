// What a notifications binding and a menus binding are on the desktop. The host builds this into every app that asks for
// one of them.
import { WorkerEntrypoint } from "cloudflare:workers";

async function ask(host, kind, what) {
  const res = await host.fetch(`http://host/${kind}`, { method: "POST", body: JSON.stringify(what) });
  if (!res.ok) throw new Error(await res.text());
  return res.json();
}

export class Notifications extends WorkerEntrypoint {
  show(note) { return ask(this.env.HOST, "notifications", { op: "show", note }); }
  remove(id) { return ask(this.env.HOST, "notifications", { op: "remove", id }); }
}

export class Menus extends WorkerEntrypoint {
  setMenu(menu) { return ask(this.env.HOST, "menus", { op: "setMenu", menu: menu ?? null }); }
  setTray(tray) { return ask(this.env.HOST, "menus", { op: "setTray", tray: tray ?? null }); }
}

export default { fetch: () => new Response(null, { status: 404 }) };

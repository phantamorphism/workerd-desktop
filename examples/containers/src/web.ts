import { DurableObject } from "cloudflare:workers";
import page from "./page.html";

interface Env { BOXES: DurableObjectNamespace<Box> }

const IDLE = 5 * 60_000;

/** One box: a Durable Object and the container that belongs to it. */
export class Box extends DurableObject<Env> {
  #box = this.ctx.container!;

  async #start() {
    if (!this.#box.running) {
      const id = await this.ctx.storage.get<string>("snapshot");
      const how = { enableInternet: false, instance: "lite" as const };
      this.#box.start(id ? { ...how, containerSnapshot: { id } } : { ...how, image: this.#box.images.base });
    }
    await this.#box.setInactivityTimeout(IDLE);
    for (let i = 0; ; i++) {
      try { return await (await this.#box.getTcpPort(8080).fetch("http://box/")).json<{ system: string; files: string[] }>(); }
      catch (e) { if (i === 100) throw e; await scheduler.wait(100); }
    }
  }
  look() { return this.#start(); }
  async run(command: string) {
    await this.#start();
    const process = await this.#box.exec(["sh", "-c", command], { cwd: "/work", stderr: "combined" });
    const { stdout, exitCode } = await process.output();
    return { text: new TextDecoder().decode(stdout), exitCode };
  }
  /** A container's files go when it stops, on Cloudflare too. A snapshot keeps them for the next start. */
  async keep() {
    await this.#start();
    const { id, size } = await this.#box.snapshotContainer();
    await this.ctx.storage.put("snapshot", id);
    return { size };
  }
  async stop() { if (this.#box.running) await this.#box.destroy(); return { running: this.#box.running }; }
}

export default {
  async fetch(req: Request, env: Env) {
    const [, api, name, what] = new URL(req.url).pathname.split("/");
    if (api !== "box") return new Response(page, { headers: { "content-type": "text/html; charset=utf-8" } });
    const box = env.BOXES.getByName(name);
    try {
      if (what === "run") return Response.json(await box.run(await req.text()));
      if (what === "keep") return Response.json(await box.keep());
      if (what === "stop") return Response.json(await box.stop());
      return Response.json(await box.look());
    } catch (e) {
      return Response.json({ error: String(e) }, { status: 500 });
    }
  },
};

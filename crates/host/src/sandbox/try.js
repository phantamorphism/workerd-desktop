// What apps do, in one worker: it answers, keeps something on the disk, has files, and calls a program over a Unix socket.
import { DurableObject } from "cloudflare:workers";

export class Kept extends DurableObject {
  async add() {
    const n = ((await this.ctx.storage.get("n")) ?? 0) + 1;
    await this.ctx.storage.put("n", n);
    await this.ctx.storage.sync();
    return n;
  }
}

export default {
  async fetch(_, env) {
    const n = await env.KEPT.get(env.KEPT.idFromName("a")).add();
    const page = await (await env.FILES.fetch("http://files/page.txt")).text();
    return new Response(`${n} ${page} ${await (await env.NEAR.fetch("http://near/")).text()}`);
  },
};

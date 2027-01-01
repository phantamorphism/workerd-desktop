// Notes each call of scheduled(). What the next ones should do is up to the test.
import { DurableObject } from "cloudflare:workers";

export class Runs extends DurableObject {
  all() { return this.ctx.storage.kv.get("all") ?? []; }
  plan() { return this.ctx.storage.kv.get("plan") ?? ""; }
  add(run) { this.ctx.storage.kv.put("all", [...this.all(), run]); return this.plan(); }
  set(plan) { this.ctx.storage.kv.put("plan", plan); this.ctx.storage.kv.put("all", []); }
}
const runs = (env) => env.RUNS.getByName("all");

export default {
  async fetch(req, env) {
    if (req.method === "POST") { await runs(env).set(await req.json()); return Response.json(true); }
    return Response.json(await runs(env).all());
  },
  async scheduled(controller, env, ctx) {
    const plan = await runs(env).add({ cron: controller.cron, time: controller.scheduledTime });
    if (plan === "slow") await scheduler.wait(1500);
    if (plan === "stop") controller.noRetry();
    if (plan === "throw" || plan === "stop") throw new Error("as the test asked");
    ctx.waitUntil(scheduler.wait(10));
  },
};

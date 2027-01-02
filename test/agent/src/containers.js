// The classes of both workers, with Cloudflare's own library.
import { Container, ContainerProxy } from "@cloudflare/containers";

export { ContainerProxy };

class Base extends Container {
  defaultPort = 8080;
  sleepAfter = "30m";
  async ask(what, given, port = 8080) {
    const r = await this.containerFetch(`http://agent/${what}`, { method: "POST", body: given === undefined ? undefined : JSON.stringify(given) }, port);
    return r.headers.get("content-type") === "application/json" ? r.json() : { failed: `${r.status} ${await r.text()}` };
  }
}

/** An image that isn't this app's. */
const foreign = async (c) => { c.start({ image: "node:22-alpine", entrypoint: ["sleep", "60"] }); await c.monitor(); };

/** It reaches nothing but what its worker answers. */
export class Agent extends Base {
  enableInternet = false;
  interceptHttps = true;
  foreign() { return foreign(this.ctx.container); }
  async heard(url) { await this.ctx.storage.put("heard", url); }
  async told() { return await this.ctx.storage.get("heard") ?? null; }
}
// Set from outside, since the library keeps these by way of a setter.
Agent.outboundByHost = {
  // The container has a stand-in for the key, and here the real one would go in its place.
  "models.internal": (req) => Response.json({ url: req.url, key: req.headers.get("authorization")?.replace("stand-in", "real") }),
  "notes.internal": async (req, env) => { await env.Agent.getByName("notes").heard(req.url); return new Response("ok"); },
};
export class Online extends Base { enableInternet = true; }
export class Mounts extends Base { enableInternet = false; }
export class Near extends Base { enableInternet = true; }
/** Its worker reaches this computer, and it doesn't. */
export class Beside extends Base {
  enableInternet = true;
  async worker(url) { return (await fetch(url)).text(); }
}

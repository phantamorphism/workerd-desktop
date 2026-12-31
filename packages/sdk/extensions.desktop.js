// What an extensions binding is on the desktop. The host builds it into every app that asks for one.
import { WorkerEntrypoint } from "cloudflare:workers";

export class Extensions extends WorkerEntrypoint {
  async list() {
    const res = await this.env.HOST.fetch(`http://host/extensions/${this.env.POINT}`);
    if (!res.ok) throw new Error(await res.text());
    return res.json();
  }
  call(key, input, init) {
    const req = new Request(input, init), url = new URL(req.url);
    return this.env.HOST.fetch(new Request(`http://host/extensions/${this.env.POINT}/${encodeURIComponent(key)}${url.pathname}${url.search}`, req));
  }
}

export default { fetch: () => new Response(null, { status: 404 }) };

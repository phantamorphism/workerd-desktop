// What a windows binding is on the desktop. The host builds it into every app that asks for one.
import { WorkerEntrypoint } from "cloudflare:workers";

export class Windows extends WorkerEntrypoint {
  async #call(op, args) {
    const res = await this.env.HOST.fetch("http://host/windows", { method: "POST", body: JSON.stringify({ op, ...args }) });
    if (!res.ok) throw new Error(await res.text());
    return res.json();
  }
  open(name, { path, title, width, height } = {}) { return this.#call("open", { name, path, title, width, height }); }
  close(name) { return this.#call("close", { name }); }
  focus(name) { return this.#call("focus", { name }); }
  setTitle(name, title) { return this.#call("setTitle", { name, title }); }
  list() { return this.#call("list", {}); }
}

export default { fetch: () => new Response(null, { status: 404 }) };

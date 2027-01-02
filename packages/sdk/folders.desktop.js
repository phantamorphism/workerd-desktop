// What a binding to a folder is on the desktop. It runs in the worker that has the binding, and only the host is behind
// it, which looks at each call for itself: which folder someone chose, and that nothing outside of it is meant.
import { send } from "cell:whole";

async function asked(response) {
  const r = await response;
  if (r.ok) return r.json();
  throw new Error(await r.text());
}

class Folder {
  #host; #name;
  constructor(host, name) { [this.#host, this.#name] = [host, name]; }
  #at(call, { path = "", ...more } = {}) { return `http://host/folders/${this.#name}/${call}?${new URLSearchParams({ path, ...more })}`; }

  info() { return asked(this.#host.fetch(this.#at("info"))); }
  list(path = "", { limit, cursor } = {}) { return asked(this.#host.fetch(this.#at("list", { path, ...(limit && { limit }), ...(cursor && { cursor }) }))); }
  stat(path) { return asked(this.#host.fetch(this.#at("stat", { path }))); }
  async read(path, { range } = {}) {
    const part = range instanceof Headers ? range.get("range") : range;
    const r = await this.#host.fetch(this.#at("file", { path }), { headers: part ? { range: part } : {} });
    if (r.ok || r.status === 416) return r;
    const why = await r.text();
    if (r.status === 404) return null;
    throw new Error(why);
  }
  write(path, body) { return asked(send(this.#host, this.#at("file", { path }), body)); }
  delete(path) { return asked(this.#host.fetch(this.#at("file", { path }), { method: "DELETE" })); }
}

export default (env) => new Folder(env.host, env.name);

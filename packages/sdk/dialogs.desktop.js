// What a dialogs binding is on the desktop. It runs in the worker that has the binding, and only the host is behind it.
// The host keeps where a picked file is, and looks at each call for itself.
import { send } from "cell:whole";

async function asked(response) {
  const r = await response;
  if (r.ok) return r.json();
  throw new Error(await r.text());
}

class PickedFile {
  #host;
  constructor(host, { id, name }) { [this.#host, this.id, this.name] = [host, id, name]; }
  #at(call) { return `http://host/dialogs/${encodeURIComponent(this.id)}/${call}`; }

  stat() { return asked(this.#host.fetch(this.#at("stat"))); }
  async read({ range } = {}) {
    const part = range instanceof Headers ? range.get("range") : range;
    const r = await this.#host.fetch(this.#at("file"), { headers: part ? { range: part } : {} });
    if (r.ok || r.status === 416) return r;
    const why = await r.text();
    if (r.status === 404) return null;
    throw new Error(why);
  }
  write(body) { return asked(send(this.#host, this.#at("file"), body)); }
}

class Dialogs {
  #host;
  constructor(host) { this.#host = host; }
  #ask(what) { return asked(this.#host.fetch("http://host/dialogs", { method: "POST", body: JSON.stringify(what) })); }

  available() { return this.#ask({ op: "available" }); }
  async open({ title, types, multiple } = {}) {
    return (await this.#ask({ op: "ask", title, types, multiple })).map((file) => new PickedFile(this.#host, file));
  }
  async save({ title, name, types } = {}) {
    const [file] = await this.#ask({ op: "ask", save: true, title, name, types });
    return file ? new PickedFile(this.#host, file) : null;
  }
  /** The same file again in another request, by its id. */
  get({ id, name }) { return new PickedFile(this.#host, { id, name }); }
}

export default (env) => new Dialogs(env.host);

// What a binding to a folder is on the desktop. It runs in the worker that has the binding, and only the host is behind
// it, which looks at each call for itself: which folder someone chose, and that nothing outside of it is meant.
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
  /**
   * A stream that breaks off looks to the host like one that's over. So what comes last here is a word that only this
   * call knows, and without it the host leaves the file as it was.
   */
  async write(path, body) {
    const end = crypto.randomUUID(), from = new Response(body ?? "").body?.getReader(), { readable, writable } = new IdentityTransformStream(), to = writable.getWriter();
    let broke = null;
    const next = () => from.read().catch((e) => { broke = e; throw e; });
    (async () => {
      for (let part; from && !(part = await next()).done;) await to.write(part.value);
      await to.write(new TextEncoder().encode(end));
      await to.close();
    })().catch((e) => to.abort(e)).catch(() => {});
    try {
      return await asked(this.#host.fetch(this.#at("file", { path }), { method: "PUT", body: readable, headers: { "cell-end": end } }));
    } catch (e) { throw broke ?? e; } finally { from?.cancel().catch(() => {}); }
  }
  delete(path) { return asked(this.#host.fetch(this.#at("file", { path }), { method: "DELETE" })); }
}

export default (env) => new Folder(env.host, env.name);

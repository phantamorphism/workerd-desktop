// What a binding to a job is on the desktop. It runs in the worker that has the binding, and only the host is behind
// it. The calls are those of a Cloudflare Workflow, with files.
import { send } from "cell:whole";

const at = (...parts) => `http://host/jobs/${parts.map(encodeURIComponent).join("/")}`;

async function asked(response) {
  const r = await response;
  if (!r.ok) throw new Error(await r.text());
  return r.json();
}

class Run {
  #host; #job;
  constructor(host, job, id) { [this.#host, this.#job, this.id] = [host, job, id]; }
  #ask(what, method = "GET") { return asked(this.#host.fetch(at(this.#job, this.id, ...what), { method })); }

  status() { return this.#ask(["status"]); }
  wait() { return this.#ask(["wait"]); }
  async terminate() { await this.#ask(["terminate"], "POST"); }
  async restart() { await this.#ask(["go"], "POST"); }
  async delete() { await this.#ask(["delete"], "POST"); }
  files() { return this.#ask(["files"]); }
  async file(name) {
    const r = await this.#host.fetch(at(this.#job, this.id, "files", name));
    if (r.ok) return r;
    if (r.status === 404) { await r.body?.cancel(); return null; }
    throw new Error(await r.text());
  }
}

class Job {
  #host; #name;
  constructor(host, name) { [this.#host, this.#name] = [host, name]; }

  async create({ id, params, args = [], files = {} } = {}) {
    const query = new URLSearchParams({ args: JSON.stringify(args.map(String)), ...(id !== undefined && { id }) });
    const run = new Run(this.#host, this.#name, await asked(this.#host.fetch(`${at(this.#name, "create")}?${query}`, { method: "POST", body: JSON.stringify(params ?? null) })));
    try {
      for (const [name, body] of Object.entries(files)) await asked(send(this.#host, at(this.#name, run.id, "files", name), body));
    } catch (e) {
      // Without all of its files there's nothing to run.
      await run.terminate().then(() => run.delete()).catch(() => {});
      throw e;
    }
    await asked(this.#host.fetch(at(this.#name, run.id, "go"), { method: "POST" }));
    return run;
  }

  async get(id) {
    const run = new Run(this.#host, this.#name, id);
    await run.status();
    return run;
  }
}

export default (env) => new Job(env.host, env.name);

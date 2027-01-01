// What bindings to windows, extensions, jobs, folders and busy are on Cloudflare, where an app has none of them.
import { RpcTarget, WorkerEntrypoint } from "cloudflare:workers";

export class Windows extends WorkerEntrypoint {
  open() { return false; }
  close() { return false; }
  focus() { return false; }
  setTitle() { return false; }
  list() { return []; }
}

export class Extensions extends WorkerEntrypoint {
  list() { return []; }
  call() { return new Response("there are no extensions here", { status: 503 }); }
}

/** Nobody asks there before an app stops, so this only takes what's said. */
class Work extends RpcTarget {
  say() {}
  end() {}
}

export class Busy extends WorkerEntrypoint {
  start() { return new Work(); }
  stopping() { return false; }
}

export class Job extends WorkerEntrypoint {
  create() { throw new Error("there are no jobs here: native programs don't run on Cloudflare"); }
  get() { return this.create(); }
}

export class Folder extends WorkerEntrypoint {
  info() { return null; }
  list() { throw new Error("no folder is chosen: there are none on Cloudflare"); }
  stat() { return this.list(); }
  read() { return this.list(); }
  write() { return this.list(); }
  delete() { return this.list(); }
}

export default { fetch: () => new Response(null, { status: 404 }) };

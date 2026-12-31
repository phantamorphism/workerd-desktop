// What the windows and extensions bindings are on Cloudflare, where an app has neither.
import { WorkerEntrypoint } from "cloudflare:workers";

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

export default { fetch: () => new Response(null, { status: 404 }) };

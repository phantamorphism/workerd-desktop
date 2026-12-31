// What an extensions binding is on Cloudflare, where an app is deployed without extensions.
import { WorkerEntrypoint } from "cloudflare:workers";

export class Extensions extends WorkerEntrypoint {
  list() { return []; }
  call() { return new Response("there are no extensions here", { status: 503 }); }
}

export default { fetch: () => new Response(null, { status: 404 }) };

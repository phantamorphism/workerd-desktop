// What a windows binding is on Cloudflare, where there are no windows.
import { WorkerEntrypoint } from "cloudflare:workers";

export class Windows extends WorkerEntrypoint {
  open() { return false; }
  close() { return false; }
  focus() { return false; }
  setTitle() { return false; }
  list() { return []; }
}

export default { fetch: () => new Response(null, { status: 404 }) };

// What a busy binding is on the desktop: what an app is in the middle of, for Cell to wait for before it stops the app.
import { RpcTarget, WorkerEntrypoint } from "cloudflare:workers";

const all = new Map();
let last = 0, stopping = false;
/** People read it in one line. Nothing in it can hide or turn round what's beside it. */
const line = (what) => String(what ?? "").replace(/[\p{C}\s]+/gu, " ").trim().slice(0, 200) || "Something";

/** One piece of work. It's over when whoever has this says so, or is gone: a request that ended, an object that fell over. */
class Work extends RpcTarget {
  #id;
  /** Until it's over. */
  over;
  #ends;
  constructor(what) {
    super();
    this.#id = ++last;
    this.over = new Promise((r) => { this.#ends = r; });
    all.set(this.#id, { what: line(what), since: Date.now() });
  }
  say(what) { const it = all.get(this.#id); if (it) it.what = line(what); }
  end() { all.delete(this.#id); this.#ends(); }
  [Symbol.dispose]() { this.end(); }
}

export class Busy extends WorkerEntrypoint {
  start(what) {
    if (stopping) return null;
    const work = new Work(what);
    // Without this, the call's own end comes before its work hears that whoever had it is gone.
    this.ctx.waitUntil(work.over);
    return work;
  }
  stopping() { return stopping; }
}

/** The host asks, and says whether it's waiting to stop the app. */
export default {
  fetch(req) {
    stopping = new URL(req.url).searchParams.get("stopping") === "yes";
    return Response.json([...all.values()]);
  },
};

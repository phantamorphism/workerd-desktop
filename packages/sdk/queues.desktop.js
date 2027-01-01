// Queues and topics on the desktop, kept on disk. The host builds this into every app that has one. What a
// worker sees is workerd's own queue binding, which speaks HTTP to this, and its queue() handler.
//
// A queue is one Durable Object. Each message is a row, and a batch that's out with the consumer has a lease on
// its rows. A topic is another object: a list of what was sent, each with a number, kept for some days. A queue
// that names a topic takes in what's new there and notes how far it got, so each has its own place.
//
// Nothing here sets an alarm. The objects stay in memory while the app runs, timers say when something is due, and
// the host wakes every queue when the app starts and after the computer slept.
import { DurableObject } from "cloudflare:workers";

// As on Cloudflare.
const MESSAGE = 128_000, BATCH = 256_000, MESSAGES = 100, LONGEST_DELAY = 86_400, PATIENCE = 15 * 60_000;
/** How many batches are out at once when app.json doesn't say. */
const AT_ONCE = 10;
/** A queue that nobody empties has to stop somewhere. */
const FULL = 1024 ** 3;
/** How many events a queue takes in ahead of its consumer. */
const AHEAD = 500;
const DAY = 86_400_000;
const FORMATS = ["v8", "text", "json", "bytes"];

const json = (value, status = 200) => Response.json(value, { status });
const plural = (n, what) => `${n} ${what}${n === 1 ? "" : "s"}`;
const bytes = (text) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
const text = (bytes) => { let s = ""; for (const b of new Uint8Array(bytes)) s += String.fromCharCode(b); return btoa(s); };
/** What app.json says about a queue that it lists, or that only takes what others gave up on. */
const settings = (env, queue) => env.QUEUES[queue] ?? {};
const queue = (env, name) => env.QUEUE.getByName(name);

/** The messages that a binding sends, or what's wrong with them. */
async function sent(req, path) {
  const delay = Number(req.headers.get("x-msg-delay-secs") ?? 0), body = await req.arrayBuffer();
  const all = path === "/message" ? [{ format: req.headers.get("x-msg-fmt") ?? "v8", body, delay }]
    : JSON.parse(new TextDecoder().decode(body)).messages.map((m) => ({ format: m.contentType ?? "v8", body: bytes(m.body).buffer, delay: m.delaySecs ?? delay }));
  const size = all.reduce((n, m) => n + m.body.byteLength, 0), largest = Math.max(0, ...all.map((m) => m.body.byteLength));
  const wrong = all.length > MESSAGES ? `${all.length} messages in one batch, and ${MESSAGES} is the most`
    : largest > MESSAGE ? `a message of ${largest} bytes, and ${MESSAGE} is the most`
      : size > BATCH ? `a batch of ${size} bytes, and ${BATCH} is the most`
        : all.some((m) => !(m.delay >= 0 && m.delay <= LONGEST_DELAY)) ? `a delay that isn't from 0 to ${LONGEST_DELAY} seconds`
          : all.some((m) => !FORMATS.includes(m.format)) ? "a content type that isn't v8, text, json or bytes" : null;
  return { all, wrong };
}

export default {
  async fetch(req, env, ctx) {
    const url = new URL(req.url), path = url.pathname, { queue: name, topic, shared } = ctx.props ?? {};
    // From a binding in one of the app's workers.
    if (name !== undefined || topic !== undefined) {
      const to = name !== undefined ? queue(env, name) : env.TOPIC.getByName(topic);
      if (path === "/metrics") return json(await to.metrics());
      const { all, wrong } = await sent(req, path);
      if (wrong) return new Response(wrong, { status: 413 });
      const { full, metrics } = await to.put(all, name ?? topic);
      return full ? new Response(full, { status: 429 }) : json({ metadata: { metrics } });
    }
    // From another app that a topic is shared with. The host has checked that.
    if (shared !== undefined) {
      const { rows, ...rest } = await env.TOPIC.getByName(shared).read(Number(url.searchParams.get("after") ?? -1), shared);
      return json({ ...rest, rows: rows.map((r) => ({ ...r, body: text(r.body) })) });
    }
    // From the host.
    const names = Object.keys(env.QUEUES), at = url.searchParams.get("queue");
    switch (path) {
      case "/wake": {
        const from = url.searchParams.get("topic");
        await Promise.all(names.filter((n) => from === null || settings(env, n).topic === from).map((n) => queue(env, n).wake(n)));
        return json(null);
      }
      case "/state": return json({
        queues: Object.fromEntries(await Promise.all(names.map(async (n) => [n, await queue(env, n).state(n)]))),
        topics: Object.fromEntries(await Promise.all(Object.keys(env.TOPICS).map(async (n) => [n, await env.TOPIC.getByName(n).state(n)]))),
      });
      case "/send": return json(await queue(env, at).put([{ format: "json", body: await req.arrayBuffer(), delay: 0 }], at));
      case "/back": return json(await queue(env, at).back(at));
      case "/empty": return json(await queue(env, at).empty());
    }
    return new Response(null, { status: 404 });
  },
};

export class Queue extends DurableObject {
  #sql;
  #name;
  #count = 0;
  #bytes = 0;
  /** The batches that are out, by the number of their lease. */
  #out = new Set();
  #lease = 0;
  #timer;
  #rested = () => {};
  /** Whether its topic may have something that isn't here yet, and whether that's on its way. */
  #news = false;
  #taking = false;
  #burying = false;

  constructor(ctx, env) {
    super(ctx, env);
    this.#sql = ctx.storage.sql;
    this.#sql.exec(`CREATE TABLE IF NOT EXISTS messages (
        seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL, format INTEGER NOT NULL, body BLOB NOT NULL, size INTEGER NOT NULL,
        sent INTEGER NOT NULL, due INTEGER NOT NULL, attempts INTEGER NOT NULL DEFAULT 0, lease INTEGER, dead INTEGER NOT NULL DEFAULT 0, origin TEXT);
      CREATE INDEX IF NOT EXISTS waiting ON messages (due, seq) WHERE lease IS NULL AND dead = 0;
      CREATE INDEX IF NOT EXISTS leased ON messages (lease) WHERE lease IS NOT NULL;
      CREATE INDEX IF NOT EXISTS spent ON messages (seq) WHERE dead = 1;`);
    const { n, b } = this.#sql.exec("SELECT count(*) AS n, coalesce(sum(size), 0) AS b FROM messages").one();
    [this.#count, this.#bytes] = [n, b];
  }

  get #set() { return settings(this.env, this.#name); }

  /** Takes in messages. Each is on disk by the time that this answers. */
  put(all, name) {
    this.#name = name;
    if (this.#bytes >= FULL) return { full: `the queue ${name} is full, with ${plural(this.#count, "message")}` };
    const now = Date.now();
    for (const m of all) this.#insert({ ...m, sent: m.sent ?? now, due: now + (m.delay ?? 0) * 1000 });
    this.#pump();
    return { metrics: this.metrics() };
  }

  #insert({ id = crypto.randomUUID().replaceAll("-", ""), format, body, sent, due, origin = null }) {
    this.#sql.exec("INSERT INTO messages (id, format, body, size, sent, due, origin) VALUES (?, ?, ?, ?, ?, ?, ?)", id, FORMATS.indexOf(format), body, body.byteLength, sent, due, origin);
    this.#count++;
    this.#bytes += body.byteLength;
  }

  #delete(where, ...args) {
    for (const { size } of this.#sql.exec(`DELETE FROM messages WHERE ${where} RETURNING size`, ...args)) {
      this.#count--;
      this.#bytes -= size;
    }
  }

  metrics() {
    const [first] = this.#sql.exec("SELECT min(sent) AS t FROM messages").toArray();
    return { backlogCount: this.#count, backlogBytes: this.#bytes, oldestMessageTimestamp: first.t ?? 0 };
  }

  state(name) {
    this.#name = name;
    const { retrying, later } = this.#sql.exec("SELECT coalesce(sum(attempts > 0), 0) AS retrying, coalesce(sum(attempts = 0 AND due > ?), 0) AS later FROM messages WHERE lease IS NULL AND dead = 0", Date.now()).one();
    const { out } = this.#sql.exec("SELECT count(*) AS out FROM messages WHERE lease IS NOT NULL").one(), { back } = this.#sql.exec("SELECT count(origin) AS back FROM messages").one();
    const kept = (key) => this.ctx.storage.kv.get(key) ?? null;
    return { count: this.#count, bytes: this.#bytes, oldest: this.metrics().oldestMessageTimestamp || null, out, retrying, later, back, delivered: kept("delivered"), failed: kept("failed"), place: kept("place") };
  }

  /** The app starts, the computer is awake again, or there's something new in the topic. */
  wake(name) {
    this.#name = name;
    this.#news = this.#set.topic !== undefined;
    this.#pump();
  }

  /** Gives messages that were given up on back to the queues that they came from. */
  async back(name) {
    this.#name = name;
    let n = 0;
    for (const { origin } of this.#sql.exec("SELECT DISTINCT origin FROM messages WHERE origin IS NOT NULL").toArray()) {
      const rows = this.#sql.exec("SELECT seq, id, format, body, sent FROM messages WHERE origin = ? AND lease IS NULL", origin).toArray();
      await queue(this.env, origin).put(rows.map((r) => ({ ...r, format: FORMATS[r.format] })), origin);
      for (const { seq } of rows) this.#delete("seq = ?", seq);
      n += rows.length;
    }
    return n;
  }

  empty() {
    const before = this.#count;
    this.#delete("lease IS NULL");
    return before - this.#count;
  }

  /** Starts every batch that's due, and sets a timer for the next. */
  #pump() {
    const set = this.#set;
    // What the last run of the app had out came to nothing.
    if (this.#out.size === 0) this.#failed("lease IS NOT NULL", [], Date.now());
    if (this.#news) this.#take();
    if (!set.consumer) return;
    this.#bury();
    clearTimeout(this.#timer);
    this.#rested();
    const most = set.maxConcurrency ?? AT_ONCE, size = set.maxBatchSize ?? 10, wait = (set.maxBatchTimeout ?? 5) * 1000;
    while (this.#out.size < most) {
      const now = Date.now();
      const ready = this.#sql.exec("SELECT seq, due, attempts FROM messages WHERE lease IS NULL AND dead = 0 AND due <= ? ORDER BY due, seq LIMIT ?", now, size).toArray();
      // A full batch goes at once, and so does one with a message that has waited already.
      if (ready.length === size || ready.some((m) => m.attempts > 0 || m.due + wait <= now)) { this.#start(ready.map((m) => m.seq)); continue; }
      const next = ready[0] ? ready[0].due + wait : this.#sql.exec("SELECT min(CASE WHEN attempts > 0 THEN due ELSE due + ? END) AS t FROM messages WHERE lease IS NULL AND dead = 0", wait).one().t;
      // One that's tried again can be due before the batch is.
      const { retry } = this.#sql.exec("SELECT min(due) AS retry FROM messages WHERE lease IS NULL AND dead = 0 AND attempts > 0").one();
      const at = Math.min(next ?? Infinity, retry ?? Infinity);
      if (at < Infinity) this.#rest(Math.min(Math.max(0, at - now), DAY));
      break;
    }
  }

  /** Looks again after a while. */
  #rest(ms) {
    this.ctx.waitUntil(new Promise((done) => {
      this.#rested = done;
      this.#timer = setTimeout(() => this.#pump(), ms);
    }));
  }

  #start(seqs) {
    const lease = ++this.#lease, rows = seqs.map((seq) => this.#sql.exec("UPDATE messages SET lease = ? WHERE seq = ? RETURNING seq, id, format, body, sent, attempts", lease, seq).one());
    this.#out.add(lease);
    this.ctx.waitUntil(this.#deliver(rows).catch((e) => {
      // Not the worker's fault, but the messages have to go somewhere.
      console.error(`the queue ${this.#name}: ${e?.stack ?? e}`);
      this.#failed("lease = ?", [lease], Date.now() + 10_000);
    }).finally(() => {
      this.#out.delete(lease);
      this.#pump();
    }));
  }

  async #deliver(rows) {
    const decode = new TextDecoder(), set = this.#set;
    const messages = rows.map((m) => {
      const out = { id: m.id, timestamp: new Date(m.sent), attempts: m.attempts + 1 };
      switch (FORMATS[m.format]) {
        case "v8": return { ...out, serializedBody: new Uint8Array(m.body) };
        case "text": return { ...out, body: decode.decode(m.body) };
        case "json": return { ...out, body: JSON.parse(decode.decode(m.body)) };
        default: return { ...out, body: m.body };
      }
    });
    let said, late;
    try {
      const patience = new Promise((_, no) => { late = setTimeout(() => no(new Error("it took longer than 15 minutes")), PATIENCE); });
      said = await Promise.race([this.env[`on/${set.consumer}`].queue(this.#name, messages, { metrics: this.metrics() }), patience]);
    } catch (e) {
      said = { outcome: String(e?.message ?? e), retryBatch: { retry: false }, explicitAcks: [] };
    }
    clearTimeout(late);
    const now = Date.now(), good = said.outcome === "ok", acked = new Set(said.explicitAcks), again = new Map((said.retryMessages ?? []).map((m) => [m.msgId, m.delaySeconds]));
    let bad = 0;
    for (const m of rows) {
      // What was said of one message counts for more than what was said of the batch.
      if (acked.has(m.id) || (!again.has(m.id) && good && !said.retryBatch.retry) || (!again.has(m.id) && said.ackAll)) { this.#delete("seq = ?", m.seq); continue; }
      bad++;
      const delay = again.get(m.id) ?? said.retryBatch.delaySeconds ?? set.retryDelay ?? 0;
      this.#failed("seq = ?", [m.seq], now + delay * 1000);
    }
    if (bad < rows.length) this.ctx.storage.kv.put("delivered", now);
    if (bad) {
      this.ctx.storage.kv.put("failed", now);
      console.error(`the queue ${this.#name}: ${good ? `${set.consumer} asked for ${plural(bad, "message")} again` : `${set.consumer} failed with ${plural(bad, "message")}${said.outcome === "exception" ? "" : `: ${said.outcome}`}`}`);
    }
  }

  /** Counts a try that failed. After the last one a message is dead. */
  #failed(where, args, due) {
    const set = this.#set;
    const rows = this.#sql.exec(`UPDATE messages SET lease = NULL, attempts = attempts + 1, due = ?, dead = attempts + 1 > ? WHERE ${where} RETURNING dead`, due, set.maxRetries ?? 3, ...args).toArray();
    const dead = rows.filter((r) => r.dead).length;
    if (!dead) return;
    if (!set.deadLetterQueue) {
      this.#delete("dead = 1");
      console.error(`the queue ${this.#name}: ${plural(dead, "message")} dropped after the last try. A deadLetterQueue in app.json would keep ${dead === 1 ? "it" : "them"}`);
    } else this.#bury();
  }

  /** Moves dead messages to the queue for them. Each is there before it goes from here. */
  #bury() {
    const to = this.#set.deadLetterQueue;
    if (this.#burying || !to) return;
    const rows = this.#sql.exec("SELECT seq, id, format, body, sent FROM messages WHERE dead = 1 LIMIT ?", MESSAGES).toArray();
    if (!rows.length) return;
    this.#burying = true;
    this.ctx.waitUntil(queue(this.env, to).put(rows.map((r) => ({ ...r, format: FORMATS[r.format], origin: this.#name })), to).then(({ full }) => {
      this.#burying = false;
      if (full) return console.error(full);
      for (const { seq } of rows) this.#delete("seq = ?", seq);
      this.#bury();
    }, (e) => { this.#burying = false; console.error(`the queue ${this.#name}: ${e}`); }));
  }

  /** Takes in what's new in the topic, for as long as there's room. */
  #take() {
    if (this.#taking) return;
    this.#taking = true;
    this.ctx.waitUntil((async () => {
      while (this.#news && this.#count < AHEAD) {
        this.#news = false;
        const { kv } = this.ctx.storage, place = kv.get("place") ?? (this.#set.start === "earliest" ? 0 : -1);
        const got = await this.#read(place);
        if (!got) return;
        const { first, last, rows } = got, now = Date.now();
        // The first time, with no place yet, this is where the topic is now.
        if (place === -1) { kv.put("place", last); continue; }
        if (kv.get("place") !== undefined && first > place + 1) console.error(`the queue ${this.#name}: events ${place + 1} to ${first - 1} of ${this.#set.topic} are gone. They were older than the topic keeps them`);
        this.ctx.storage.transactionSync(() => {
          for (const r of rows) this.#insert({ id: String(r.seq), format: FORMATS[r.format], body: r.body, sent: r.sent, due: now });
          kv.put("place", rows.at(-1)?.seq ?? Math.max(place, first - 1));
        });
        this.#news ||= rows.length > 0 && rows.at(-1).seq < last;
        if (rows.length) this.#pump();
      }
    })().catch((e) => {
      console.error(`the queue ${this.#name}: ${e}`);
      setTimeout(() => this.wake(this.#name), 10_000);
    }).finally(() => { this.#taking = false; }));
  }

  /** What a topic has after a place: this app's, or another's through the host. */
  async #read(after) {
    const topic = this.#set.topic;
    if (!topic.includes("/")) return this.env.TOPIC.getByName(topic).read(after, topic);
    const r = await this.env.HOST.fetch(`http://host/topics/${topic}?after=${after}`);
    // The host wakes this queue when that app is there.
    if (r.status === 503) return null;
    if (!r.ok) throw new Error(await r.text());
    const got = await r.json();
    return { ...got, rows: got.rows.map((m) => ({ ...m, body: bytes(m.body).buffer })) };
  }
}

export class Topic extends DurableObject {
  #sql;

  constructor(ctx, env) {
    super(ctx, env);
    this.#sql = ctx.storage.sql;
    this.#sql.exec(`CREATE TABLE IF NOT EXISTS events (seq INTEGER PRIMARY KEY AUTOINCREMENT, format INTEGER NOT NULL, body BLOB NOT NULL, size INTEGER NOT NULL, sent INTEGER NOT NULL);
      CREATE INDEX IF NOT EXISTS age ON events (sent);`);
  }

  #sweep(name) {
    this.#sql.exec("DELETE FROM events WHERE sent < ?", Date.now() - (this.env.TOPICS[name]?.keepDays ?? 7) * DAY);
  }

  put(all, name) {
    if (all.some((m) => m.delay)) return { full: "a topic has no delays. Each event goes out at once" };
    const now = Date.now();
    for (const m of all) this.#sql.exec("INSERT INTO events (format, body, size, sent) VALUES (?, ?, ?, ?)", FORMATS.indexOf(m.format), m.body, m.body.byteLength, now);
    this.#sweep(name);
    for (const [q, set] of Object.entries(this.env.QUEUES)) if (set.topic === name) this.ctx.waitUntil(queue(this.env, q).wake(q));
    if (this.env.TOPICS[name]?.shared) this.ctx.waitUntil(this.env.HOST.fetch(`http://host/published/${name}`).then((r) => r.body?.cancel(), () => {}));
    return { metrics: this.metrics() };
  }

  metrics() {
    const { n, b, t } = this.#sql.exec("SELECT count(*) AS n, coalesce(sum(size), 0) AS b, min(sent) AS t FROM events").one();
    return { backlogCount: n, backlogBytes: b, oldestMessageTimestamp: t ?? 0 };
  }

  /** The number of the last event, also when it's gone by now. */
  #last() {
    return this.#sql.exec("SELECT seq FROM sqlite_sequence WHERE name = 'events'").toArray()[0]?.seq ?? 0;
  }

  /** What's kept after a place, in order and at most a batch of it. */
  read(after, name) {
    this.#sweep(name);
    const last = this.#last(), { first } = this.#sql.exec("SELECT min(seq) AS first FROM events").one();
    const rows = after < 0 ? [] : this.#sql.exec("SELECT seq, format, body, sent FROM events WHERE seq > ? ORDER BY seq LIMIT ?", after, MESSAGES).toArray();
    return { first: first ?? last + 1, last, rows };
  }

  state(name) {
    this.#sweep(name);
    const { backlogCount, backlogBytes, oldestMessageTimestamp } = this.metrics();
    return { count: backlogCount, bytes: backlogBytes, oldest: oldestMessageTimestamp || null, last: this.#last() };
  }
}

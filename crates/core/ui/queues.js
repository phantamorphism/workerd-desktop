// The queues and topics of an app: what app.json says about each, and what's in them now.
import { free, renameQueue, renameTopic } from "./config.js";
import { ask, button, bytes, field, h, invoke } from "./dom.js";

const many = (n, what) => `${n}\u00a0${what}${n === 1 ? "" : "s"}`;
const number = (v) => (/^\d+$/.test(v) ? +v : v || undefined);
/** What's in one of them now, as a line of text and what can be done about it. */
export function inside(kind, name, { id, now, act, when }) {
  const s = now?.[`${kind}s`]?.[name], el = (...what) => h("div", { class: "inside", "data-kind": kind, "data-name": name }, what);
  if (!s) return el(h("small", {}, "What's in it shows while the app runs"));
  if (kind === "topic") return el(h("small", {}, s.last ? `${many(s.count, "event")} kept, ${bytes(s.bytes)}. The last is number ${s.last}` : "No events yet"));
  const waiting = s.count - s.out;
  const says = [
    waiting ? `${waiting} waiting` : !s.out && "Empty", s.out > 0 && `${s.out} with the worker`, s.retrying > 0 && `${s.retrying} to try again`, s.later > 0 && `${s.later} for later`,
    s.oldest && `The oldest is from ${when(s.oldest)}`, s.failed && h("span", { class: "bad" }, `Last failed ${when(s.failed)}`), s.delivered && `Last done ${when(s.delivered)}`, s.place !== null && `Is at event ${Math.max(0, s.place)}`,
  ].filter(Boolean).flatMap((x, n) => (n ? [" · ", x] : [x]));
  return el(h("small", {}, says),
    s.back > 0 && button("Send back", () => act(id, () => invoke("send_back", { id, queue: name })), { title: "To the queues that they came from, to be tried again", "aria-label": `Send back what's in ${name}` }),
    waiting > 0 && button("Empty", () => ask({
      title: `Empty ${name}?`, say: `${many(waiting, "message")} will be deleted, and nobody gets ${waiting === 1 ? "it" : "them"}.`, yes: "Delete",
      then: () => act(id, () => invoke("empty_queue", { id, queue: name })),
    }), { class: "plain", "aria-label": `Empty ${name}` }));
}

export function draw(app, does) {
  const { input, pick, edit, remove, apps, id } = does, workers = Object.keys(app.workers), queues = Object.entries(app.queues ?? {}), topics = Object.entries(app.topics ?? {});
  const others = apps.filter((a) => a.id !== id).flatMap((a) => a.topics.map((t) => [`${a.id}/${t}`, `${t}, from ${a.name}`]));
  const queue = ([name, q]) => {
    const at = (a) => a.queues[name], key = (k) => `q/${name}/${k}`;
    const count = (label, k, usual) => field(label, input(key(k), q[k], (a, v) => { at(a)[k] = number(v); }, { placeholder: usual }));
    // Without a consumer the rest means nothing.
    const consumer = (a, v) => { if (v) at(a).consumer = v; else a.queues[name] = {}; };
    return h("section", { "data-queue": name },
      h("header", {}, h("h3", {}, name), remove(`queue ${name}`, (a) => { delete a.queues[name]; })),
      inside("queue", name, does),
      h("div", { class: "grid" },
        field("Name", input(key("name"), name, (a, v, el) => { if (!renameQueue(a, name, v)) el.value = name; })),
        field("Goes to", pick(key("consumer"), q.consumer ?? "", [["", "Nobody, it only keeps them"], ...workers.map((w) => [w, `queue() in ${w}`])], consumer)),
        q.consumer && field("Follows the topic", pick(key("topic"), q.topic ?? "", [["", "None"], ...topics.map(([t]) => [t, t]), ...others], (a, v) => { if (v) at(a).topic = v; else { delete at(a).topic; delete at(a).start; } })),
        q.topic && field("Starts with", pick(key("start"), q.start ?? "latest", [["latest", "What's sent from then on"], ["earliest", "All that the topic has"]], (a, v) => { at(a).start = v; })),
        q.consumer && [
          count("Messages at a time", "maxBatchSize", "10"),
          count("Waits for more, in seconds", "maxBatchTimeout", "5"),
          count("Calls at once", "maxConcurrency", "10"),
          count("Tries again", "maxRetries", "3 times"),
          count("After, in seconds", "retryDelay", "0"),
          field("Then goes to", pick(key("dead"), q.deadLetterQueue ?? "", [["", "Nowhere, it's dropped"], ...queues.filter(([n]) => n !== name).map(([n]) => [n, n])], (a, v) => { at(a).deadLetterQueue = v || undefined; })),
        ]));
  };
  const topic = ([name, t]) => h("section", { "data-topic": name },
    h("header", {}, h("h3", {}, name), remove(`topic ${name}`, (a) => { delete a.topics[name]; })),
    inside("topic", name, does),
    h("div", { class: "grid" },
      field("Name", input(`t/${name}/name`, name, (a, v, el) => { if (!renameTopic(a, name, v)) el.value = name; })),
      field("Keeps events for, in days", input(`t/${name}/keep`, t.keepDays, (a, v) => { a.topics[name].keepDays = number(v); }, { placeholder: "7" })),
      h("label", { class: "check" }, h("input", { type: "checkbox", "data-key": `t/${name}/shared`, checked: t.shared, onchange: (e) => edit((a) => { a.topics[name].shared = e.target.checked || undefined; }) }), h("span", {}, "Other apps can follow it"))));
  return [
    h("h2", { class: "part" }, "Queues"),
    h("p", { class: "hint" }, "A queue keeps messages until a worker has dealt with each. A worker sends with a binding of the kind Queue, and another gets them in its queue(), as on Cloudflare."),
    queues.map(queue),
    button("Add queue", () => edit((a) => { const q = (a.queues ??= {}); q[free(q, "queue")] = { consumer: workers[0] }; })),
    h("h2", { class: "part" }, "Topics"),
    h("p", { class: "hint" }, "A topic is a list of events that any number of queues can follow, each from its own place. Send to it with a binding of the kind Topic."),
    topics.map(topic),
    button("Add topic", () => edit((a) => { const t = (a.topics ??= {}); t[free(t, "topic")] = {}; })),
  ];
}

// The jobs of an app: native programs that run once for each call, and how their last runs went.
import { dropCommand, free, renameJob, renameProgram } from "./config.js";
import { button, code, field, h, invoke } from "./dom.js";

const number = (v) => (/^\d+$/.test(v) ? +v : v || undefined);
const SAYS = { preparing: "Getting its files", queued: "Waiting its turn", running: "Running", complete: "Done", errored: "Failed", terminated: "Stopped" };
const took = (ms) => { const s = Math.round(ms / 1000); return s < 90 ? `${s} s` : s < 5400 ? `${Math.round(s / 60)} min` : `${(s / 3600).toFixed(1)} h`; };

/** Where the programs and the data come from that a service or a job names. */
export function sources(app, one) {
  const parts = [...one.command, ...Object.values(one.env ?? {})], has = (kind, name) => parts.some((p) => p.includes(`{${kind}:${name}}`));
  const from = (way) => (way.run ? `with ${way.run}` : way.download ? `from ${new URL(way.download).host}` : "from the app's folder");
  const used = [...Object.entries(app.programs ?? {}).filter(([n]) => one.command[0] === n || has("program", n)), ...Object.entries(app.files ?? {}).filter(([n]) => has("file", n))];
  return used.map(([name, ways]) => h("p", { class: "hint" }, `app.json says how to get ${name}: ${[...new Set(ways.map(from))].join(", or ")}.`));
}

/** The last runs of a job. */
export function runs(name, { id, now, act, when }) {
  const job = now?.find((j) => j.name === name), all = job?.runs.slice(0, 5) ?? [];
  return h("div", { class: "rows runs", "data-runs": name },
    all.length ? all.map((r) => h("div", { class: "row run", "data-status": r.status },
      h("span", {}, h("span", { class: r.status === "errored" ? "ui-bad" : null }, SAYS[r.status]), h("small", {}, code(r.id))),
      h("small", {}, r.status === "running" ? r.progress ?? `Since ${when(r.started)}` : r.error?.message ?? (r.ended ? `${when(r.ended)}${r.started ? `, after ${took(r.ended - r.started)}` : ""}` : `Since ${when(r.created)}`)),
      ["running", "queued"].includes(r.status) ? button("Stop", () => act(id, () => invoke("end_run", { id, job: name, run: r.id })), { "aria-label": `Stop the run ${r.id}` }) : h("span")))
      : h("small", {}, "No runs yet"),
    job?.count > all.length && h("small", {}, `And ${job.count - all.length} more`));
}

export function draw(app, does) {
  const { input, pick, edit, remove } = does, queues = Object.keys(app.queues ?? {});
  return [
    h("h2", { class: "part" }, "Jobs"),
    h("p", { class: "hint" }, "A job is a native program that runs once for each call from a worker, in a folder of its own. It ends with the app, or when its time is up."),
    Object.entries(app.jobs ?? {}).map(([name, j]) => {
      const at = (a) => a.jobs[name], key = (k) => `j/${name}/${k}`, limit = (label, k, usual) => field(label, input(key(k), j[k], (a, v) => { at(a)[k] = number(v); }, { placeholder: usual }));
      return h("section", { "data-job": name },
        h("header", {}, h("h3", {}, name), remove(`job ${name}`, (a) => dropCommand(a, "jobs", name))),
        h("div", { class: "grid" },
          field("Name", input(key("name"), name, (a, v, el) => { if (!renameJob(a, name, v)) el.value = name; })),
          field("Program", input(key("program"), j.command[0], (a, v) => renameProgram(a, at(a), v), { mono: true })),
          // As JSON when one of them has a space in it, so that it stays one.
          field("Arguments, separated by spaces", input(key("args"), j.command.slice(1).some((x) => /\s|^$/.test(x)) ? JSON.stringify(j.command.slice(1)) : j.command.slice(1).join(" "), (a, v) => {
            let all = v.split(/\s+/).filter(Boolean);
            if (v.startsWith("[")) try { all = JSON.parse(v).map(String); } catch { /* it's text, then */ }
            at(a).command.splice(1, Infinity, ...all);
          }, { mono: true })),
          limit("Time for a run, in seconds", "timeout", "3600"),
          limit("Memory, in MB", "memory", "Any amount"),
          limit("Runs at once", "maxConcurrency", "1"),
          limit("Keeps a run for, in days", "keepDays", "7"),
          field("Tells this queue when it's over", pick(key("done"), j.done ?? "", [["", "None"], ...queues.map((q) => [q, q])], (a, v) => { at(a).done = v || undefined; }))),
        sources(app, j),
        h("h4", {}, "Last runs"), runs(name, does));
    }),
    button("Add job", () => edit((a) => { const all = (a.jobs ??= {}); all[free(all, "job")] = { command: ["./program"] }; })),
  ];
}

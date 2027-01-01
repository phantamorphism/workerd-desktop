//! Turns an app into what workerd runs: bundled workers and a workerd config.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use crate::config::{Access, Added, App, Binding, Bucket, Gives, Network};

/// Where the environment carries a secret to workerd.
pub fn secret_variable(name: &str) -> String {
    format!("SECRET_{name}")
}

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_ascii_control() => write!(out, "\\x{:02x}", c as u32).unwrap(),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn list(items: impl IntoIterator<Item = String>) -> String {
    format!("[{}]", items.into_iter().collect::<Vec<_>>().join(", "))
}

/// Bundles one worker with esbuild: TypeScript, npm packages, and text files as strings. Gives back
/// the names that it exports.
pub(crate) fn bundle(esbuild: &Path, dir: &Path, main: &str, out: &Path) -> Result<Vec<String>, String> {
    let entry = dir.join(main);
    if !entry.is_file() {
        return Err(format!("{main}: there is no such file in {}", dir.display()));
    }
    let meta = out.with_extension("json");
    let run = Command::new(esbuild)
        .arg(&entry)
        .args(["--bundle", "--format=esm", "--target=esnext", "--platform=neutral", "--log-level=warning", "--color=false"])
        .args(["--conditions=workerd,worker,browser", "--main-fields=module,main"])
        .args(["--external:cloudflare:*", "--external:node:*"])
        .args(["html", "txt", "css", "md", "sql", "svg"].map(|ext| format!("--loader:.{ext}=text")))
        .arg(format!("--outfile={}", out.display()))
        .arg(format!("--metafile={}", meta.display()))
        .current_dir(dir)
        .output()
        .map_err(|e| format!("esbuild: {e}"))?;
    if !run.status.success() {
        return Err(String::from_utf8_lossy(&run.stderr).trim().to_owned());
    }
    let read = || -> Option<Vec<String>> {
        let meta: Value = serde_json::from_slice(&fs::read(&meta).ok()?).ok()?;
        let output = meta["outputs"].as_object()?.values().next()?;
        Some(output["exports"].as_array()?.iter().filter_map(|e| e.as_str().map(str::to_owned)).collect())
    };
    let exports = read().ok_or("esbuild didn't say what it made")?;
    let _ = fs::remove_file(&meta);
    Ok(exports)
}

/// Bundles one of an app's workers, and checks that it exports its Durable Object classes.
pub(crate) fn worker(app: &App, dir: &Path, name: &str, out: &Path, esbuild: &Path) -> Result<(), String> {
    let w = &app.workers[name];
    let exports = bundle(esbuild, dir, &w.main, out)?;
    match w.objects.keys().find(|class| !exports.contains(class)) {
        Some(class) => Err(format!("{}, workers.{name}.objects.{class}: {} doesn't export this class", crate::config::FILE, w.main)),
        None => Ok(()),
    }
}

/// Where a built app's config is, in the folder that `build` wrote.
pub(crate) const CONFIG: &str = "workerd.capnp";

/// Writes the workers and the workerd config into `out`, and returns the config's path.
pub fn build(app: &App, dir: &Path, out: &Path, esbuild: &Path) -> Result<PathBuf, String> {
    let io = |e: std::io::Error| format!("{}: {e}", out.display());
    fs::create_dir_all(out).map_err(io)?;
    for name in app.workers.keys() {
        worker(app, dir, name, &out.join(format!("{name}.js")), esbuild)?;
    }
    fs::write(out.join(".gate.js"), include_str!("gate.js")).map_err(io)?;
    fs::write(out.join(".windows.js"), include_str!("../../../packages/sdk/windows.desktop.js")).map_err(io)?;
    fs::write(out.join(".extensions.js"), include_str!("../../../packages/sdk/extensions.desktop.js")).map_err(io)?;
    fs::write(out.join(".offered.js"), include_str!("../../../packages/sdk/offered.js")).map_err(io)?;
    fs::write(out.join(".added.js"), include_str!("../../../packages/sdk/added.js")).map_err(io)?;
    fs::write(out.join(".queues.js"), include_str!("../../../packages/sdk/queues.desktop.js")).map_err(io)?;
    fs::write(out.join(".jobs.js"), include_str!("../../../packages/sdk/jobs.desktop.js")).map_err(io)?;
    let file = out.join(CONFIG);
    fs::write(&file, config(app)).map_err(io)?;
    Ok(file)
}

/// Where something that an extension adds is: `<extension>/<kind>/<name>`.
fn at(a: &Added) -> String {
    format!("{}/{}", a.from, a.name)
}

/// The service in an extension that a kind kept in one of its buckets goes to. Workers have no dot in
/// their names.
pub(crate) fn bucket_call(bucket: &str) -> String {
    format!("bucket.{bucket}")
}

/// The same for a topic that an app shares.
pub(crate) fn topic_call(topic: &str) -> String {
    format!("topic.{topic}")
}

/// What one of the services of Cell's own is told by whoever is bound to it.
fn with_props(service: &str, props: &Value) -> String {
    format!("(name = {}, props = (json = {}))", quote(service), quote(&props.to_string()))
}

fn binding(app: &App, worker: &str, name: &str, b: &Binding) -> String {
    let value = match b {
        Binding::Object(target) => {
            let (owner, class) = app.object(worker, target).expect("checked");
            format!("durableObjectNamespace = (className = {}, serviceName = {})", quote(class), quote(&format!("worker/{owner}")))
        }
        Binding::Worker(target) => format!("service = {}", quote(&format!("worker/{target}"))),
        Binding::Service(target) => format!("service = {}", quote(&format!("service/{target}"))),
        Binding::Bucket(bucket) => {
            let (name, r2) = match bucket {
                Bucket::Own(name) => (name, format!("host/bucket/{name}")),
                Bucket::Added(a) => (&a.name, format!("host/bucket/{}", at(a))),
            };
            format!("r2Bucket = {}", with_props(&r2, &json!({ "bucket": name })))
        }
        Binding::Job(name) => format!(
            "wrapped = (moduleName = \"cell:jobs\", innerBindings = [(name = \"host\", service = \"host\"), (name = \"name\", text = {})])",
            quote(name),
        ),
        Binding::Queue(name) => format!("queue = {}", with_props("host/queues", &json!({ "queue": name }))),
        Binding::Topic(name) => format!("queue = {}", with_props("host/queues", &json!({ "topic": name }))),
        Binding::Added(a) => format!("service = {}", quote(&format!("host/added/{}", at(a)))),
        Binding::Extensions(point) => {
            format!("service = (name = {}, entrypoint = \"Extensions\")", quote(&format!("host/extensions/{point}")))
        }
        Binding::Offered(what) => format!("service = {}", quote(&format!("host/offered/{what}"))),
        Binding::Windows(_) => "service = (name = \"host/windows\", entrypoint = \"Windows\")".into(),
        Binding::Secret(target) => format!("fromEnvironment = {}", quote(&secret_variable(target))),
        Binding::Value(Value::String(s)) => format!("text = {}", quote(s)),
        Binding::Value(v) => format!("json = {}", quote(&v.to_string())),
    };
    format!("(name = {}, {value})", quote(name))
}

/// Lets an AbortSignal go along with a call to another worker.
const SIGNALS: &str = "enable_abortsignal_rpc";

/// The workerd config. Addresses and folders are left out: they are given when workerd starts.
fn config(app: &App) -> String {
    let date = quote(&app.compatibility_date);
    let mut s = String::from("# Made from app.json. Changes here are lost.\nusing Workerd = import \"/workerd/workerd.capnp\";\n\n");
    s += "const config :Workerd.Config = (\n  services = [\n";
    for (name, w) in &app.workers {
        writeln!(s, "    (name = {}, worker = (", quote(&format!("worker/{name}"))).unwrap();
        writeln!(s, "      modules = [(name = {0}, esModule = embed {0})],", quote(&format!("{name}.js"))).unwrap();
        writeln!(s, "      compatibilityDate = {date},").unwrap();
        let mut flags = w.compatibility_flags.clone();
        // So that call() can take a signal. A worker that says something about that flag itself keeps its word.
        if w.bindings.values().any(|b| matches!(b, Binding::Extensions(_))) && !flags.iter().any(|f| f.ends_with("able_abortsignal_rpc")) {
            flags.push(SIGNALS.into());
        }
        writeln!(s, "      compatibilityFlags = {},", list(flags.iter().map(|f| quote(f)))).unwrap();
        writeln!(s, "      bindings = [").unwrap();
        for (key, b) in &w.bindings {
            writeln!(s, "        {},", binding(app, name, key, b)).unwrap();
        }
        writeln!(s, "      ],").unwrap();
        if !w.objects.is_empty() {
            let spaces = w.objects.keys().map(|class| {
                format!("(className = {}, uniqueKey = {}, enableSql = true)", quote(class), quote(&app.storage_key(name, class)))
            });
            writeln!(s, "      durableObjectNamespaces = {},", list(spaces)).unwrap();
            writeln!(s, "      durableObjectStorage = (localDisk = \"objects\"),").unwrap();
        }
        let network = match w.network {
            Network::Public => "internet",
            Network::All => "network/all",
            Network::None => "network/none",
        };
        writeln!(s, "      globalOutbound = \"{network}\",").unwrap();
        s += "    )),\n";
    }
    // The host's own workers. App workers can't reach them except through the bindings above.
    let mut host = |name: &str, script: &str, flags: &[&str], bindings: Vec<String>| {
        writeln!(
            s,
            "    (name = {}, worker = (\n      modules = [(name = {script}, esModule = embed {script})],\n      \
             compatibilityDate = \"2026-12-01\",\n      compatibilityFlags = {},\n      bindings = {},\n    )),",
            quote(name),
            list(flags.iter().map(|f| quote(f))),
            list(bindings),
            script = quote(script),
        )
        .unwrap();
    };
    let service = |name: &str, to: &str| format!("(name = {}, service = {})", quote(name), quote(to));
    let text = |name: &str, value: &str| format!("(name = {}, text = {})", quote(name), quote(value));
    let mut gate = vec!["(name = \"TOKEN\", fromEnvironment = \"HOST_TOKEN\")".to_owned(), service("APP", &format!("worker/{}", app.entry()))];
    if app.access == Access::Local {
        gate.push(text("OPEN", "yes"));
    }
    if !app.public.is_empty() {
        gate.push(format!("(name = \"PUBLIC\", json = {})", quote(&json!(app.public).to_string())));
    }
    gate.extend(app.callable().iter().map(|w| service(&format!("call/{w}"), &format!("worker/{w}"))));
    gate.extend(app.kinds.values().filter_map(|k| k.bucket.as_ref()).map(|b| service(&format!("call/{}", bucket_call(b)), &format!("host/files/{b}"))));
    gate.extend(app.handlers().iter().map(|w| service(&format!("on/{w}"), &format!("worker/{w}"))));
    if app.has_queues() {
        gate.push(service("QUEUES", "host/queues"));
        gate.extend(app.shares().map(|t| format!("(name = {}, service = {})", quote(&format!("call/{}", topic_call(t))), with_props("host/queues", &json!({ "shared": t })))));
    }
    // Only with this can one worker call another's scheduled().
    host("gate", ".gate.js", if app.handlers().is_empty() { &[] } else { &["service_binding_extra_handlers"] }, gate);
    let added = app.added();
    for a in added.iter().map(|(a, _)| a).collect::<std::collections::BTreeSet<_>>() {
        host(&format!("host/added/{}", at(a)), ".added.js", &[], vec![service("HOST", "host"), text("AT", &at(a))]);
    }
    if app.uses_windows() {
        host("host/windows", ".windows.js", &[], vec![service("HOST", "host")]);
    }
    for point in app.points() {
        host(&format!("host/extensions/{point}"), ".extensions.js", &[SIGNALS], vec![service("HOST", "host"), text("POINT", point)]);
    }
    for what in app.uses() {
        host(&format!("host/offered/{what}"), ".offered.js", &[], vec![service("HOST", "host"), text("NAME", what)]);
    }
    if app.has_queues() {
        let mut bindings: Vec<_> = app.queues.values().filter_map(|q| q.consumer.as_ref()).collect::<std::collections::BTreeSet<_>>().into_iter().map(|w| service(&format!("on/{w}"), &format!("worker/{w}"))).collect();
        if app.calls_host() {
            bindings.push(service("HOST", "host"));
        }
        bindings.push(format!("(name = \"QUEUES\", json = {})", quote(&json!(app.queues).to_string())));
        bindings.push(format!("(name = \"TOPICS\", json = {})", quote(&json!(app.topics).to_string())));
        bindings.extend(["Queue", "Topic"].map(|class| format!("(name = \"{}\", durableObjectNamespace = \"{class}\")", class.to_uppercase())));
        // The objects stay in memory: what they wait for is known only there.
        let spaces = ["Queue", "Topic"].map(|class| format!("(className = \"{class}\", uniqueKey = \"{class}\", enableSql = true, preventEviction = true)"));
        writeln!(
            s,
            "    (name = \"host/queues\", worker = (\n      modules = [(name = \".queues.js\", esModule = embed \".queues.js\")],\n      \
             compatibilityDate = \"2026-12-01\",\n      compatibilityFlags = [\"service_binding_extra_handlers\"],\n      bindings = {},\n      \
             durableObjectNamespaces = {},\n      durableObjectStorage = (localDisk = \"queues\"),\n    )),\n    (name = \"queues\", disk = (writable = true)),",
            list(bindings),
            list(spaces),
        )
        .unwrap();
    }
    if app.calls_host() {
        s += "    (name = \"host\", external = (http = ())),\n";
    }
    for name in app.services.keys() {
        writeln!(s, "    (name = {}, external = (http = ())),", quote(&format!("service/{name}"))).unwrap();
    }
    // workerd's own R2, over whatever keeps the files: a folder, one for each bucket, or an extension.
    let own = app.buckets().into_iter().map(|b| (b.to_owned(), format!("host/files/{b}")));
    let others = added.iter().filter(|(_, gives)| *gives == Gives::Bucket).map(|(a, _)| (at(a), format!("host/added/{}", at(a))));
    for (bucket, files) in own.chain(others) {
        writeln!(
            s,
            "    (name = {}, worker = (\n      modules = [(name = \"r2.js\", bundled = \"/workerd/r2.js\")],\n      \
             compatibilityDate = \"2026-12-01\",\n      bindings = [{}],\n    )),",
            quote(&format!("host/bucket/{bucket}")),
            service("BLOBS", &files),
        )
        .unwrap();
    }
    for bucket in app.buckets() {
        writeln!(s, "    (name = {}, bucket = (path = {}, localDisk = \"buckets\")),", quote(&format!("host/files/{bucket}")), quote(bucket)).unwrap();
    }
    if !app.buckets().is_empty() {
        s += "    (name = \"buckets\", disk = (writable = true)),\n";
    }
    s += "    (name = \"network/all\", network = (allow = [\"public\", \"private\"], tlsOptions = (trustBrowserCas = true))),\n";
    s += "    (name = \"network/none\", network = (allow = [])),\n";
    if app.workers.values().any(|w| !w.objects.is_empty()) {
        s += "    (name = \"objects\", disk = (writable = true)),\n";
    }
    s += "  ],\n  sockets = [(name = \"main\", http = (), service = \"gate\")],\n";
    if !app.jobs.is_empty() {
        s += "  extensions = [(modules = [(name = \"cell:jobs\", internal = true, esModule = embed \".jobs.js\")])],\n";
    }
    s += ");\n";
    s
}

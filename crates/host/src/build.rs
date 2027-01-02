//! Turns an app into what workerd runs: bundled workers and a workerd config.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use crate::connections;
use crate::config::{Access, Added, Address, App, Assets, Binding, Bucket, Gives, Network, Protocol, State, Worker};
use crate::engine::{self, Gate};
use crate::packages;
use crate::sites::Site;

/// Where the environment carries a secret to workerd.
pub fn secret_variable(name: &str) -> String {
    format!("SECRET_{name}")
}

/// Where it carries what a worker gets in place of one that it doesn't see.
pub fn stand_in_variable(name: &str) -> String {
    format!("STAND_IN_{name}")
}

/// What a worker gets in place of the key of an account that's linked with Cell. The key itself is in no environment.
pub fn connection_variable(service: &str) -> String {
    format!("CONNECTION_{service}")
}

/// What Cell's own part of a worker's way out says to get such a key.
pub const ASKS_KEYS: &str = "CONNECTION_ASKS";

/// What stands in the config for a setting of the app, until `settle` puts its value there.
fn setting_variable(name: &str) -> String {
    format!("SETTING_{name}")
}

/// Puts what someone filled in for the app's settings into a config that was made without it. What isn't there, a setting or
/// a secret that isn't in the environment, leaves no name in the worker's `env` either, as on Cloudflare.
pub fn settle(config: &str, app: &App, filled: &BTreeMap<String, Value>, unset: &BTreeSet<String>) -> String {
    let from = ", fromEnvironment = \"";
    let mut out = String::with_capacity(config.len());
    for line in config.split_inclusive('\n') {
        // Each binding of a worker has a line to itself. Those of Cell's own workers don't.
        let found = line.strip_prefix(BINDING).and_then(|l| l.trim_end().strip_suffix("\"),")?.rsplit_once(from));
        match found {
            Some((_, variable)) if unset.contains(variable) => {}
            Some((name, variable)) if let Some((to, s)) = variable.strip_prefix("SETTING_").and_then(|to| app.settings.get_key_value(to)) => {
                if let Some(value) = filled.get(to).filter(|v| s.fits(v)).or(s.default.as_ref()) {
                    writeln!(out, "{BINDING}{name}, {}),", plain(value)).unwrap();
                }
            }
            _ => out += line,
        }
    }
    out
}

/// How each binding of a worker begins in the config.
const BINDING: &str = "        (name = ";

/// A value that a worker finds in its `env`.
fn plain(value: &Value) -> String {
    match value {
        Value::String(s) => format!("text = {}", quote(s)),
        v => format!("json = {}", quote(&v.to_string())),
    }
}

/// The same for the key of a service.
pub fn key_variable(service: &str) -> String {
    format!("KEY_{service}")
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

/// Node's own modules, which workerd has too. A package can name them without `node:`.
const NODE: &str = "assert assert/strict async_hooks buffer child_process cluster console constants crypto dgram diagnostics_channel dns dns/promises \
    domain events fs fs/promises http http2 https inspector inspector/promises module net os path path/posix path/win32 perf_hooks process punycode \
    querystring readline readline/promises repl stream stream/consumers stream/promises stream/web string_decoder sys timers timers/promises tls \
    trace_events tty url util util/types v8 vm wasi worker_threads zlib";

pub(crate) fn is_node(name: &str) -> bool {
    name.starts_with("node:") || NODE.split_whitespace().any(|n| n == name)
}

/// What a script needs so that the packages in it that say `require("events")` get Node's modules. They do in Node and on
/// Cloudflare. It goes before the first line, so that every line keeps its number.
const REQUIRE: &str = "import { createRequire as __cell_require } from \"node:module\"; const require = __cell_require(\"file:///\"); ";

/// What's in a script, as esbuild tells it.
pub(crate) struct Made {
    pub(crate) exports: Vec<String>,
    /// What it still asks workerd for.
    pub(crate) imports: Vec<String>,
    /// Whether any of that is one of Node's modules, by `require`.
    requires_node: bool,
    /// Every file in it, from the app's folder.
    inputs: Vec<String>,
    /// The `.wasm` files that go beside it, by the names that it imports them by.
    pub(crate) wasm: Vec<String>,
    /// Whether it imports any of them with `?module` behind that.
    asks_for_module: bool,
}

impl Made {
    fn read(meta: &Path) -> Option<Self> {
        let told: Value = serde_json::from_slice(&fs::read(meta).ok()?).ok()?;
        let _ = fs::remove_file(meta);
        let outputs = told["outputs"].as_object()?;
        let output = outputs.values().find(|o| o["entryPoint"].is_string())?;
        let name = |path: &String| Some(Path::new(path).file_name()?.to_str()?.to_owned());
        let imports: Vec<_> = output["imports"].as_array()?.iter().filter(|i| i["external"] == true).collect();
        let path = |i: &Value| i["path"].as_str().unwrap_or_default().to_owned();
        Some(Self {
            exports: output["exports"].as_array()?.iter().filter_map(|e| e.as_str().map(str::to_owned)).collect(),
            requires_node: imports.iter().any(|i| i["kind"] == "require-call" && is_node(&path(i))),
            imports: imports.into_iter().map(path).collect(),
            inputs: told["inputs"].as_object()?.keys().map(|file| file.strip_suffix(MODULE).unwrap_or(file).to_owned()).collect(),
            wasm: outputs.keys().filter(|path| path.ends_with(".wasm")).filter_map(name).collect(),
            asks_for_module: output["imports"].as_array()?.iter().any(|i| i["external"] != true && path(i).ends_with(MODULE)),
        })
    }
}

/// Some import a `.wasm` file with this behind it, as Cloudflare takes it too.
const MODULE: &str = "?module";

/// How every worker is bundled: for workerd, with Cloudflare's own modules and Node's left to it. Packages that
/// ask whether they're in production, as React does, are, as they are on Cloudflare.
pub(crate) const BUNDLE: [&str; 13] = ["--bundle", "--define:process.env.NODE_ENV=\"production\"", "--conditions=workerd,worker,browser", "--main-fields=module,main", "--external:cloudflare:*", "--external:node:*",
    "--loader:.html=text", "--loader:.txt=text", "--loader:.css=text", "--loader:.md=text", "--loader:.sql=text", "--loader:.svg=text",
    // workerd makes a module of it. Its name gets a part that goes by what's in it, so two workers can have one each.
    "--loader:.wasm=copy"];

pub(crate) fn esbuild(program: &Path, dir: &Path, entry: &Path, out: &Path, more: &[String]) -> Result<Made, String> {
    let meta = out.with_extension("json");
    let run = Command::new(program)
        .arg(entry)
        .args(["--format=esm", "--target=esnext", "--platform=neutral", "--log-level=warning", "--log-limit=0", "--color=false"])
        .args(more)
        .arg(format!("--outfile={}", out.display()))
        .arg(format!("--metafile={}", meta.display()))
        .current_dir(dir)
        .output()
        .map_err(|e| format!("esbuild: {e}"))?;
    if !run.status.success() {
        return Err(String::from_utf8_lossy(&run.stderr).trim().to_owned());
    }
    Made::read(&meta).ok_or_else(|| "esbuild didn't say what it made".into())
}

/// The name of a file that a script in one piece imports from beside it, and where that is.
fn beside(import: &str, script: &Path) -> Option<(String, PathBuf)> {
    let name = import.strip_prefix("./").filter(|n| Path::new(n).components().all(|c| matches!(c, Component::Normal(_))))?;
    let file = [name, name.strip_suffix(MODULE).unwrap_or(name)].into_iter().map(|n| script.with_file_name(n)).find(|f| f.is_file())?;
    Some((name.to_owned(), file))
}

/// Takes away the `.wasm` files of the last time. Their names change with what's in them.
pub(crate) fn clear_wasm(out: &Path) {
    for file in fs::read_dir(out).into_iter().flatten().flatten().filter(|f| is_wasm(&f.file_name().to_string_lossy())) {
        let _ = fs::remove_file(file.path());
    }
}

fn is_wasm(name: &str) -> bool {
    name.strip_suffix(MODULE).unwrap_or(name).ends_with(".wasm")
}

/// Bundles one worker with esbuild: TypeScript, npm packages, and text files as strings. Gives back what's in it. With `within`, every file in it has to be in that folder: what someone else wrote
/// could name a file of yours, and carry it off in the bundle.
pub(crate) fn bundle(program: &Path, app: &App, w: &Worker, dir: &Path, out: &Path, within: Option<&Path>) -> Result<Made, String> {
    let (main, entry) = (&w.main, dir.join(&w.main));
    if !entry.is_file() {
        return Err(format!("{main}: there is no such file in {}", dir.display()));
    }
    let inside = |file: &str| within.is_none_or(|within| dir.join(file).canonicalize().is_ok_and(|f| f.starts_with(within)));
    let outside = |file: &str| format!("{main}: it takes in {file}, which isn't in the app's own repository");
    if w.bundled {
        if !inside(main) {
            return Err(outside(main));
        }
        // Only to read what's in it: what runs is the file itself.
        let mut made = esbuild(program, dir, &entry, out, &[])?;
        let (wasm, others): (Vec<_>, Vec<_>) = made.imports.iter().partition(|i| is_wasm(i));
        if let Some(other) = others.iter().find(|i| !is_node(i) && !i.starts_with("cloudflare:")) {
            return Err(format!("{main}: it's said to be bundled, and it still imports {other}"));
        }
        let wasm: BTreeSet<_> = wasm.into_iter().cloned().collect();
        for import in wasm {
            let (name, file) = beside(&import, &entry).ok_or_else(|| format!("{main}: there is no {import} beside it"))?;
            let file = file.strip_prefix(dir).unwrap_or(&file).to_string_lossy().into_owned();
            if !inside(&file) {
                return Err(outside(&file));
            }
            let (from, to) = (dir.join(&file), out.with_file_name(&name));
            let same = |a: &Path, b: &Path| matches!((fs::read(a), fs::read(b)), (Ok(a), Ok(b)) if a == b);
            if to.exists() && !same(&from, &to) {
                return Err(format!("{main}: another worker of this app has another {name}. Give one of them another name"));
            }
            let io = |e: std::io::Error| format!("{}: {e}", to.display());
            to.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::copy(&from, &to)).map_err(io)?;
            made.inputs.push(file);
            made.wasm.push(name);
        }
        return fs::copy(&entry, out).map(|_| made).map_err(|e| format!("{}: {e}", out.display()));
    }
    let mut more: Vec<String> = BUNDLE.map(str::to_owned).into();
    let has_node = app.has_node(w);
    let made = esbuild(program, dir, &entry, out, &more).or_else(|e| {
        // A package from npm with the name of one of Node's modules is found before this, and stays.
        let mut missing: Vec<_> = e.lines().filter_map(|l| l.split_once("Could not resolve \"")?.1.split_once('"')).map(|(name, _)| name).filter(|n| is_node(n)).collect();
        missing.sort_unstable();
        missing.dedup();
        if missing.is_empty() {
            return Err(e);
        }
        if !has_node {
            let what = format!("{main}: {} {} Node's. Add \"nodejs_compat\" to this worker's compatibilityFlags to have that", missing.join(", "), if missing.len() == 1 { "is" } else { "are" });
            // esbuild's own words on these are about its options.
            let others = e.split("\n\n\u{2718} ").any(|one| !one.contains("is built into node"));
            return Err(if others { format!("{what}\n\n{e}") } else { what });
        }
        more.extend(missing.iter().map(|name| format!("--external:{name}")));
        esbuild(program, dir, &entry, out, &more)
    }).map_err(|e| packages::explain(app, dir, e))?;
    // A package's file that's left out in a browser has nothing in it.
    if let Some(other) = made.inputs.iter().find(|f| !f.starts_with("(disabled):") && !inside(f)) {
        // What was made has that file in it.
        let _ = fs::remove_file(out);
        return Err(outside(other));
    }
    let io = |e: std::io::Error| format!("{}: {e}", out.display());
    if has_node && made.requires_node {
        let script = fs::read_to_string(out).map_err(io)?;
        fs::write(out, format!("{REQUIRE}{script}")).map_err(io)?;
    }
    // There's one module for each file, so it has one name.
    if made.asks_for_module {
        let script = made.wasm.iter().fold(fs::read_to_string(out).map_err(io)?, |script, name| script.replace(&format!("./{name}{MODULE}\""), &format!("./{name}\"")));
        fs::write(out, script).map_err(io)?;
    }
    Ok(made)
}

/// A worker that's bundled.
pub(crate) struct Bundled {
    /// The files of the app's own that are in it.
    pub(crate) sources: Vec<PathBuf>,
    pub(crate) wasm: Vec<String>,
}

/// Bundles one of an app's workers, and checks that it exports its Durable Object classes.
pub(crate) fn worker(app: &App, dir: &Path, name: &str, out: &Path, esbuild: &Path, within: Option<&Path>) -> Result<Bundled, String> {
    let w = &app.workers[name];
    let Made { exports, inputs, wasm, .. } = bundle(esbuild, app, w, dir, out, within)?;
    if let Some((class, _)) = w.former().find(|(class, o)| o.state == State::Deleted && exports.contains(class)) {
        return Err(format!("{}, workers.{name}.objects.{class}: its state is \"deleted\", and {} still exports it. Take it out of the code first", crate::config::FILE, w.main));
    }
    match w.classes().map(|(class, _)| class).find(|class| !exports.contains(class)) {
        Some(class) => Err(format!("{}, workers.{name}.objects.{class}: {} doesn't export this class", crate::config::FILE, w.main)),
        None => Ok(Bundled { sources: inputs.iter().filter(|f| !f.starts_with("(disabled):") && !f.contains("node_modules/")).map(|f| dir.join(f)).collect(), wasm }),
    }
}

/// Where a built app's config is, in the folder that `build` wrote.
pub(crate) const CONFIG: &str = "workerd.capnp";
/// What's in front of the key that a class files its data under, which is letters, digits, dots, - and _.
pub(crate) const KEY: &str = "uniqueKey = \"";

/// Writes the workers and the workerd config into `out`, and returns the config's path and the files that the workers
/// are made of.
/// `gate` is where workerd finds the container engine. Without one the workers are only tried out.
pub fn build(app: &App, dir: &Path, out: &Path, esbuild: &Path, within: Option<&Path>, gate: Option<&Gate>) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let io = |e: std::io::Error| format!("{}: {e}", out.display());
    fs::create_dir_all(out).map_err(io)?;
    for i in app.images() {
        engine::places(&i, dir, within)?;
    }
    clear_wasm(out);
    let (mut sources, mut wasm) = (Vec::new(), BTreeMap::new());
    for (name, _) in app.workers.iter().filter(|(_, w)| !w.main.is_empty()) {
        let made = worker(app, dir, name, &out.join(format!("{name}.js")), esbuild, within)?;
        sources.extend(made.sources);
        wasm.insert(name.as_str(), made.wasm);
    }
    sources.sort();
    sources.dedup();
    fs::write(out.join(".gate.js"), include_str!("gate.js")).map_err(io)?;
    fs::write(out.join(".out.js"), include_str!("out.js")).map_err(io)?;
    fs::write(out.join(".asks.js"), include_str!("../../../packages/sdk/asks.js")).map_err(io)?;
    fs::write(out.join(".windows.js"), include_str!("../../../packages/sdk/windows.desktop.js")).map_err(io)?;
    fs::write(out.join(".busy.js"), include_str!("../../../packages/sdk/busy.desktop.js")).map_err(io)?;
    fs::write(out.join(".extensions.js"), include_str!("../../../packages/sdk/extensions.desktop.js")).map_err(io)?;
    fs::write(out.join(".offered.js"), include_str!("../../../packages/sdk/offered.js")).map_err(io)?;
    fs::write(out.join(".added.js"), include_str!("../../../packages/sdk/added.js")).map_err(io)?;
    fs::write(out.join(".queues.js"), include_str!("../../../packages/sdk/queues.desktop.js")).map_err(io)?;
    fs::write(out.join(".jobs.js"), include_str!("../../../packages/sdk/jobs.desktop.js")).map_err(io)?;
    fs::write(out.join(".folders.js"), include_str!("../../../packages/sdk/folders.desktop.js")).map_err(io)?;
    fs::write(out.join(".whole.js"), include_str!("../../../packages/sdk/whole.desktop.js")).map_err(io)?;
    let file = out.join(CONFIG);
    fs::write(&file, config(app, dir, gate, &wasm)?).map_err(io)?;
    Ok((file, sources))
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

/// The service that answers requests for a worker. One with files of its own has those in front of it.
fn reach(app: &App, worker: &str) -> String {
    let kind = if app.workers[worker].assets.is_some() { "assets" } else { "worker" };
    format!("{kind}/{worker}")
}

/// The folder of a worker's files. A link may not lead out of it: the worker would be able to read whatever it points at.
pub(crate) fn assets(name: &str, a: &Assets, dir: &Path) -> Result<PathBuf, String> {
    let at = |why: String| format!("{}, workers.{name}.assets.directory: {why}", crate::config::FILE);
    let whole = |p: &Path| p.canonicalize().map_err(|e| at(format!("{}: {e}", p.display())));
    let (app, folder) = (whole(dir)?, dir.join(&a.directory));
    if !folder.is_dir() {
        return Err(at(format!("there is no folder {} in {}", a.directory, dir.display())));
    }
    let root = whole(&folder)?;
    if !root.starts_with(&app) {
        return Err(at(format!("{} leads out of the app's folder", a.directory)));
    }
    let mut left = vec![root.clone()];
    while let Some(next) = left.pop() {
        for e in fs::read_dir(&next).map_err(|e| at(format!("{}: {e}", next.display())))?.flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => left.push(e.path()),
                Ok(t) if t.is_symlink() && !e.path().canonicalize().is_ok_and(|to| to.starts_with(&root)) => {
                    return Err(at(format!("{} is a link that leads out of this folder", e.path().strip_prefix(&app).unwrap_or(&e.path()).display())));
                }
                _ => {}
            }
        }
    }
    Ok(root)
}

/// Copies a worker's files, for an app that leaves its folder behind.
pub(crate) fn copy_assets(app: &App, dir: &Path, to: impl Fn(&str) -> PathBuf) -> Result<(), String> {
    fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
        fs::create_dir_all(to)?;
        for e in fs::read_dir(from)? {
            let e = e?;
            let (from, to) = (e.path(), to.join(e.file_name()));
            if from.is_dir() {
                copy(&from, &to)?
            } else {
                fs::copy(&from, &to).map(drop)?
            }
        }
        Ok(())
    }
    for (name, a) in app.workers.iter().filter_map(|(name, w)| Some((name, w.assets.as_ref()?))) {
        let (from, to) = (assets(name, a, dir)?, to(name));
        // What was there from the last time may be gone since.
        let _ = fs::remove_dir_all(&to);
        copy(&from, &to).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    Ok(())
}

/// A binding that one of Cell's own modules makes out of the host and a name. It runs in the worker that has it.
fn wrapped(module: &str, name: &str) -> String {
    format!("wrapped = (moduleName = {}, innerBindings = [(name = \"host\", service = \"host\"), (name = \"name\", text = {})])", quote(module), quote(name))
}

fn binding(app: &App, worker: &str, name: &str, b: &Binding) -> String {
    let value = match b {
        Binding::Object(target) => {
            let (owner, class) = app.object(worker, target).expect("checked");
            format!("durableObjectNamespace = (className = {}, serviceName = {})", quote(class), quote(&format!("worker/{owner}")))
        }
        Binding::Worker(target) => format!("service = {}", quote(&reach(app, target))),
        Binding::Service(target) => format!("service = {}", quote(&format!("service/{target}"))),
        Binding::Bucket(bucket) => {
            let (name, r2) = match bucket {
                Bucket::Own(name) => (name, format!("host/bucket/{name}")),
                Bucket::Added(a) => (&a.name, format!("host/bucket/{}", at(a))),
            };
            format!("r2Bucket = {}", with_props(&r2, &json!({ "bucket": name })))
        }
        Binding::Job(name) => wrapped("cell:jobs", name),
        Binding::Folder(name) => wrapped("cell:folders", name),
        Binding::Queue(name) => format!("queue = {}", with_props("host/queues", &json!({ "queue": name }))),
        Binding::Topic(name) => format!("queue = {}", with_props("host/queues", &json!({ "topic": name }))),
        Binding::Added(a) => format!("service = {}", quote(&format!("host/added/{}", at(a)))),
        Binding::Extensions(point) => {
            format!("service = (name = {}, entrypoint = \"Extensions\")", quote(&format!("host/extensions/{point}")))
        }
        Binding::Offered(what) => format!("service = {}", quote(&format!("host/offered/{what}"))),
        Binding::Assets(_) => format!("service = (name = {}, entrypoint = \"AssetWorker\")", quote(&format!("assets/{worker}"))),
        Binding::Windows(_) => "service = (name = \"host/windows\", entrypoint = \"Windows\")".into(),
        Binding::Busy(_) => "service = (name = \"host/busy\", entrypoint = \"Busy\")".into(),
        // With no id, no other worker shares what it loaded, which may have been given more there. Code for which the
        // app names no outbound gets this worker's own network.
        Binding::Loader(_) => "workerLoader = ()".into(),
        Binding::Secret(s) => format!("fromEnvironment = {}", quote(&if s.hidden().is_some() { stand_in_variable(s.name()) } else { secret_variable(s.name()) })),
        Binding::Connection(to) => format!("fromEnvironment = {}", quote(&connection_variable(to))),
        Binding::App(to) => format!("service = {}", quote(&format!("host/app/{to}"))),
        Binding::Local(at) => format!("service = {}", quote(&format!("local/{at}"))),
        Binding::Key(service) => format!("fromEnvironment = {}", quote(&key_variable(service))),
        Binding::Setting(name) => format!("fromEnvironment = {}", quote(&setting_variable(name))),
        Binding::Value(v) => plain(v),
    };
    format!("(name = {}, {value})", quote(name))
}

/// What a list of sites and a worker's secrets need on the way out: a worker of Cell's own, if there is anything to do.
fn way_out(name: &str, w: &Worker) -> Option<String> {
    let parsed = |all: &[String]| all.iter().map(|s| Site::parse(s).expect("checked")).collect::<Vec<_>>();
    let mut keys: BTreeMap<&str, Vec<Site>> = Default::default();
    for k in w.bindings.values().filter_map(|b| if let Binding::Secret(s) = b { s.hidden() } else { None }) {
        keys.entry(&k.name).or_default().extend(parsed(&k.sites));
    }
    let sites = if let Network::Sites(all) = &w.network { Some(parsed(all)) } else { None };
    let links: BTreeSet<_> = w.bindings.values().filter_map(|b| if let Binding::Connection(to) = b { connections::service(to) } else { None }).map(|s| s.id).collect();
    if keys.is_empty() && links.is_empty() && sites.is_none() {
        return None;
    }
    let net = network(w);
    let json = |name: &str, value: Value| format!("(name = {}, json = {})", quote(name), quote(&value.to_string()));
    let mut bindings = vec![format!("(name = \"NET\", service = \"{net}\")"), json("KEYS", keys.iter().map(|(name, sites)| json!({ "name": name, "sites": sites })).collect())];
    bindings.extend(sites.iter().map(|s| json("SITES", json!(s))));
    for name in keys.keys() {
        bindings.push(format!("(name = {}, fromEnvironment = {})", quote(&format!("IS_{name}")), quote(&secret_variable(name))));
        bindings.push(format!("(name = {}, fromEnvironment = {})", quote(&format!("STAND_{name}")), quote(&stand_in_variable(name))));
    }
    // The key of an account isn't in here. It's asked for each time, so that taking it away from an app counts at once.
    if !links.is_empty() {
        let all = links.iter().map(|id| { let s = connections::service(id).expect("checked"); json!({ "id": s.id, "name": s.name, "sites": s.parsed() }) }).collect();
        bindings.extend([json("LINKS", all), "(name = \"HOST\", service = \"host\")".into(), format!("(name = \"ASKS\", fromEnvironment = {})", quote(ASKS_KEYS))]);
        bindings.extend(links.iter().map(|id| format!("(name = {}, fromEnvironment = {})", quote(&format!("LINK_{id}")), quote(&connection_variable(id)))));
    }
    // What a worker opens with connect() names no site that could be looked up in a list.
    let flags: &[&str] = if sites.is_none() { &["connect_pass_through"] } else { &[] };
    Some(format!(
        "    (name = {}, worker = (\n      modules = [(name = \".out.js\", esModule = embed \".out.js\")],\n      \
         compatibilityDate = \"2026-12-01\",\n      compatibilityFlags = {},\n      bindings = {},\n      globalOutbound = \"{}\",\n    )),\n",
        quote(&format!("host/out/{name}")),
        list(flags.iter().map(|f| quote(f))),
        list(bindings),
        if sites.is_none() { net } else { "network/none" },
    ))
}

fn network(w: &Worker) -> &'static str {
    match w.network {
        Network::Public | Network::Sites(_) => "internet",
        Network::All => "network/all",
        Network::None => "network/none",
    }
}

/// Lets an AbortSignal go along with a call to another worker.
const SIGNALS: &str = "enable_abortsignal_rpc";

/// The workerd config. Addresses and folders are left out: they are given when workerd starts.
fn config(app: &App, dir: &Path, gate: Option<&Gate>, wasm: &BTreeMap<&str, Vec<String>>) -> Result<String, String> {
    let date = quote(&app.compatibility_date);
    let mut s = String::from("# Made from app.json. Changes here are lost.\nusing Workerd = import \"/workerd/workerd.capnp\";\n\n");
    s += "const config :Workerd.Config = (\n  services = [\n";
    for (name, w) in &app.workers {
        if let Some(a) = &w.assets {
            let (folder, mut how) = (assets(name, a, dir)?, a.theirs());
            for (key, file) in [("headers", "_headers"), ("redirects", "_redirects"), ("ignore", ".assetsignore")] {
                if let Ok(text) = fs::read_to_string(folder.join(file)) {
                    how[key] = text.into();
                }
            }
            let then = if w.main.is_empty() {
                format!("compatibilityDate = {date}, compatibilityFlags = {}", list(w.compatibility_flags.iter().map(|f| quote(f))))
            } else {
                format!("userWorker = {}", quote(&format!("worker/{name}")))
            };
            // The supervisor puts a link to the folder there.
            let at = quote(&format!("assets/{name}"));
            writeln!(s, "    (name = {at}, assets = (path = {at}, config = {}, {then})),", quote(&how.to_string())).unwrap();
            if w.main.is_empty() {
                continue;
            }
        }
        writeln!(s, "    (name = {}, worker = (", quote(&format!("worker/{name}"))).unwrap();
        // The first one is the worker itself.
        let script = quote(&format!("{name}.js"));
        let others = wasm.get(name.as_str()).into_iter().flatten().map(|file| format!("(name = {0}, wasm = embed {0})", quote(file)));
        writeln!(s, "      modules = {},", list(std::iter::once(format!("(name = {script}, esModule = embed {script})")).chain(others))).unwrap();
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
        if w.classes().next().is_some() {
            let spaces = w.classes().map(|(class, o)| {
                let container = o.container.as_ref().map_or(String::new(), |c| {
                    let tag = |image| quote(&engine::tag(&app.id, name, class, image));
                    let images = c.images.keys().map(|i| format!("(name = {}, image = {})", quote(i), tag(Some(i))));
                    let usual = c.image.as_ref().map_or(String::new(), |_| format!("imageName = {}, ", tag(None)));
                    format!(", container = ({usual}images = {})", list(images))
                });
                format!("(className = {}, {KEY}{}\", enableSql = true{container})", quote(class), app.storage_key(name, class))
            });
            writeln!(s, "      durableObjectNamespaces = {},", list(spaces)).unwrap();
            writeln!(s, "      durableObjectStorage = (localDisk = \"objects\"),").unwrap();
            if let Some(Gate { socket, session, .. }) = gate.filter(|_| w.classes().any(|(_, o)| o.container.is_some())) {
                writeln!(
                    s,
                    "      containerEngine = (localDocker = (socketPath = {}, sessionId = {}, containerEgressInterceptorImage = {})),",
                    quote(&format!("unix:{}", socket.display())),
                    quote(session),
                    quote(engine::SIDECAR),
                )
                .unwrap();
            }
        }
        let out = way_out(name, w);
        let to = if out.is_some() { format!("host/out/{name}") } else { network(w).to_owned() };
        writeln!(s, "      globalOutbound = {},", quote(&to)).unwrap();
        s += "    )),\n";
        s.extend(out);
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
    let mut gate = vec!["(name = \"TOKEN\", fromEnvironment = \"HOST_TOKEN\")".to_owned(), service("APP", &reach(app, app.entry()))];
    if app.access == Access::Local {
        gate.push(text("OPEN", "yes"));
    }
    if !app.public.is_empty() {
        gate.push(format!("(name = \"PUBLIC\", json = {})", quote(&json!(app.public).to_string())));
    }
    gate.extend(app.callable().iter().map(|w| service(&format!("call/{w}"), &reach(app, w))));
    gate.extend(app.kinds.values().filter_map(|k| k.bucket.as_ref()).map(|b| service(&format!("call/{}", bucket_call(b)), &format!("host/files/{b}"))));
    gate.extend(app.handlers().iter().map(|w| service(&format!("on/{w}"), &format!("worker/{w}"))));
    if app.says_busy() {
        gate.push(service("BUSY", "host/busy"));
    }
    if app.has_queues() {
        gate.push(service("QUEUES", "host/queues"));
        gate.extend(app.shares().map(|t| format!("(name = {}, service = {})", quote(&format!("call/{}", topic_call(t))), with_props("host/queues", &json!({ "shared": t })))));
    }
    // Only with this can one worker call another's scheduled().
    host("gate", ".gate.js", if app.handlers().is_empty() { &[] } else { &["service_binding_extra_handlers"] }, gate);
    let added = app.added();
    for a in added.iter().map(|(a, _)| a).collect::<BTreeSet<_>>() {
        host(&format!("host/added/{}", at(a)), ".added.js", &[], vec![service("HOST", "host"), text("AT", &at(a))]);
    }
    if app.uses_windows() {
        host("host/windows", ".windows.js", &[], vec![service("HOST", "host")]);
    }
    if app.says_busy() {
        host("host/busy", ".busy.js", &[], Vec::new());
    }
    for point in app.points() {
        host(&format!("host/extensions/{point}"), ".extensions.js", &[SIGNALS], vec![service("HOST", "host"), text("POINT", point)]);
    }
    for what in app.uses() {
        host(&format!("host/offered/{what}"), ".offered.js", &[], vec![service("HOST", "host"), text("NAME", what)]);
    }
    for (id, what) in app.asks() {
        let to = format!("{id}/{what}");
        host(&format!("host/app/{to}"), ".asks.js", &[], vec![service("HOST", "host"), text("TO", &to)]);
    }
    for text in app.addresses() {
        let at = Address::parse(text)?;
        // Many programs answer only to their own name, so that no site can lead a browser to them.
        let options = format!("(injectRequestHeaders = [(name = \"Host\", value = {})])", quote(&at.to_string()));
        let host = at.host.trim_matches(['[', ']']);
        let how = if at.https { format!("https = (options = {options}, tlsOptions = (trustBrowserCas = true), certificateHost = {})", quote(host)) } else { format!("http = {options}") };
        writeln!(s, "    (name = {}, external = (address = {}, {how})),", quote(&format!("local/{text}")), quote(&format!("{}:{}", at.host, at.port))).unwrap();
    }
    if app.has_queues() {
        let mut bindings: Vec<_> = app.queues.values().filter_map(|q| q.consumer.as_ref()).collect::<BTreeSet<_>>().into_iter().map(|w| service(&format!("on/{w}"), &format!("worker/{w}"))).collect();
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
    for (name, service) in &app.services {
        let speaks = if service.container.as_ref().is_some_and(|c| c.protocol == Protocol::Tcp) { "tcp" } else { "http" };
        if service.container.as_ref().is_some_and(|c| c.port.is_none()) {
            continue;
        }
        writeln!(s, "    (name = {}, external = ({speaks} = ())),", quote(&format!("service/{name}"))).unwrap();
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
    s += "    (name = \"internet\", network = (allow = [\"public\"], tlsOptions = (trustBrowserCas = true))),\n";
    s += "    (name = \"network/all\", network = (allow = [\"public\", \"private\"], tlsOptions = (trustBrowserCas = true))),\n";
    // Not a network that allows nobody: workerd looks a name up before it turns the address away, and that alone can carry
    // something out.
    s += "    (name = \"network/none\", worker = (\n      modules = [(name = \"none.js\", esModule = \"export default { fetch() { throw new Error('this worker has no network') } }\")],\n      compatibilityDate = \"2026-12-01\",\n    )),\n";
    if app.has_objects() {
        s += "    (name = \"objects\", disk = (writable = true)),\n";
    }
    s += "  ],\n  sockets = [(name = \"main\", http = (), service = \"gate\")],\n";
    let modules: Vec<_> = [("cell:jobs", ".jobs.js", !app.jobs.is_empty()), ("cell:folders", ".folders.js", !app.folders.is_empty()), ("cell:whole", ".whole.js", !app.jobs.is_empty() || !app.folders.is_empty())]
        .into_iter()
        .filter(|(.., used)| *used)
        .map(|(name, file, _)| format!("(name = {}, internal = true, esModule = embed {})", quote(name), quote(file)))
        .collect();
    if !modules.is_empty() {
        writeln!(s, "  extensions = [(modules = {})],", list(modules)).unwrap();
    }
    s += ");\n";
    Ok(s)
}

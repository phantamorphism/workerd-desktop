//! `app.json`: what an app is made of.

use std::collections::BTreeMap;
use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const FILE: &str = "app.json";

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct App {
    #[serde(rename = "$schema", default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    /// Names the app's data and secrets, so it never changes once people use the app.
    pub id: String,
    pub name: String,
    /// What it does, in a sentence. The marketplace shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// For a published app, like 1.2.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// For the marketplace and a published app: a square PNG, 1024 pixels wide or more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The worker that answers the app's windows. Not needed when there is only one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    pub compatibility_date: String,
    pub workers: BTreeMap<String, Worker>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub windows: BTreeMap<String, Window>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub services: BTreeMap<String, Service>,
    /// A fixed port. Without one, the app gets a free port and keeps it between runs if it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default)]
    pub access: Access,
    /// The points where extensions can add something to this app.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepts: Vec<String>,
    /// What extensions of this app can call: a name for each, and the worker that answers.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub offers: BTreeMap<String, String>,
    /// Makes this an extension of another app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extends: Option<Extends>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Extends {
    /// The id of the app that this extends.
    pub app: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adds: Vec<Addition>,
}

/// One thing that an extension adds.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Addition {
    /// The point it's added to, from the other app's `accepts`.
    pub to: String,
    /// The worker of this extension that answers for it.
    pub worker: String,
    /// What the other app wants to know about it, such as a title. That app says what goes here.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub info: Value,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Access {
    /// Only the app's own windows.
    #[default]
    Windows,
    /// Anything running on this computer.
    Local,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Worker {
    pub main: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compatibility_flags: Vec<String>,
    /// Durable Object classes that this worker exports. Each has its own SQLite storage.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub objects: BTreeMap<String, Object>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bindings: BTreeMap<String, Binding>,
    #[serde(default)]
    pub network: Network,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Object {
    /// What the stored data is filed under. Set it before renaming a worker or a class, to the old
    /// `<worker>.<Class>`, or the renamed class starts empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_key: Option<String>,
    /// Gives each object of this class a Linux container of its own, as `ctx.container`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<Container>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Container {
    /// The images that it can start, by the names they have in `ctx.container.images`.
    pub images: BTreeMap<String, Image>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Image {
    /// A Dockerfile in the app's folder. The folder that it's in is what it can copy from.
    pub dockerfile: String,
}

/// What a worker's `fetch()` may reach.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Network {
    #[default]
    Public,
    /// The public internet, this computer and the local network.
    All,
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Binding {
    /// A Durable Object class: `Class`, or `worker.Class` for another worker's.
    Object(String),
    /// Another worker of this app.
    Worker(String),
    /// A native service of this app.
    Service(String),
    /// A secret, by the name it is stored under.
    Secret(String),
    /// What extensions add at one of this app's points.
    Extensions(String),
    /// Something that the app this one extends offers it.
    Offered(String),
    /// This app's own windows, to open and control: always `true`.
    Windows(bool),
    /// A plain value. Text arrives as a string, anything else as parsed JSON.
    Value(Value),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Window {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default = "root", skip_serializing_if = "is_root")]
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Whether it opens with the app.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub open: bool,
}

/// A native program that runs beside workerd and answers HTTP on a Unix socket.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Service {
    /// The program and its arguments. The socket's path is added at the end.
    pub command: Vec<String>,
    /// The worker that takes its place on Cloudflare, where native programs don't run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloudflare: Option<Worker>,
}

fn root() -> String { "/".into() }
fn is_root(s: &String) -> bool { s == "/" }
fn yes() -> bool { true }
fn is_yes(b: &bool) -> bool { *b }

/// A path inside the app, and not another site's address.
pub fn is_path(s: &str) -> bool {
    s.starts_with('/') && !s.starts_with("//") && !s.starts_with("/\\")
}
pub fn is_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}
fn is_identifier(s: &str) -> bool {
    !s.starts_with(|c: char| c.is_ascii_digit())
        && !s.is_empty()
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}
pub fn is_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s.split('.').all(|p| {
            !p.is_empty() && p.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
}

impl App {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let file = dir.join(FILE);
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut input = serde_json::Deserializer::from_str(text);
        let app: Self = serde_path_to_error::deserialize(&mut input).map_err(|e| {
            let at = e.path().to_string();
            if at == "." { format!("{FILE}: {}", e.inner()) } else { format!("{FILE}, {at}: {}", e.inner()) }
        })?;
        input.end().map_err(|e| format!("{FILE}: {e}"))?;
        app.check().map_err(|(at, why)| format!("{FILE}, {at}: {why}"))?;
        Ok(app)
    }

    /// The worker that answers the app's windows.
    pub fn entry(&self) -> &str {
        self.entry.as_ref().or_else(|| self.workers.keys().next()).map_or("", String::as_str)
    }

    pub fn uses_windows(&self) -> bool {
        self.workers.values().any(|w| w.bindings.values().any(|b| matches!(b, Binding::Windows(_))))
    }

    fn bound(&self) -> impl Iterator<Item = &Binding> {
        self.workers.values().flat_map(|w| w.bindings.values())
    }

    /// The points whose extensions a worker asks for.
    pub fn points(&self) -> Vec<&str> {
        let mut all: Vec<_> = self.bound().filter_map(|b| if let Binding::Extensions(p) = b { Some(p.as_str()) } else { None }).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// What this extension calls of the app it extends.
    pub fn uses(&self) -> Vec<&str> {
        let mut all: Vec<_> = self.bound().filter_map(|b| if let Binding::Offered(n) = b { Some(n.as_str()) } else { None }).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// Whether any worker calls the host.
    pub fn calls_host(&self) -> bool {
        self.uses_windows() || !self.points().is_empty() || !self.uses().is_empty()
    }

    /// The workers that other apps can reach, through the host.
    pub fn callable(&self) -> Vec<&str> {
        let added = self.extends.iter().flat_map(|e| e.adds.iter().map(|a| a.worker.as_str()));
        let mut all: Vec<_> = self.offers.values().map(String::as_str).chain(added).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// Every container image, with where in app.json it is.
    pub fn images(&self) -> Vec<(String, &str, &Image)> {
        let mut all = Vec::new();
        for (name, w) in &self.workers {
            for (class, o) in &w.objects {
                for (image, spec) in o.container.iter().flat_map(|c| &c.images) {
                    all.push((format!("{FILE}, workers.{name}.objects.{class}.container.images.{image}"), image.as_str(), spec));
                }
            }
        }
        all
    }

    /// The names of every secret that a worker asks for.
    pub fn secrets(&self) -> Vec<String> {
        let mut names: Vec<_> = self
            .workers
            .values()
            .flat_map(|w| w.bindings.values())
            .filter_map(|b| match b {
                Binding::Secret(name) => Some(name.clone()),
                _ => None,
            })
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// Splits an object binding into its worker and class.
    pub fn object<'a>(&'a self, from: &'a str, target: &'a str) -> Option<(&'a str, &'a str)> {
        let (worker, class) = target.split_once('.').unwrap_or((from, target));
        self.workers.get(worker)?.objects.contains_key(class).then_some((worker, class))
    }

    /// The JSON Schema of app.json, which editors use for completion.
    pub fn json_schema() -> String {
        let schema = schemars::schema_for!(Self);
        serde_json::to_string_pretty(&schema).expect("a schema is plain data") + "\n"
    }

    fn check(&self) -> Result<(), (String, String)> {
        let err = |at: String, why: String| Err((at, why));
        if !is_id(&self.id) {
            return err("id".into(), "use lower-case letters, digits, dots and dashes, like dev.example.notes".into());
        }
        let date = self.compatibility_date.as_bytes();
        if date.len() != 10 || !date.iter().enumerate().all(|(i, b)| if i == 4 || i == 7 { *b == b'-' } else { b.is_ascii_digit() }) {
            return err("compatibilityDate".into(), "use a date like 2026-12-01".into());
        }
        if let Some(v) = &self.version
            && (v.split('.').count() != 3 || !v.split('.').all(|n| n.parse::<u16>().is_ok()))
        {
            return err("version".into(), "use three numbers, like 1.2.0".into());
        }
        if self.workers.is_empty() {
            return err("workers".into(), "an app needs at least one worker".into());
        }
        match &self.entry {
            None if self.workers.len() > 1 => {
                return err("entry".into(), "say which worker answers the windows".into());
            }
            Some(e) if !self.workers.contains_key(e) => return err("entry".into(), format!("there is no worker \"{e}\"")),
            _ => {}
        }
        for (name, w) in &self.workers {
            if !is_name(name) {
                return err(format!("workers.{name}"), "use letters, digits, - and _ in a worker's name".into());
            }
            self.check_worker(name, w, &format!("workers.{name}"))?;
        }
        let mut keys = std::collections::HashMap::new();
        for (name, w) in &self.workers {
            for class in w.objects.keys() {
                let at = format!("workers.{name}.objects.{class}");
                let key = self.storage_key(name, class);
                if !key.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) || key.starts_with('.') {
                    return err(at, "use letters, digits, dots, - and _ in storageKey".into());
                }
                if let Some(other) = keys.insert(key, at.clone()) {
                    return err(at, format!("it has the same storage as {other}"));
                }
            }
        }
        for (name, s) in &self.services {
            let at = format!("services.{name}");
            if !is_name(name) {
                return err(at, "use letters, digits, - and _ in a service's name".into());
            }
            if s.command.first().is_none_or(String::is_empty) {
                return err(format!("{at}.command"), "name the program to start".into());
            }
            if let Some(w) = &s.cloudflare {
                self.check_worker(name, w, &format!("{at}.cloudflare"))?;
                if !w.objects.is_empty() || w.bindings.values().any(|b| matches!(b, Binding::Service(_))) {
                    return err(format!("{at}.cloudflare"), "it can't have Durable Objects or call a native service".into());
                }
            }
        }
        if let Some(point) = self.accepts.iter().find(|p| !is_name(p)) {
            return err("accepts".into(), format!("use letters, digits, - and _ in a point's name, not \"{point}\""));
        }
        for (name, worker) in &self.offers {
            let at = format!("offers.{name}");
            if !is_name(name) {
                return err(at, "use letters, digits, - and _ in the name".into());
            }
            if !self.workers.contains_key(worker) {
                return err(at, format!("there is no worker \"{worker}\""));
            }
        }
        if let Some(e) = &self.extends {
            if !is_id(&e.app) || e.app == self.id {
                return err("extends.app".into(), "give the id of the other app".into());
            }
            for (i, a) in e.adds.iter().enumerate() {
                if !is_name(&a.to) {
                    return err(format!("extends.adds[{i}].to"), "name a point that the other app accepts".into());
                }
                if !self.workers.contains_key(&a.worker) {
                    return err(format!("extends.adds[{i}].worker"), format!("there is no worker \"{}\"", a.worker));
                }
            }
        }
        for (name, w) in &self.windows {
            let at = format!("windows.{name}");
            if !is_name(name) {
                return err(at, "use letters, digits, - and _ in a window's name".into());
            }
            if !is_path(&w.path) {
                return err(format!("{at}.path"), "start the path with one /".into());
            }
        }
        Ok(())
    }

    fn check_worker(&self, name: &str, w: &Worker, at: &str) -> Result<(), (String, String)> {
        let err = |at: String, why: String| Err((at, why));
        if w.main.is_empty() {
            return err(format!("{at}.main"), "name the worker's script".into());
        }
        if let Some(class) = w.objects.keys().find(|c| !is_identifier(c)) {
            return err(format!("{at}.objects.{class}"), "this isn't a class name".into());
        }
        for (class, c) in w.objects.iter().filter_map(|(n, o)| Some((n, o.container.as_ref()?))) {
            let at = format!("{at}.objects.{class}.container");
            if c.images.is_empty() {
                return err(format!("{at}.images"), "name at least one image".into());
            }
            if let Some(name) = c.images.keys().find(|n| !is_id(n)) {
                return err(format!("{at}.images.{name}"), "use lower-case letters, digits and dashes in an image's name".into());
            }
            if w.network == Network::None {
                return err(at, "\"network\": \"none\" doesn't hold for a container, so a worker can't have both".into());
            }
        }
        for (key, b) in &w.bindings {
            let at = format!("{at}.bindings.{key}");
            if !is_identifier(key) {
                return err(at, "use letters, digits and _ in a binding's name".into());
            }
            match b {
                Binding::Object(t) if self.object(name, t).is_none() => {
                    return err(at, format!("no worker lists the object \"{t}\""));
                }
                Binding::Worker(t) if !self.workers.contains_key(t) => {
                    return err(at, format!("there is no worker \"{t}\""));
                }
                Binding::Service(t) if !self.services.contains_key(t) => {
                    return err(at, format!("there is no service \"{t}\""));
                }
                Binding::Extensions(t) if !self.accepts.contains(t) => {
                    return err(at, format!("\"accepts\" doesn't list the point \"{t}\""));
                }
                Binding::Offered(_) if self.extends.is_none() => {
                    return err(at, "only an extension is offered something. Add \"extends\" to say what this extends".into());
                }
                Binding::Offered(t) if !is_name(t) => return err(at, "name what the other app offers".into()),
                Binding::Windows(false) => return err(at, "use true, or take the binding out".into()),
                Binding::Secret(t) if !is_identifier(t) => {
                    return err(at, "use letters, digits and _ in a secret's name".into());
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub fn storage_key(&self, worker: &str, class: &str) -> String {
        self.workers[worker].objects[class].storage_key.clone().unwrap_or_else(|| format!("{worker}.{class}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(patch: &str) -> Result<App, String> {
        let mut app: Value = serde_json::from_str(
            r#"{"id":"dev.example.a","name":"A","compatibilityDate":"2026-12-01","workers":{"web":{"main":"web.js","objects":{"Notes":{}},"bindings":{}}}}"#,
        )
        .unwrap();
        fn merge(into: &mut Value, from: Value) {
            match (into, from) {
                (Value::Object(a), Value::Object(b)) => b.into_iter().for_each(|(k, v)| merge(a.entry(k).or_insert(Value::Null), v)),
                (a, b) => *a = b,
            }
        }
        merge(&mut app, serde_json::from_str(patch).unwrap());
        App::parse(&app.to_string())
    }

    #[test]
    fn the_schema_file_is_current() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app.schema.json");
        if std::env::var_os("UPDATE_SCHEMA").is_some() {
            std::fs::write(&file, App::json_schema()).unwrap();
        }
        assert!(std::fs::read_to_string(&file).unwrap() == App::json_schema(), "run: npm run schema");
    }

    #[test]
    fn a_mistake_names_its_field() {
        for (patch, expected) in [
            (r#"{"wrokers":{}}"#, "unknown field `wrokers`"),
            (r#"{"id":"My App"}"#, "app.json, id:"),
            (r#"{"workers":{"web":{"mian":"x"}}}"#, "app.json, workers.web.mian: unknown field"),
            (r#"{"workers":{"web":{"bindings":{"N":{"object":"Nope"}}}}}"#, "app.json, workers.web.bindings.N: no worker lists the object \"Nope\""),
            (r#"{"workers":{"web":{"bindings":{"N":{"worker":"api"}}}}}"#, "there is no worker \"api\""),
            (r#"{"workers":{"api":{"main":"b.js"}}}"#, "app.json, entry:"),
            (r#"{"workers":{"web":{"network":"some"}}}"#, "app.json, workers.web.network: unknown variant"),
            (r#"{"windows":{"main":{"path":"//evil.example"}}}"#, "app.json, windows.main.path:"),
            (r#"{"workers":{"web":{"objects":{"B":{"storageKey":"web.Notes"}}}}}"#, "same storage as"),
            (r#"{"workers":{"web":{"objects":{"B":{"storageKey":"../x"}}}}}"#, "in storageKey"),
            (r#"{"workers":{"web":{"objects":{"Notes":{"container":{"images":{}}}}}}}"#, "app.json, workers.web.objects.Notes.container.images: name at least one"),
            (r#"{"workers":{"web":{"network":"none","objects":{"Notes":{"container":{"images":{"base":{"dockerfile":"Dockerfile"}}}}}}}}"#, "app.json, workers.web.objects.Notes.container: \"network\""),
            (r#"{"version":"1.2"}"#, "app.json, version:"),
            (r#"{"services":{"v":{"command":["x"],"cloudflare":{"main":"v.ts","bindings":{"K":{"worker":"api"}}}}}}"#, "app.json, services.v.cloudflare.bindings.K: there is no worker"),
            (r#"{"accepts":["a b"]}"#, "app.json, accepts:"),
            (r#"{"offers":{"all":"api"}}"#, "app.json, offers.all: there is no worker \"api\""),
            (r#"{"workers":{"web":{"bindings":{"X":{"extensions":"page"}}}}}"#, "app.json, workers.web.bindings.X: \"accepts\" doesn't list"),
            (r#"{"workers":{"web":{"bindings":{"X":{"offered":"all"}}}}}"#, "only an extension is offered something"),
            (r#"{"extends":{"app":"dev.example.a"}}"#, "app.json, extends.app:"),
            (r#"{"extends":{"app":"dev.example.b","adds":[{"to":"page","worker":"api"}]}}"#, "app.json, extends.adds[0].worker: there is no worker"),
        ] {
            let e = with(patch).unwrap_err();
            assert!(e.contains(expected), "{patch}\n  gave {e}\n  not  {expected}");
        }
    }

    #[test]
    fn objects_of_another_worker_can_be_bound() {
        let app = with(r#"{"entry":"web","workers":{"api":{"main":"b.js","bindings":{"N":{"object":"web.Notes"}}}}}"#).unwrap();
        assert_eq!(app.object("api", "web.Notes"), Some(("web", "Notes")));
        assert_eq!(app.object("api", "Notes"), None);
    }
}

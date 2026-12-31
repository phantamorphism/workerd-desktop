//! Turns an app into Wrangler projects, one for each of its workers, with the same bundled code that
//! runs on the desktop.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde::Serialize;
use serde_json::{Value, json};

use crate::build;
use crate::config::{Access, App, Binding, FILE, Network, Worker};

#[derive(Debug, Serialize)]
pub struct Project {
    /// The Wrangler config of each Worker, in the order to deploy them.
    pub configs: Vec<String>,
    /// The Worker that people open.
    pub entry: String,
    /// The secrets that each config needs.
    pub secrets: BTreeMap<String, Vec<String>>,
    /// What's different there.
    pub notes: Vec<String>,
}

struct Script {
    config: Value,
    needs: BTreeSet<String>,
}

pub fn write(dir: &Path, out: &Path, esbuild: &Path) -> Result<Project, String> {
    let app = App::load(dir)?;
    if let Some(e) = &app.extends {
        return Err(format!("{} is an extension of {}. Apps are deployed without extensions", app.name, e.app));
    }
    let io = |e: std::io::Error| format!("{}: {e}", out.display());
    fs::create_dir_all(out).map_err(io)?;
    // From the id and not the name, so that a deploy doesn't land on a Worker you already have.
    let base = app.id.replace('.', "-");
    let script = |name: &str| if name == app.entry() { base.clone() } else { format!("{base}-{}", name.to_ascii_lowercase().replace('_', "-")) };
    let host = format!("{base}-host");

    let mut scripts: BTreeMap<String, Script> = BTreeMap::new();
    let mut notes = Vec::new();
    let mut add = |name: String, made: Script| {
        if name.len() > 63 {
            return Err(format!("{name} is too long for a Worker's name. Use a shorter id in {FILE}"));
        }
        match scripts.insert(name.clone(), made) {
            Some(_) => Err(format!("two workers or services would both be called {name}")),
            None => Ok(()),
        }
    };
    for (name, w) in &app.workers {
        let script_name = script(name);
        build::worker(&app, dir, name, &out.join(format!("{script_name}.js")), esbuild)?;
        for class in w.objects.keys() {
            let key = app.storage_key(name, class);
            if key != format!("{name}.{class}") {
                notes.push(format!("{name}.{class} was called {key} before. If that is deployed already, add the rename to \"exports\" first, or it starts empty."));
            }
        }
        let mut made = config(&app, name, w, &script_name, &script, &host);
        containers(w, dir, &script_name, &mut made.config)?;
        add(script_name.clone(), made)?;
    }
    if !app.images().is_empty() {
        notes.push("Containers need a paid Workers plan and an image for linux/amd64, and Docker running when you deploy. Their files are gone when they stop.".into());
    }
    for (name, s) in &app.services {
        let Some(w) = &s.cloudflare else {
            return Err(format!("{FILE}, services.{name}: a native program can't run there. Add \"cloudflare\", a worker that takes its place"));
        };
        let script_name = script(name);
        build::bundle(esbuild, dir, &w.main, &out.join(format!("{script_name}.js")))?;
        add(script_name.clone(), config(&app, name, w, &script_name, &script, &host))?;
        notes.push(format!("{} answers in place of the native service {name}.", w.main));
    }
    if app.uses_windows() || !app.points().is_empty() {
        fs::write(out.join(format!("{host}.js")), include_str!("../../../packages/sdk/cloudflare.js")).map_err(io)?;
        let config = json!({
            "name": host, "main": format!("{host}.js"), "no_bundle": true, "compatibility_date": app.compatibility_date,
            "workers_dev": false, "preview_urls": false, "secrets": { "required": [] },
        });
        add(host.clone(), Script { config, needs: BTreeSet::new() })?;
        notes.push("There are no app windows or extensions: those calls answer false or nothing.".into());
    }
    if app.workers.values().any(|w| w.network != Network::Public) {
        notes.push("\"network\" in app.json doesn't hold there: every Worker can reach the internet.".into());
    }
    if app.access == Access::Windows {
        notes.push("On the desktop only the app's own windows can call it. There, anyone with its address can, unless you put something like Cloudflare Access in front.".into());
    }

    let mut secrets = BTreeMap::new();
    for (name, s) in &scripts {
        fs::write(out.join(format!("{name}.jsonc")), format!("{:#}\n", s.config)).map_err(io)?;
        if let Some(names) = s.config["secrets"]["required"].as_array().filter(|n| !n.is_empty()) {
            secrets.insert(format!("{name}.jsonc"), names.iter().filter_map(|n| n.as_str().map(str::to_owned)).collect());
        }
    }
    let (configs, circle) = order(&scripts);
    if circle {
        notes.push("Some workers call each other in a circle. The first deploy of one of them fails until the other exists: deploy it once without that binding.".into());
    }
    Ok(Project { configs: configs.iter().map(|n| format!("{n}.jsonc")).collect(), entry: base, secrets, notes })
}

fn config(app: &App, name: &str, w: &Worker, script_name: &str, script: &impl Fn(&str) -> String, host: &str) -> Script {
    let (mut objects, mut services, mut vars, mut secrets) = (Vec::new(), Vec::new(), serde_json::Map::new(), Vec::new());
    let mut needs = BTreeSet::new();
    for (key, b) in &w.bindings {
        let mut service = |to: String, entrypoint: Option<&str>| {
            let mut s = json!({ "binding": key, "service": to });
            if let Some(e) = entrypoint {
                s["entrypoint"] = e.into();
            }
            needs.insert(to);
            services.push(s);
        };
        match b {
            Binding::Object(target) => {
                let (owner, class) = app.object(name, target).expect("checked");
                let mut o = json!({ "name": key, "class_name": class });
                if owner != name {
                    o["script_name"] = script(owner).into();
                    needs.insert(script(owner));
                }
                objects.push(o);
            }
            Binding::Worker(target) | Binding::Service(target) => service(script(target), None),
            Binding::Windows(_) => service(host.to_owned(), Some("Windows")),
            Binding::Extensions(_) => service(host.to_owned(), Some("Extensions")),
            Binding::Offered(_) => unreachable!("only extensions have these"),
            // The same name in env, so the code reads it the same way.
            Binding::Secret(_) => secrets.push(key.clone()),
            Binding::Value(v) => drop(vars.insert(key.clone(), v.clone())),
        }
    }
    needs.remove(script_name);
    let mut config = json!({
        "name": script_name, "main": format!("{script_name}.js"), "no_bundle": true, "compatibility_date": app.compatibility_date,
        "workers_dev": name == app.entry(), "preview_urls": false,
    });
    let mut set = |key: &str, value: Value, empty: bool| {
        if !empty {
            config[key] = value;
        }
    };
    set("compatibility_flags", json!(w.compatibility_flags), w.compatibility_flags.is_empty());
    set("durable_objects", json!({ "bindings": objects }), objects.is_empty());
    let exports: BTreeMap<_, _> = w.objects.keys().map(|c| (c, json!({ "type": "durable-object", "storage": "sqlite" }))).collect();
    set("exports", json!(exports), exports.is_empty());
    set("services", json!(services), services.is_empty());
    // Also when there are none: without the list, `wrangler dev` gives every Worker all of .dev.vars.
    set("secrets", json!({ "required": secrets }), false);
    let none = vars.is_empty();
    set("vars", Value::Object(vars), none);
    Script { config, needs }
}

/// The containers of a Worker's objects. Each class names its own, and Wrangler builds the images.
fn containers(w: &Worker, dir: &Path, script_name: &str, config: &mut Value) -> Result<(), String> {
    let dir = dir.canonicalize().map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut all = Vec::new();
    for (class, c) in w.objects.iter().filter_map(|(n, o)| Some((n, o.container.as_ref()?))) {
        let name = format!("{script_name}-{}", class.to_ascii_lowercase());
        let images: BTreeMap<_, _> = c.images.iter().map(|(n, i)| (n, json!({ "dockerfile": dir.join(&i.dockerfile) }))).collect();
        config["exports"][class]["container"] = name.clone().into();
        all.push(json!({ "name": name, "scheduling_policy": "durable_object", "images": images }));
    }
    if !all.is_empty() {
        config["containers"] = all.into();
    }
    Ok(())
}

/// Each script after the ones it needs. Also says whether some need each other.
fn order(scripts: &BTreeMap<String, Script>) -> (Vec<String>, bool) {
    let (mut done, mut circle) = (Vec::new(), false);
    while done.len() < scripts.len() {
        let left = || scripts.iter().filter(|(n, _)| !done.contains(n));
        let next = left().find(|(_, s)| s.needs.iter().all(|n| done.contains(&n)));
        circle |= next.is_none();
        let (name, _) = next.or_else(|| left().next()).expect("some are left");
        done.push(name);
    }
    (done.into_iter().cloned().collect(), circle)
}

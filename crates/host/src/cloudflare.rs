//! Turns an app into Wrangler projects, one for each of its workers, with the same bundled code that
//! runs on the desktop.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde::Serialize;
use serde_json::{Value, json};

use crate::connections;
use crate::build;
use crate::config::{Access, App, Binding, Bucket, Container, FILE, Image, Network, State, Worker};

#[derive(Debug, Serialize)]
pub struct Project {
    /// The Wrangler config of each Worker, in the order to deploy them.
    pub configs: Vec<String>,
    /// The Worker that people open.
    pub entry: String,
    /// The secrets that each config needs.
    pub secrets: BTreeMap<String, Vec<String>>,
    /// The R2 buckets to make before the first deploy.
    pub buckets: Vec<String>,
    /// The queues to make before the first deploy.
    pub queues: Vec<String>,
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
    if !app.kinds.is_empty() {
        return Err(format!("{} is an extension of Cell. Apps are deployed without extensions", app.name));
    }
    for (name, w) in &app.workers {
        if let Some((key, _)) = w.bindings.iter().find(|(_, b)| matches!(b, Binding::Added(_))) {
            return Err(format!("{FILE}, workers.{name}.bindings.{key}: what an extension of Cell adds isn't there, except buckets"));
        }
    }
    if let Some((name, q)) = app.queues.iter().find(|(_, q)| q.topic.as_ref().is_some_and(|t| t.contains('/'))) {
        return Err(format!("{FILE}, queues.{name}.topic: {} belongs to another app, and apps can't follow each other's topics there", q.topic.as_deref().unwrap_or_default()));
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
    build::clear_wasm(out);
    // By the script that imports them.
    let mut wasm: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, w) in &app.workers {
        let script_name = script(name);
        if !w.main.is_empty() {
            let made = build::worker(&app, dir, name, &out.join(format!("{script_name}.js")), esbuild, None)?;
            wasm.insert(script_name.clone(), made.wasm);
        }
        for (class, _) in w.classes() {
            let key = app.storage_key(name, class);
            if key != format!("{name}.{class}") {
                notes.push(format!("{name}.{class} was called {key} before. If that is deployed already, it starts empty there. Where only the class has another name, say so with \"state\": \"renamed\" in place of storageKey."));
            }
        }
        for (class, _) in w.former().filter(|(_, o)| o.state == State::Deleted) {
            notes.push(format!("Deploying {script_name}.jsonc deletes all that the class {class} has stored there, right away and for good."));
        }
        let mut made = config(&app, name, w, &script_name, &script, &host);
        containers(w, dir, &script_name, &mut made.config)?;
        // A class from another Worker comes in two steps: this one says that it expects it, and then the other lets go.
        let comes: Vec<_> = app.workers.iter().flat_map(|(from, w)| w.former().filter(|(class, o)| o.transferred_to.as_ref() == Some(name) && app.object(name, class).is_some()).map(move |(class, _)| (from, class))).collect();
        if !comes.is_empty() {
            let mut first = made.config.clone();
            for (from, class) in &comes {
                first["exports"][class] = json!({ "type": "durable-object", "state": "expecting-transfer", "storage": "sqlite", "transfer_from": script(from) });
                if let Some(all) = first["durable_objects"]["bindings"].as_array_mut() {
                    all.retain(|b| b["class_name"] != **class || b["script_name"].is_string());
                }
                made.needs.insert(script(from));
            }
            fs::write(out.join(format!("{script_name}.transfer.jsonc")), format!("{first:#}\n")).map_err(io)?;
            notes.push(format!("{} moved to {name}. If that's deployed already in the other Worker, run `npx wrangler deploy -c {script_name}.transfer.jsonc` once before the others. It says that {script_name} expects the data.", comes.iter().map(|(from, class)| format!("{from}.{class}")).collect::<Vec<_>>().join(" and ")));
        }
        add(script_name.clone(), made)?;
    }
    for (worker, class, c) in app.containers() {
        notes.push(match &c.image {
            Some(_) => format!("{class} in {worker} gets a container of the size {}, going by \"memory\" and \"cpus\" in app.json.", size(c)),
            None => format!("{class} in {worker} says how large its containers are with \"instance\" in start(). \"memory\" and \"cpus\" in app.json mean nothing there."),
        });
    }
    if !app.images().is_empty() {
        notes.push("Containers need a paid Workers plan, Docker running when you deploy, and an image for linux/amd64. What's in them is gone when they stop.".into());
    }
    build::copy_assets(&app, dir, |name| out.join("assets").join(script(name)))?;
    for (name, s) in &app.services {
        let Some(w) = &s.cloudflare else {
            return Err(format!("{FILE}, services.{name}: a native program or a container of its own can't run there. Add \"cloudflare\", a worker that takes its place"));
        };
        let script_name = script(name);
        let made = build::bundle(esbuild, &app, w, dir, &out.join(format!("{script_name}.js")), None)?;
        wasm.insert(script_name.clone(), made.wasm);
        add(script_name.clone(), config(&app, name, w, &script_name, &script, &host))?;
        notes.push(format!("{} answers in place of the native service {name}.", w.main));
    }
    let topics = format!("{base}-topics");
    if !app.topics.is_empty() {
        fs::write(out.join(format!("{topics}.js")), topics_script(&app)).map_err(io)?;
        let followers = app.queues.iter().filter(|(_, q)| q.topic.is_some());
        let producers: Vec<_> = followers.map(|(name, _)| json!({ "binding": name, "queue": queue_name(&app, name) })).collect();
        let config = json!({
            "name": topics, "main": format!("{topics}.js"), "no_bundle": true, "compatibility_date": app.compatibility_date,
            "workers_dev": false, "preview_urls": false, "secrets": { "required": [] }, "queues": { "producers": producers },
        });
        add(topics.clone(), Script { config, needs: BTreeSet::new() })?;
        notes.push("There a topic is a Worker that sends each event to the queues that follow it. Nothing is kept for a queue that comes later, and events have no numbers.".into());
    }
    for name in app.open_offers() {
        let (to, script_name) = (app.offers[name].worker(), offer_name(&app.id, name));
        fs::write(out.join(format!("{script_name}.js")), include_str!("../../../packages/sdk/offer.cloudflare.js")).map_err(io)?;
        let config = json!({
            "name": script_name, "main": format!("{script_name}.js"), "no_bundle": true, "compatibility_date": app.compatibility_date,
            "workers_dev": false, "preview_urls": false, "secrets": { "required": [] }, "services": [{ "binding": "TO", "service": script(to) }],
        });
        add(script_name, Script { config, needs: BTreeSet::from([script(to)]) })?;
        if to == app.entry() {
            notes.push(format!("{to} answers people and other apps. There, anyone who reaches it can write x-called-by themselves, so give the offer {name} a worker of its own if that counts."));
        }
    }
    let asks: BTreeSet<_> = app.asks().into_iter().map(|(id, _)| id).collect();
    if !asks.is_empty() {
        notes.push(format!("Deploy {} first, in the same account: this app's bindings name its Workers.", asks.into_iter().collect::<Vec<_>>().join(" and ")));
    }
    for (name, w) in &app.workers {
        for (key, at) in w.bindings.iter().filter_map(|(key, b)| if let Binding::Local(at) = b { Some((key, at)) } else { None }) {
            notes.push(format!("{}.jsonc has no {key}: {at} can't be reached from there. Workers VPC can lead to it through a tunnel. Add such a service as {key} under \"vpc_services\".", script(name)));
        }
    }
    if let Some((name, _)) = app.queues.iter().find(|(name, q)| q.consumer.is_none() && !app.queues.values().any(|o| o.dead_letter_queue.as_ref() == Some(name))) {
        notes.push(format!("The queue {name} has no consumer. There, messages are gone after four days."));
    }
    if app.uses_windows() || app.says_busy() || !app.points().is_empty() || !app.jobs.is_empty() || !app.folders.is_empty() || app.notifies() || app.asks_for_files() || app.changes_menus() {
        fs::write(out.join(format!("{host}.js")), include_str!("../../../packages/sdk/cloudflare.js")).map_err(io)?;
        let config = json!({
            "name": host, "main": format!("{host}.js"), "no_bundle": true, "compatibility_date": app.compatibility_date,
            "workers_dev": false, "preview_urls": false, "secrets": { "required": [] },
        });
        add(host.clone(), Script { config, needs: BTreeSet::new() })?;
        if app.uses_windows() || !app.points().is_empty() {
            notes.push("There are no app windows or extensions: those calls answer false or nothing.".into());
        }
    }
    for (worker, k) in app.kept().into_iter().filter(|(_, k)| !k.seen) {
        notes.push(format!("{worker} gets the secret {} itself there, and nothing keeps it to {}.", k.name, k.sites.join(" and ")));
    }
    for (worker, key, to) in app.workers.iter().flat_map(|(worker, w)| w.bindings.iter().filter_map(move |(key, b)| if let Binding::Connection(to) = b { Some((worker, key, to)) } else { None })) {
        notes.push(format!("Cell's connections aren't there. Give {key} of {worker} a token of its own, made at {} for what the app does.", connections::service(to).expect("checked").name));
    }
    if app.workers.values().any(|w| w.network != Network::Public) {
        notes.push("\"network\" in app.json doesn't hold there: every Worker can reach the internet.".into());
    }
    if app.workers.values().any(|w| !w.schedules.is_empty()) {
        notes.push("Schedules are Cron Triggers, at the same times. \"missed\" in app.json means nothing there.".into());
    }
    if !app.jobs.is_empty() {
        notes.push("Jobs are native programs, and those don't run there: create() and get() throw. The nearest thing is a container that a Durable Object starts, which runs here too.".into());
    }
    if app.notifies() {
        notes.push("Notifications don't show there: show() answers false, as it does here when nobody could see one. Web Push can take their place.".into());
    }
    if app.asks_for_files() {
        notes.push("There are no file dialogs: available() answers false, and nothing gets picked. A page can still use <input type=\"file\"> and a link to download, here too.".into());
    }
    if app.changes_menus() || !app.menu.is_empty() || app.tray.is_some() {
        notes.push("There are no menus and no icon in a tray, so nobody presses anything in one. What they do has to be in a page as well.".into());
    }
    if !app.folders.is_empty() {
        notes.push("There are no folders of anyone's computer there. info() answers null, as it does here before someone chooses one, and the other calls throw. For files there, use a bucket.".into());
    }
    if app.loads_code() {
        notes.push("Loading code there needs a paid Workers plan, and limits.cpuMs holds there, unlike here.".into());
    }
    if app.access == Access::Windows {
        notes.push("On the desktop only the app's own windows can call it. There, anyone with its address can, unless you put something like Cloudflare Access in front.".into());
    }

    let mut secrets = BTreeMap::new();
    // Wrangler would put every .wasm file in this folder into each of them.
    if wasm.values().any(|files| !files.is_empty()) {
        for (name, s) in &mut scripts {
            s.config["rules"] = json!([{ "type": "CompiledWasm", "globs": wasm.get(name).cloned().unwrap_or_default(), "fallthrough": false }]);
        }
    }
    for (name, s) in &scripts {
        fs::write(out.join(format!("{name}.jsonc")), format!("{:#}\n", s.config)).map_err(io)?;
        if let Some(names) = s.config["secrets"]["required"].as_array().filter(|n| !n.is_empty()) {
            secrets.insert(format!("{name}.jsonc"), names.iter().filter_map(|n| n.as_str().map(str::to_owned)).collect());
        }
    }
    let used: BTreeSet<String> = scripts.values().flat_map(|s| s.config["r2_buckets"].as_array().into_iter().flatten()).filter_map(|b| b["bucket_name"].as_str().map(str::to_owned)).collect();
    if let Some(name) = used.iter().find(|n| !(3..=63).contains(&n.len())) {
        return Err(format!("R2 has no bucket called {name}: names there have 3 to 63 letters. Change the bucket's name in {FILE}, or the app's id"));
    }
    let queues: Vec<_> = app.queues.keys().map(|name| queue_name(&app, name)).collect();
    if let Some(name) = queues.iter().find(|n| n.len() > 63) {
        return Err(format!("{name} is too long for a queue's name. Use a shorter id in {FILE}"));
    }
    let (configs, circle) = order(&scripts);
    if circle {
        notes.push("Some workers call each other in a circle. The first deploy of one of them fails until the other exists: deploy it once without that binding.".into());
    }
    Ok(Project { configs: configs.iter().map(|n| format!("{n}.jsonc")).collect(), entry: base, secrets, buckets: used.into_iter().collect(), queues, notes })
}

/// Buckets belong to the whole account there, so the app's id is in the name of its own. One that apps
/// share here has the same name for all of them there.
fn bucket_name(app: &App, bucket: &Bucket) -> String {
    match bucket {
        Bucket::Own(name) => format!("{}-{name}", app.id.replace('.', "-")),
        Bucket::Added(a) => a.name.clone(),
    }
}

/// The Worker in front of what an app offers to others, which they name in their own config.
fn offer_name(id: &str, offer: &str) -> String {
    format!("{}-offer-{}", id.replace('.', "-"), offer.to_ascii_lowercase().replace('_', "-"))
}

/// Queues belong to the whole account as well.
fn queue_name(app: &App, queue: &str) -> String {
    format!("{}-{queue}", app.id.replace('.', "-"))
}

/// A class for each topic, which passes what it gets on to every queue that follows it.
fn topics_script(app: &App) -> String {
    let mut script = String::from(include_str!("../../../packages/sdk/topics.cloudflare.js"));
    for (i, topic) in app.topics.keys().enumerate() {
        let followers: Vec<_> = app.queues.iter().filter(|(_, q)| q.topic.as_ref() == Some(topic)).map(|(name, _)| name).collect();
        script += &format!("export class Topic{i} extends Topic {{ to = {}; }}\n", json!(followers));
    }
    script
}

fn config(app: &App, name: &str, w: &Worker, script_name: &str, script: &impl Fn(&str) -> String, host: &str) -> Script {
    let (mut objects, mut services, mut vars, mut secrets) = (Vec::new(), Vec::new(), serde_json::Map::new(), Vec::new());
    let (mut buckets, mut producers, mut loaders) = (Vec::new(), Vec::new(), Vec::new());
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
            Binding::Bucket(bucket) => buckets.push(json!({ "binding": key, "bucket_name": bucket_name(app, bucket) })),
            Binding::Queue(queue) => producers.push(json!({ "binding": key, "queue": queue_name(app, queue) })),
            Binding::Topic(topic) => {
                let i = app.topics.keys().position(|t| t == topic).expect("checked");
                service(format!("{}-topics", app.id.replace('.', "-")), Some(&format!("Topic{i}")));
            }
            Binding::Job(_) => service(host.to_owned(), Some("Job")),
            Binding::Folder(_) => service(host.to_owned(), Some("Folder")),
            Binding::Notifications(_) => service(host.to_owned(), Some("Notifications")),
            Binding::Dialogs(_) => service(host.to_owned(), Some("Dialogs")),
            Binding::Menus(_) => service(host.to_owned(), Some("Menus")),
            Binding::Assets(_) => {}
            Binding::Loader(_) => loaders.push(json!({ "binding": key })),
            Binding::Busy(_) => service(host.to_owned(), Some("Busy")),
            Binding::Windows(_) => service(host.to_owned(), Some("Windows")),
            Binding::Extensions(_) => service(host.to_owned(), Some("Extensions")),
            // A Worker of another app, which has to be there first. It can't tell who calls by a header that the caller
            // could write, so the binding says it.
            Binding::App(to) => {
                let (id, what) = to.split_once('/').expect("checked");
                services.push(json!({ "binding": key, "service": offer_name(id, what), "props": { "app": app.id } }));
            }
            Binding::Local(_) => {}
            Binding::Offered(_) | Binding::Added(_) => unreachable!("refused before"),
            // The same name in env, so the code reads it the same way.
            Binding::Secret(_) | Binding::Connection(_) => secrets.push(key.clone()),
            // What takes the service's place there is another worker, and only this app reaches it.
            Binding::Key(_) => drop(vars.insert(key.clone(), "".into())),
            Binding::Value(v) => drop(vars.insert(key.clone(), v.clone())),
        }
    }
    needs.remove(script_name);
    let mut config = json!({
        "name": script_name, "compatibility_date": app.compatibility_date,
        "workers_dev": name == app.entry(), "preview_urls": false,
    });
    if !w.main.is_empty() {
        config["main"] = format!("{script_name}.js").into();
        config["no_bundle"] = true.into();
    }
    let mut set = |key: &str, value: Value, empty: bool| {
        if !empty {
            config[key] = value;
        }
    };
    if let Some(a) = &w.assets {
        let mut assets = a.theirs();
        assets["directory"] = format!("./assets/{script_name}").into();
        if let Some((key, _)) = w.bindings.iter().find(|(_, b)| matches!(b, Binding::Assets(_))) {
            assets["binding"] = key.as_str().into();
        }
        set("assets", assets, false);
    }
    set("compatibility_flags", json!(w.compatibility_flags), w.compatibility_flags.is_empty());
    set("durable_objects", json!({ "bindings": objects }), objects.is_empty());
    // The same words as in app.json.
    let exports: BTreeMap<_, _> = w.objects.iter().map(|(class, o)| {
        let mut e = json!({ "type": "durable-object" });
        match o.state {
            State::Created => e["storage"] = "sqlite".into(),
            state => e["state"] = json!(state),
        }
        if let Some(to) = &o.renamed_to {
            e["renamed_to"] = to.as_str().into();
        }
        if let Some(to) = &o.transferred_to {
            e["transferred_to"] = script(to).into();
        }
        (class, e)
    }).collect();
    set("exports", json!(exports), exports.is_empty());
    let consumers: Vec<_> = app.queues.iter().filter(|(_, q)| q.consumer.as_deref() == Some(name)).map(|(queue, q)| {
        let mut c = json!({ "queue": queue_name(app, queue) });
        let numbers = [
            ("max_batch_size", q.max_batch_size), ("max_batch_timeout", q.max_batch_timeout), ("max_concurrency", q.max_concurrency),
            ("max_retries", q.max_retries), ("retry_delay", q.retry_delay),
        ];
        for (key, value) in numbers {
            if let Some(v) = value {
                c[key] = v.into();
            }
        }
        if let Some(to) = &q.dead_letter_queue {
            c["dead_letter_queue"] = queue_name(app, to).into();
        }
        c
    }).collect();
    let none = producers.is_empty() && consumers.is_empty();
    set("queues", json!({ "producers": producers, "consumers": consumers }), none);
    let crons: Vec<_> = w.schedules.iter().map(|s| &s.cron).collect();
    set("triggers", json!({ "crons": crons }), crons.is_empty());
    set("worker_loaders", json!(loaders), loaders.is_empty());
    set("r2_buckets", json!(buckets), buckets.is_empty());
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
    for (class, c) in w.classes().filter_map(|(n, o)| Some((n, o.container.as_ref()?))) {
        let name = format!("{script_name}-{}", class.to_ascii_lowercase());
        let file = |i: &Image| dir.join(&i.dockerfile).to_string_lossy().into_owned();
        let context = |i: &Image| i.context.as_ref().map(|c| dir.join(c).to_string_lossy().into_owned());
        // One that the code doesn't name belongs to the class, and those it picks from are for the class to manage.
        if let Some(i) = &c.image {
            let mut one = json!({ "name": name, "class_name": class, "image": file(i), "instance_type": size(c) });
            if let Some(context) = context(i) {
                one["image_build_context"] = context.into();
            }
            all.push(one);
            continue;
        }
        let images: BTreeMap<_, _> = c.images.iter().map(|(n, i)| {
            let mut image = json!({ "dockerfile": file(i) });
            if let Some(context) = context(i) {
                image["build_context"] = context.into();
            }
            (n, image)
        }).collect();
        config["exports"][class]["container"] = name.clone().into();
        all.push(json!({ "name": name, "scheduling_policy": "durable_object", "images": images }));
    }
    if !all.is_empty() {
        config["containers"] = all.into();
    }
    Ok(())
}

/// The smallest kind of container there that has what this class may use here.
fn size(c: &Container) -> &'static str {
    let (memory, cpus) = (c.memory.unwrap_or(0), c.cpus.unwrap_or(0.0));
    let all = [("lite", 256, 0.0625), ("basic", 1024, 0.25), ("standard-1", 4096, 0.5), ("standard-2", 6144, 1.0), ("standard-3", 8192, 2.0)];
    all.iter().find(|(_, m, n)| *m >= memory && *n >= cpus).map_or("standard-4", |(name, ..)| name)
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

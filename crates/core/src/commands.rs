//! Everything that can be asked of the core, by name and with its arguments as JSON.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use cell_backup::Why;
use cell_host::config::FILE;
use cell_host::programs::Step;
use cell_host::{App, Now, Place, Status, StopsFor, Tools, secrets};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::apps::{self, Listed};
use crate::backup::{Backup, Given};
use crate::outside::Way;
use crate::settings::{self, Settings};
use crate::{Answer, Core, login, logs, market, replace, template};

pub enum Reply {
    Json(Value),
    Bytes(Vec<u8>),
}

/// The settings, and what they come to on this computer.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Shown {
    settings: Settings,
    storage: PathBuf,
    storage_bytes: u64,
    storage_moved: bool,
    logs: PathBuf,
    logs_bytes: u64,
    logs_moved: bool,
    workerd: PathBuf,
    workerd_version: String,
    pid: u32,
    address: Option<String>,
    login: login::Shown,
}

#[derive(Serialize)]
struct Stored {
    /// A Durable Object class, a bucket, a server, a job, or all the queues and topics.
    name: String,
    kind: &'static str,
    /// The worker that has the class. The others belong to the whole app.
    worker: Option<String>,
    /// How many Durable Objects, files, runs, or queues and topics. What a server keeps is up to the server.
    count: usize,
    bytes: u64,
    folder: PathBuf,
    /// For a class: whether the app has it, or what became of it.
    now: Option<Now>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Folder {
    Storage,
    Logs,
    /// One app's log.
    Log(String),
}

/// What a page in a browser needs to show a window of an app.
#[derive(Serialize)]
struct Page {
    name: String,
    title: String,
    path: String,
    /// Whether it opens with the app.
    opens: bool,
    /// Whether someone let the app use the microphone.
    microphone: bool,
}

/// Runs `$do` with these arguments, each by its name in camel case.
macro_rules! with {
    ($args:expr, |$($name:ident: $type:ty),+| $do:expr) => {{
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args { $($name: $type),+ }
        let Args { $($name),+ } = serde_json::from_value($args).map_err(|e| e.to_string())?;
        $do
    }};
}

impl Core {
    pub fn call(self: &Arc<Self>, name: &str, args: Value) -> Answer<Reply> {
        fn say(it: impl Serialize) -> Answer<Reply> {
            serde_json::to_value(it).map(Reply::Json).map_err(|e| e.to_string())
        }
        let (registry, store) = (&self.registry, &self.store);
        match name {
            "hello" => say(self.hello()),
            // --- The list of apps ---
            "apps" => {
                let host = self.host();
                say(registry.all().into_iter().map(|e| { let status = host.status(&e.id); let stays = self.saves.stays(&e.id, &status); Listed::of(e, status, stays) }).collect::<Vec<_>>())
            }
            "look" => with!(args, |dir: PathBuf| say(apps::look(&dir)?)),
            // Gets what a folder's app needs on this computer. `agreed` is what its `needs` said, as someone read it.
            "get_programs" => with!(args, |job: String, dir: PathBuf, agreed: Vec<Step>| say(self.get_programs(&job, &dir, &agreed)?)),
            "add" => with!(args, |dir: PathBuf| say(registry.add(&dir, None)?)),
            "create" => with!(args, |dir: PathBuf, name: String| say(registry.add(&template::write(&dir, &name)?, None)?)),
            // Its data stays, and so does its folder, unless that's a clone of Cell's own.
            "forget" => with!(args, |id: String, volumes: Option<bool>| say(self.forget(&id, volumes.unwrap_or(false))?)),
            // --- Apps from Git. `job` is a name that whoever asks makes up, to go on with or to cancel it by ---
            "git_look" => with!(args, |job: String, address: String| say(self.git_look(&job, &address)?)),
            "git_install" => with!(args, |job: String, folder: String, agreed: bool, with: Option<Vec<String>>| match with {
                Some(with) => say(self.git_install(&job, &folder, &with, agreed)?),
                None => say(self.git_install(&job, &folder, &[], agreed)?.id),
            }),
            "git_look_update" => with!(args, |job: String, id: String| say(self.git_look_update(&job, &id)?)),
            "git_update" => with!(args, |job: String, id: String, agreed: bool| say(self.git_update(&job, &id, agreed)?)),
            "git_drop" => with!(args, |job: String| {
                // An update may wait for the app that it's for.
                if let Some(id) = self.clones.drop_job(&job) {
                    self.host().keep(Some(&id));
                }
                say(())
            }),
            "git_changed" => with!(args, |id: String| say(self.git_changed(&id)?)),
            // Looks for new versions now, of one app or of all.
            "git_check" => with!(args, |id: Option<String>| { self.git_check(id.as_deref()); say(()) }),
            // Shows an app, and starts it. With no folder, whoever shows apps comes to the front.
            "open" => with!(args, |dir: Option<PathBuf>| say(self.open(dir.as_deref())?)),
            // The same, but only adds it, so that it can be shown from the start.
            "listed" => with!(args, |dir: PathBuf| say(self.listed(&dir)?.id)),
            // Whether a command added it and nobody has seen yet what comes with it. Only the first who asks hears so.
            "unseen" => with!(args, |id: String| say(self.unseen.lock().unwrap().remove(&id))),
            // --- What an app may reach ---
            "let_ask" => with!(args, |id: String, what: String, on: bool| say(self.let_ask(&id, &what, on)?)),
            "move_address" => with!(args, |id: String, from: String, to: Option<String>| say(self.move_address(&id, &from, to.as_deref())?)),
            "microphone" => with!(args, |id: String| say(registry.find(&id)?.microphone)),
            // With no `allow`, it asks again.
            "set_microphone" => with!(args, |id: String, allow: Option<bool>| {
                registry.find(&id)?;
                registry.edit(&id, |e| e.microphone = allow)?;
                say(self.events.tell("apps", ()))
            }),
            // --- Accounts. Their keys never go to the page ---
            "connections" => say(self.shown_connections()),
            "link" => with!(args, |service: String, token: String| say(self.link(&service, &token)?)),
            "unlink" => with!(args, |service: String| say(self.unlink(&service)?)),
            "check_connection" => with!(args, |service: String| say(self.check_connection(&service)?)),
            // Gives a code for someone to type on the service's own page. It tells `connections` when that's done.
            "sign_in" => with!(args, |service: String| say(self.sign_in(&service)?)),
            "stop_sign_in" => with!(args, |service: String| say(self.stop_sign_in(&service)?)),
            "let_use" => with!(args, |id: String, service: String, on: bool| say(self.let_use(&id, &service, on)?)),
            "let_git" => with!(args, |on: bool| say(self.let_git(on)?)),
            // --- app.json ---
            "read" => with!(args, |id: String| {
                let file = registry.find(&id)?.dir.join(FILE);
                say(fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?)
            }),
            "check" => with!(args, |id: String, text: String| say(apps::check(&id, &text))),
            "write" => with!(args, |id: String, base: String, text: String| say(self.write(&id, &base, &text)?)),
            // --- How an app shows here. app.json stays as it is ---
            // Without a name or a group that one stays too, and an empty one goes back to what the app says.
            "set_display" => with!(args, |id: String, name: Option<String>, group: Option<String>| say(self.set_display(&id, name.as_deref(), group.as_deref())?)),
            "set_icon" => with!(args, |id: String, picture: Option<Vec<u8>>| say(self.set_icon(&id, picture.as_deref())?)),
            "chosen_icon" => with!(args, |id: String| self.chosen_icon(&id).map(Reply::Bytes)),
            // --- Running ---
            "start" => with!(args, |id: String| say(self.run(&registry.find(&id)?)?)),
            "stop" => with!(args, |id: String, r#for: Option<StopsFor>| {
                let host = self.host();
                let _ready = host.settle(std::slice::from_ref(&id), r#for.unwrap_or(StopsFor::Stop))?;
                // First, so that whoever is starting it again for its new code hears of it.
                registry.set_on(&id, false)?;
                host.stop(&id);
                say(registry.set_on(&id, false)?)
            }),
            // With the extensions of it that run. A mistake in its new code leaves it as it was.
            "restart" => with!(args, |id: String| say(self.restart(&id)?)),
            // Whether it also does by itself, when its code is saved.
            "reload_on_save" => with!(args, |id: String, on: bool| say(self.reload_on_save(&id, on)?)),
            // The apps that are about to stop, and what they're in the middle of.
            "waiting" => say(self.host().waiting()),
            "stop_now" => with!(args, |id: Option<String>| { self.host().stop_now(id.as_deref()); say(()) }),
            "keep_running" => with!(args, |id: Option<String>| { self.host().keep(id.as_deref()); say(()) }),
            // For a window that closes the apps' pages before they stop. It asks for that right after this.
            "settle" => with!(args, |ids: Vec<String>, r#for: StopsFor| {
                let ready = self.host().settle(&ids, r#for)?;
                thread::spawn(move || {
                    thread::sleep(Duration::from_secs(60));
                    drop(ready);
                });
                say(())
            }),
            "logs" => with!(args, |id: String| say(self.host().logs(&id))),
            "memory" => say(self.host().memory()),
            "storage" => with!(args, |id: String| say(self.stored(&id)?)),
            // For good, so whoever calls this has asked. By the worker and the class, as `storage` has what's left of old ones.
            "delete_class" => with!(args, |id: String, name: String| say(self.host().delete_class(&App::load(&self.registry.find(&id)?.dir)?, &name)?)),
            "schedules" => with!(args, |id: String| {
                let dir = registry.find(&id)?.dir;
                let host = self.host();
                // What runs is what it started with. The file may have changed since.
                let app = if self.is_up(&id) { host.app(&id).map(|a| (*a).clone()) } else { App::load(&dir).ok() };
                say(app.map(|a| host.schedules(&a)).unwrap_or_default())
            }),
            "run_schedule" => with!(args, |id: String, worker: String, cron: String| say(self.host().run_schedule(&id, &worker, &cron)?)),
            "jobs" => with!(args, |id: String| say(App::load(&registry.find(&id)?.dir).map(|a| self.host().jobs(&a)).unwrap_or_default())),
            "end_run" => with!(args, |id: String, job: String, run: String| say(self.host().end_run(&id, &job, &run)?)),
            "containers" => with!(args, |id: String| {
                let dir = registry.find(&id)?.dir;
                let host = self.host();
                let app = if self.is_up(&id) { host.app(&id).map(|a| (*a).clone()) } else { App::load(&dir).ok() };
                say(app.filter(App::has_containers).map(|a| host.containers(&a)))
            }),
            // What keeps each app that runs from having its containers, where something does.
            "container_troubles" => say(self.container_troubles()),
            // The containers that stay up by themselves, whether their apps run or not.
            "kept" => say(self.host().kept()),
            "stop_kept" => with!(args, |id: String| say(self.host().stop_kept(&id)?)),
            "volumes" => with!(args, |id: String| say(self.host().volumes(&id))),
            "delete_saved" => with!(args, |id: String, name: String| {
                registry.find(&id)?;
                say(self.host().delete_saved(&id, &name)?)
            }),
            "queues" => with!(args, |id: String| say(self.host().queues(&id)?)),
            "send_back" => with!(args, |id: String, queue: String| say(self.host().send_back(&id, &queue)?)),
            "empty_queue" => with!(args, |id: String, queue: String| say(self.host().empty_queue(&id, &queue)?)),
            // The workerd config that the app last started with.
            "generated" => with!(args, |id: String| {
                registry.find(&id)?;
                say(fs::read_to_string(self.host().state_dir(&id).join("build/workerd.capnp")).ok())
            }),
            // --- Secrets. The values themselves never go to the page ---
            "secrets" => with!(args, |id: String, names: Vec<String>| {
                registry.find(&id)?;
                say(names.into_iter().map(|name| secrets::get(&id, &name).map(|v| (name, v.is_some()))).collect::<Answer<HashMap<_, _>>>()?)
            }),
            "set_secret" => with!(args, |id: String, name: String, value: String| {
                registry.find(&id)?;
                say(secrets::set(&id, &name, &value)?)
            }),
            "delete_secret" => with!(args, |id: String, name: String| {
                registry.find(&id)?;
                say(secrets::delete(&id, &name)?)
            }),
            // --- Folders that someone chooses for an app ---
            "folders" => with!(args, |id: String| say(self.folders_of(&id)?)),
            "look_at_folder" => with!(args, |dir: PathBuf, host: Option<String>| say(self.look_at_folder(&dir, host.as_deref())?)),
            "pick_folder" => with!(args, |id: String, name: String, dir: PathBuf, host: Option<String>, write: bool| say(self.pick_folder(&id, &name, &dir, host.as_deref(), write)?)),
            "drop_folder" => with!(args, |id: String, name: String| say(self.drop_folder(&id, &name)?)),
            // --- Backups ---
            "backup_settings" => say(store.get().backup),
            "set_backup" => with!(args, |backup: Backup, keys: Option<Given>| say(self.set_backup(backup, keys)?)),
            // How each app's went, which needs no look at the place.
            "backup_state" => say(self.backup_state()),
            "backups" => with!(args, |id: String| say(self.backups_of(&id)?)),
            "back_up" => with!(args, |id: String| say(self.back_up(&id, Why::Asked)?)),
            // For whoever is about to change something that every app's data depends on, such as Cell itself.
            "back_up_all" => with!(args, |why: Why| say(self.back_up_all(why))),
            "restore" => with!(args, |id: String, by: String, check: String| say(self.restore(&id, &by, &check)?)),
            // --- Settings ---
            "settings" => say(self.shown()),
            // A page from before an update of Cell may still be open, and doesn't know of `updates`.
            "change_settings" => with!(args, |place: Place, resume: bool, save_logs: bool, updates: Option<bool>, log_megabytes: u32| {
                store.change(|s| (s.place, s.resume, s.save_logs, s.updates, s.log_megabytes) = (place, resume, save_logs, updates.unwrap_or(s.updates), log_megabytes))?;
                self.follow();
                say(())
            }),
            // How the system holds apps, and what that means in words.
            "sandbox" => {
                let sandbox = self.host().sandbox();
                let (mut it, says) = (serde_json::to_value(&sandbox).map_err(|e| e.to_string())?, sandbox.says());
                it["says"] = says.into();
                say(it)
            }
            // Counts for an app from its next start.
            "set_sandbox" => with!(args, |on: bool| {
                store.change(|s| s.sandbox = on)?;
                say(self.host().want_sandbox(on))
            }),
            // --- Updates of Cell itself ---
            "updates" => say(self.updates()),
            "look_for_update" => say(self.look_for_update()?),
            "update" => say(self.update_cell()?),
            "go_back" => say(self.go_back()?),
            // Said by the program that made the switch, once it has written how that went.
            "updated" => say(self.events.tell("updates", ())),
            "start_at_login" => with!(args, |on: bool| say(self.login.set(on)?)),
            // Whether the sidebar is folded to a strip. Apart from the other settings, since those take a while
            // to read, and the page needs this one before it draws.
            "folded" => say(store.get().folded),
            "fold" => with!(args, |folded: bool| say(store.change(|s| s.folded = folded).map(drop)?)),
            "move_storage" => with!(args, |dir: Option<PathBuf>| say(self.move_storage(dir)?)),
            // Sends logs somewhere else from now on, or back to the usual folder. The files so far stay.
            "move_logs" => with!(args, |dir: Option<PathBuf>| {
                if let Some(dir) = &dir {
                    if !dir.is_absolute() {
                        return Err("give the whole path of the folder".into());
                    }
                    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                }
                store.change(|s| s.logs = dir)?;
                self.follow();
                say(())
            }),
            "where" => with!(args, |what: Folder| say(match what {
                Folder::Storage => store.storage(),
                Folder::Logs => store.logs(),
                Folder::Log(id) => logs::file(&store.logs(), &registry.find(&id)?.id),
            })),
            // --- On the internet ---
            "outside" => say(self.shown_outside()),
            "choose_tunnel" => with!(args, |way: Way, tunnel: Option<String>| say(self.choose_tunnel(way, tunnel)?)),
            "share" => with!(args, |id: String, port: Option<u16>, host: Option<String>| say(self.share(&id, port, host)?)),
            "unshare" => with!(args, |id: String| say(self.unshare(&id)?)),
            // The one answer that has a pass in it.
            "make_pass" => with!(args, |id: String, name: String, days: Option<u32>| say(self.make_pass(&id, &name, days)?)),
            "end_pass" => with!(args, |id: String, pass: String| say(self.end_pass(&id, &pass)?)),
            // --- The marketplace ---
            "market" => say(market::market(store, &self.markets, &registry.all())),
            // Git may take a while, so the job has a name to cancel it by, as with apps.
            "add_market" => with!(args, |job: String, address: String| say(self.add_market(&job, &address)?)),
            "look_at_market" => with!(args, |address: String| {
                self.look_at_market(&address);
                say(())
            }),
            "add_source" => with!(args, |dir: PathBuf| say(market::add_source(&dir, store)?)),
            "remove_source" => with!(args, |source: market::Source| say(market::remove_source(&source, store, &self.markets)?)),
            "icon" => with!(args, |dir: PathBuf| market::read_icon(&dir).map(Reply::Bytes)),
            // --- For whoever shows windows ---
            "app" => with!(args, |id: String| say(registry.find(&id)?.app()?)),
            "place" => with!(args, |id: String, name: String| {
                let moved = registry.find(&id)?.places.get(&name).copied();
                say(moved.unwrap_or_else(|| store.get().place))
            }),
            // Where a window opens from then on. Without a place, where the settings say.
            "set_place" => with!(args, |id: String, name: String, place: Option<Place>| say(registry.edit(&id, |e| match place {
                Some(place) => drop(e.places.insert(name.clone(), place)),
                None => drop(e.places.remove(&name)),
            })?)),
            "window_url" => with!(args, |id: String, path: String| say(self.host().window_url(&id, &path)?)),
            "state_dir" => with!(args, |id: String| say(self.host().state_dir(&id))),
            "answer" => with!(args, |n: u64, answer: Answer<Value>| { self.events.answered(n, answer); say(()) }),
            // --- For a browser ---
            "pages" => say(self.pages()),
            "way_in" => with!(args, |id: String, path: String| {
                let (_, path) = self.host().way_in(&id, &path)?;
                say(json!({ "host": self.access.name(&id), "path": path }))
            }),
            _ => Err(format!("there is no command {name}")),
        }
    }

    fn container_troubles(&self) -> BTreeMap<String, String> {
        let host = self.host();
        self.registry.all().into_iter().filter_map(|e| Some((host.container_trouble(&e.id)?, e.id))).map(|(why, id)| (id, why)).collect()
    }

    /// Saves app.json, unless someone else changed it since `base` was read.
    fn write(&self, id: &str, base: &str, text: &str) -> Answer<()> {
        if let Some(problem) = apps::check(id, text) {
            return Err(problem);
        }
        let file = self.registry.find(id)?.dir.join(FILE);
        let now = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        if now != base {
            return Err("changed-on-disk".into());
        }
        replace(&file, text.as_bytes())?;
        let name = App::parse(text)?.name;
        self.registry.edit(id, |e| e.named(name.clone()))
    }

    /// What each Durable Object class and each bucket has on disk.
    fn stored(&self, id: &str) -> Answer<Vec<Stored>> {
        let app = App::load(&self.registry.find(id)?.dir)?;
        let state = self.host().state_dir(id);
        let mut all = Vec::new();
        for c in self.host().classes(&app)?.into_iter().filter(|c| c.now == Now::Used || c.objects > 0) {
            let worker = c.name.split_once('.').map(|(worker, _)| worker.to_owned()).filter(|_| c.now == Now::Used);
            all.push(Stored { name: if worker.is_some() { c.name.split_once('.').expect("it has one").1.to_owned() } else { c.name }, kind: "object", worker, count: c.objects, bytes: c.bytes, folder: c.folder, now: Some(c.now) });
        }
        all.sort_by_key(|s| s.worker.is_none());
        for bucket in app.buckets() {
            // workerd keeps one small file about each object, and what's in it apart.
            let folder = state.join("buckets").join(bucket);
            let count = fs::read_dir(folder.join("objects")).into_iter().flatten().count();
            all.push(Stored { name: bucket.to_owned(), kind: "file", worker: None, count, bytes: settings::size(&folder.join("blobs")), folder, now: None });
        }
        if app.has_queues() {
            let folder = state.join("queues");
            all.push(Stored { name: "Queues and topics".into(), kind: "list", worker: None, count: app.queues.len() + app.topics.len(), bytes: settings::size(&folder), folder, now: None });
        }
        for (name, _) in app.services.iter().filter(|(_, s)| s.is_server()) {
            let folder = state.join("services").join(name);
            all.push(Stored { name: name.clone(), kind: "server", worker: None, count: 0, bytes: settings::size(&folder), folder, now: None });
        }
        for job in app.jobs.keys() {
            let folder = state.join("jobs").join(job);
            let count = fs::read_dir(&folder).into_iter().flatten().count();
            all.push(Stored { name: job.clone(), kind: "run", worker: None, count, bytes: settings::size(&folder), folder, now: None });
        }
        Ok(all)
    }

    fn shown(&self) -> Shown {
        let store = &self.store;
        let (storage, logs, workerd) = (store.storage(), store.logs(), Tools::from_env().workerd);
        let version = Command::new(&workerd).arg("--version").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
        Shown {
            settings: store.get(),
            storage_bytes: settings::size(&storage),
            storage_moved: storage != store.usual_storage(),
            logs_bytes: settings::size(&logs),
            logs_moved: logs != store.usual_logs(),
            storage,
            logs,
            workerd,
            workerd_version: version.unwrap_or_default(),
            pid: std::process::id(),
            address: self.hello().address,
            login: self.login.show(),
        }
    }

    /// The windows in app.json of each app that runs.
    fn pages(&self) -> BTreeMap<String, Vec<Page>> {
        let host = self.host();
        let running = self.registry.all().into_iter().filter(|e| matches!(host.status(&e.id), Status::Running { .. }));
        running
            // One that can't be read any more still has the windows that it started with.
            .filter_map(|e| Some((e.microphone == Some(true), e.app().ok().or_else(|| host.app(&e.id).map(|app| (*app).clone()))?)))
            .map(|(microphone, app)| {
                let page = |(name, w): (&String, &cell_host::config::Window)| Page {
                    name: name.clone(),
                    title: w.title.clone().unwrap_or_else(|| app.name.clone()),
                    path: w.path.clone(),
                    opens: w.open,
                    microphone,
                };
                (app.id.clone(), app.windows.iter().map(page).collect())
            })
            .collect()
    }

    /// Keeps it going with nobody watching, as `cell start` asks.
    pub(crate) fn keep(&self) {
        self.kept.store(true, Ordering::Relaxed);
    }
}

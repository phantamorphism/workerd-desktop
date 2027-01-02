//! Cell without its window: it keeps the list of apps, runs them, and answers whoever shows them. That's the
//! desktop window, a page in a browser, or a command in a terminal, and all of them can come and go.

mod access;
mod apps;
mod backup;
pub mod client;
mod clones;
mod commands;
mod connections;
mod display;
mod events;
mod folders;
mod git;
mod login;
mod logs;
mod market;
mod markets;
mod moved;
mod native;
mod needs;
mod outside;
pub mod patience;
pub mod programs;
mod reload;
pub mod serve;
mod settings;
mod template;
pub mod update;
mod web;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::net::SocketAddr;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, RwLock};
use std::thread;

use cell_host::config::Address;
use cell_host::{App, Host, Ready, Status, StopsFor, Tools};
use serde::{Deserialize, Serialize};

pub use access::Access;
pub use cell_host::versions;
pub use apps::{already, plain};
pub use cell_host::data_folder;
use cell_host::home;
pub use web::PAGES;
use apps::{Entry, Registry};
use backup::Backups;
use clones::Clones;
use connections::Connections;
use markets::Markets;
use native::Desktop;
pub use events::Event;
use events::Events;
use folders::Folders;
use login::Login;
use logs::Logs;
use outside::Outside;
use reload::Saves;
use settings::Store;
use update::Updates;

pub type Answer<T> = Result<T, String>;

/// Where a Mac keeps logs, and Console.app finds them. Elsewhere they go beside the data.
fn usual_logs(data: &Path) -> Answer<PathBuf> {
    if cfg!(target_os = "macos") && std::env::var_os("CELL_DATA").is_none() {
        return Ok(home()?.join("Library/Logs/cell"));
    }
    Ok(data.join("logs"))
}

/// What came of starting an app again.
#[derive(Debug, Default, Serialize)]
struct Restarted {
    /// Its extensions that started again with it, by id.
    with: Vec<String>,
    /// Those that didn't, and why.
    failed: Vec<String>,
}

/// The apps in the list of the Cell with this data, whether it runs or not: id, name and folder.
pub fn listed(data: &Path) -> Answer<Vec<(String, String, PathBuf)>> {
    Ok(Registry::load(data.join("apps.json"))?.all().into_iter().map(|e| (e.id, e.name, e.dir)).collect())
}

/// Writes a file in one step, so that nobody can read half of it.
fn replace(file: &Path, bytes: &[u8]) -> Answer<()> {
    let temp = file.with_extension(format!("tmp-{}", std::process::id()));
    fs::write(&temp, bytes).and_then(|()| fs::rename(&temp, file)).map_err(|e| {
        let _ = fs::remove_file(&temp);
        format!("{}: {e}", file.display())
    })
}

/// What a core says about itself to whoever finds it. That may be another version, which has to understand
/// enough to take over, so anything that's missing here gets its default.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Hello {
    pub pid: u32,
    /// Where its program is, and with which others it runs. Cores before this was added don't say.
    pub program: Option<PathBuf>,
    pub workerd: PathBuf,
    pub esbuild: PathBuf,
    /// Tells one build of the core from another.
    pub build: String,
    pub data: PathBuf,
    pub name: Option<String>,
    /// Whether it goes on with nothing running and nobody watching.
    pub kept: bool,
    /// Where a browser finds it, if it listens at all, and the address to give one.
    pub listens: Option<SocketAddr>,
    pub address: Option<String>,
    /// Whether a desktop window is open on it.
    pub window: bool,
    /// The file that secrets are in, where there is no keychain.
    pub secrets_file: Option<PathBuf>,
    /// The apps that run now, by id.
    pub running: BTreeMap<String, String>,
    /// The apps that are shared on the internet, by id, and where each one is.
    pub shared: BTreeMap<String, String>,
}

/// Whether this build can read what's there and run what it needs. An update asks before the core that works has
/// to end, so this changes nothing.
pub fn check(data: &Path) -> Answer<()> {
    Store::load(data.join("settings.json"), data.join("apps"), data.join("logs")).and_then(|store| kept_in(&store))?;
    Registry::load(data.join("apps.json"))?;
    let Tools { workerd, esbuild } = Tools::from_env();
    for program in [workerd, esbuild] {
        let said = Command::new(&program).arg("--version").output().map_err(|e| format!("{}: {e}", program.display()))?;
        if !said.status.success() {
            return Err(format!("{} doesn't run here. {}", program.display(), String::from_utf8_lossy(&said.stderr).trim()));
        }
    }
    Ok(())
}

/// Where the apps' data is. An unplugged disk must not look like a lot of apps with no data.
fn kept_in(store: &Store) -> Answer<PathBuf> {
    let storage = store.storage();
    if store.get().storage.is_some() && !storage.exists() {
        return Err(format!("The apps' data is in {}, which isn't there. Connect that disk and try again.", storage.display()));
    }
    Ok(storage)
}

impl Hello {
    /// What the core after this one needs to do the same.
    fn hand_on(&self) -> HashMap<&'static str, String> {
        let mut env = HashMap::new();
        if let Some(at) = self.listens {
            env.extend([("CELL_LISTEN", at.ip().to_string()), ("CELL_PORT", at.port().to_string())]);
        }
        if let Some(name) = &self.name {
            env.insert("CELL_NAME", name.clone());
        }
        if self.kept {
            env.insert("CELL_KEEP", "1".into());
        }
        env
    }
}

pub struct Core {
    data: PathBuf,
    /// Asked for once, since an update can take the file away while this runs.
    program: Option<PathBuf>,
    updates: Updates,
    name: Option<String>,
    build: String,
    registry: Arc<Registry>,
    connections: Arc<Connections>,
    folders: Arc<Folders>,
    desktop: Arc<Desktop>,
    clones: Clones,
    markets: Markets,
    store: Arc<Store>,
    logs: Arc<Mutex<Logs>>,
    /// The host that runs the apps. Another one takes its place when the storage moves.
    hosting: RwLock<Arc<Host>>,
    events: Arc<Events>,
    access: Access,
    backups: Backups,
    saves: Saves,
    /// Held from the stop to the start of an app that starts again, so that a save and a click don't both do that.
    restarts: Mutex<()>,
    outside: Outside,
    kept: AtomicBool,
    login: Login,
    listens: Mutex<Option<SocketAddr>>,
    /// Apps that a command added, where nobody saw yet what comes with them.
    unseen: Mutex<HashSet<String>>,
    closed: AtomicBool,
    /// Ends the program, once everything has stopped.
    end: Sender<()>,
}

impl Core {
    fn new(data: PathBuf, name: Option<String>, kept: bool, end: Sender<()>) -> Answer<Arc<Self>> {
        let logs_folder = usual_logs(&data)?;
        // The one before the core and its window were two programs.
        if UnixStream::connect(data.join(moved::SOCKET)).is_ok() {
            return Err("An older Cell is still open. Close its window, and open Cell again.".into());
        }
        if std::env::var_os("CELL_DATA").is_none() {
            moved::bring_over(&data, &logs_folder)?;
        }
        fs::create_dir_all(&data).map_err(|e| format!("{}: {e}", data.display()))?;
        let access = Access::load(&data, name.as_deref())?;
        let store = Arc::new(Store::load(data.join("settings.json"), data.join("apps"), logs_folder)?);
        let storage = kept_in(&store)?;
        let login = Login::of(&data)?;
        login.refresh();
        let (logs, events) = (Arc::new(Mutex::new(Logs::default())), Arc::new(Events::default()));
        let registry = Arc::new(Registry::load(data.join("apps.json"))?);
        let connections = Arc::new(Connections::load(&data));
        connections::help_git(&connections);
        let folders = Arc::new(Folders { registry: registry.clone(), store: store.clone(), data: data.clone() });
        let desktop = Desktop::new(&data, &registry, &folders, &events);
        let host = new_host(&storage, &logs, &events, &folders, &connections, &desktop)?;
        Backups::sweep(&storage);
        programs::tidy();
        let core = Self {
            markets: Markets::load(data.join("markets.json")),
            clones: Clones::open(data.join("git"), &registry.all(), &registry.unread())?,
            registry,
            connections,
            outside: Outside::load(data.join("outside.json")),
            build: client::build_of(&std::env::current_exe().map_err(|e| e.to_string())?)?,
            hosting: RwLock::new(host),
            kept: kept.into(),
            backups: Backups::new(&data, name.as_deref())?,
            listens: Mutex::default(),
            unseen: Mutex::default(),
            saves: Saves::default(),
            restarts: Mutex::default(),
            closed: false.into(),
            updates: Updates::of(&data),
            program: std::env::current_exe().ok(),
            data, name, folders, desktop, store, logs, events, access, login, end,
        };
        core.follow();
        Ok(Arc::new(core))
    }

    fn host(&self) -> Arc<Host> {
        self.hosting.read().unwrap().clone()
    }

    /// Saves logs as the settings say.
    fn follow(&self) {
        let now = self.store.get();
        Logs::set(&self.logs, now.save_logs.then(|| self.store.logs()), now.log_megabytes);
    }

    fn is_up(&self, id: &str) -> bool {
        matches!(self.host().status(id), Status::Running { .. } | Status::Starting)
    }

    /// Whether an app that fell over is about to start again.
    fn comes_back(&self, id: &str) -> bool {
        matches!(self.host().status(id), Status::Failed { again: Some(_), .. })
    }

    fn up(&self) -> Vec<Entry> {
        self.registry.all().into_iter().filter(|e| self.is_up(&e.id)).collect()
    }

    fn run(&self, entry: &Entry) -> Answer<()> {
        let host = self.host();
        self.keeps_off(entry)?;
        if let Some(before) = entry.git.as_ref().and_then(|g| g.before.as_ref()).filter(|_| !self.is_up(&entry.id)) {
            self.try_out(entry, before)?;
            self.tidy_folders(&entry.id)?;
            return self.registry.set_on(&entry.id, true);
        }
        self.back_up_before_it_moves(entry);
        let id = host.start_as(&self.start_of(entry))?;
        if id != entry.id {
            host.stop(&id);
            return Err(format!("app.json, id: it was {} when the app was added, and names its data", entry.id));
        }
        self.tidy_folders(&id)?;
        self.registry.set_on(&id, true)
    }

    /// Makes a backup of an app that's about to give the data of one class to another, where there's a place for backups. An
    /// update from Git does that itself.
    fn back_up_before_it_moves(&self, entry: &Entry) {
        let set = self.store.get().backup;
        // Whoever puts one back starts the app while it has its turn, and that one is there still.
        if set.to.is_none() || set.without.contains(&entry.id) || self.is_up(&entry.id) || self.backups.works_on(&entry.id) {
            return;
        }
        if App::load(&entry.dir).is_ok_and(|app| self.host().moves_classes(&app))
            && self.back_up(&entry.id, cell_backup::Why::Update).is_err()
        {
            // The reason comes from elsewhere, so it isn't for a log.
            eprintln!("There's no backup of {} from before its classes changed. `cell copies {}` says why.", entry.name, entry.id);
        }
    }

    /// Whoever reaches Cell's own page controls every app, so no address may lead there.
    fn keeps_off(&self, entry: &Entry) -> Answer<()> {
        let (Some(at), Ok(mut app)) = (*self.listens.lock().unwrap(), App::load(&entry.dir)) else { return Ok(()) };
        app.move_addresses(&entry.moved);
        let own = |text: &&&str| Address::parse(text).is_ok_and(|a| a.port == at.port() && (a.is_this_computer() || a.host == at.ip().to_string()));
        match app.addresses().iter().find(own) {
            Some(text) => Err(format!("{text} is Cell's own page, which no app may reach")),
            None => Ok(()),
        }
    }

    /// Has an app use another address in the house than its app.json names, from its next start. With none, that one again.
    fn move_address(&self, id: &str, from: &str, to: Option<&str>) -> Answer<()> {
        let mut entry = self.registry.find(id)?;
        match to.filter(|to| *to != from) {
            Some(to) => {
                Address::parse(to)?;
                entry.moved.insert(from.to_owned(), to.to_owned());
            }
            None => drop(entry.moved.remove(from)),
        }
        self.keeps_off(&entry)?;
        self.registry.edit(id, |e| e.moved = entry.moved.clone())
    }

    /// Lets an app ask another for something that it has a binding to, or not any more. That counts at once.
    fn let_ask(&self, id: &str, what: &str, on: bool) -> Answer<()> {
        self.registry.edit(id, |e| {
            let _ = if on { e.silent.remove(what) } else { e.silent.insert(what.to_owned()) };
        })?;
        self.host().silence(id, self.registry.find(id)?.silent);
        self.events.tell("apps", ());
        Ok(())
    }

    /// Runs each of these on its own, so that a slow one doesn't keep the others waiting.
    fn run_all(self: &Arc<Self>, entries: Vec<Entry>) {
        for entry in entries {
            let core = self.clone();
            thread::spawn(move || {
                // One that doesn't start says so on its own page.
                if let Err(e) = core.run(&entry) {
                    eprintln!("{}: {e}", entry.name);
                }
            });
        }
    }

    /// The extensions of an app that run now: those that extend it, and those of Cell that come with it.
    fn along(&self, entry: &Entry) -> Vec<Entry> {
        let brought = App::load(&entry.dir).map(|app| apps::brings(&app, &entry.dir)).unwrap_or_default();
        let extends = |id: &str| self.host().app(id).is_some_and(|app| app.extends.as_ref().is_some_and(|e| e.app == entry.id));
        self.registry.all().into_iter().filter(|e| e.id != entry.id && (self.is_up(&e.id) || self.comes_back(&e.id)) && (extends(&e.id) || brought.contains(&e.id))).collect()
    }

    /// Starts an app again with the code that's in its folder now, and with it the extensions of it that run. What can't
    /// be built goes on as it was. The app itself has to be one that can.
    fn restart(&self, id: &str) -> Answer<Restarted> {
        let entry = self.registry.find(id)?;
        let builds = |e: &Entry| {
            let start = self.start_of(e);
            self.host().try_build(&start.dir, start.within.as_deref())
        };
        builds(&entry).map_err(|e| if self.is_up(id) { format!("{e}\n\nIt goes on as it was.") } else { e })?;
        let mut done = Restarted::default();
        let mut with = Vec::new();
        for extension in self.along(&entry) {
            match builds(&extension) {
                Ok(()) => with.push(extension),
                Err(e) => done.failed.push(format!("{} goes on as it was. {e}", extension.name)),
            }
        }
        let all: Vec<_> = with.iter().chain([&entry]).cloned().collect();
        let _ready = self.settle(&all, StopsFor::Restart)?;
        let _alone = self.restarts.lock().unwrap();
        self.stop_all(&all);
        let app = self.run(&entry);
        for extension in with {
            match self.run(&extension) {
                Ok(()) => done.with.push(extension.id),
                Err(e) => done.failed.push(format!("{} doesn't start. {e}", extension.name)),
            }
        }
        app.map(|()| done)
    }

    /// The entry of the app that a command names, which is added if it isn't in the list yet.
    fn listed(&self, dir: &Path) -> Answer<Entry> {
        let before: HashSet<String> = self.registry.all().into_iter().map(|e| e.id).collect();
        let entry = self.registry.listed(dir)?;
        if !before.contains(&entry.id) {
            self.unseen.lock().unwrap().insert(entry.id.clone());
        }
        Ok(entry)
    }

    /// Shows an app to whoever watches, and starts it if it doesn't run. Adds it to the list first, if it has to.
    fn open(&self, dir: Option<&Path>) -> Answer<Option<String>> {
        let Some(dir) = dir else {
            self.events.tell("given", ());
            return Ok(None);
        };
        let entry = self.listed(dir)?;
        self.events.tell("given", &entry.id);
        if !self.is_up(&entry.id) {
            // One that ran when Cell last ended is being started already.
            self.run(&entry).or_else(|e| if self.is_up(&entry.id) { Ok(()) } else { Err(e) })?;
        }
        Ok(Some(entry.id))
    }

    /// Waits for what these are in the middle of, before they stop for someone.
    fn settle(&self, entries: &[Entry], stops_for: StopsFor) -> Answer<Ready> {
        self.host().settle(&entries.iter().map(|e| e.id.clone()).collect::<Vec<_>>(), stops_for)
    }

    /// Stops these at the same time. Each says so first, and then whoever shows it closes its page, which
    /// makes stopping quick.
    fn stop_all(&self, entries: &[Entry]) {
        let host = self.host();
        thread::scope(|scope| {
            for entry in entries {
                let host = &host;
                scope.spawn(move || host.stop(&entry.id));
            }
        });
    }

    /// Moves every app's data to another folder, or back to the usual one. Every app stops for it, and
    /// those that ran start again. Gives back where the old copy is, if one had to stay.
    fn move_storage(self: &Arc<Self>, dir: Option<PathBuf>) -> Answer<Option<PathBuf>> {
        let to = match dir {
            Some(dir) => settings::room_in(&dir, "cell")?,
            None => self.store.usual_storage().to_owned(),
        };
        let from = self.store.storage();
        if to == from {
            return Ok(None);
        }
        let ran = self.up();
        let ready = self.settle(&ran, StopsFor::Move)?;
        self.stop_all(&ran);
        // Its host is another one from here on.
        drop(ready);
        let moved = self.backups.while_still(|| -> Answer<_> {
            let mut host = self.hosting.write().unwrap();
            // Their folders move too.
            for it in host.kept() {
                host.stop_kept(&it.app)?;
            }
            host.close();
            let moved = settings::move_folder(&from, &to).and_then(|aside| match self.store.change(|s| s.storage = Some(to.clone())) {
                Ok(_) => Ok(aside),
                Err(e) => {
                    // The settings still name the old folder, so it has to be there.
                    let _ = fs::rename(aside.as_ref().unwrap_or(&to), &from);
                    Err(e)
                }
            });
            *host = new_host(&self.store.storage(), &self.logs, &self.events, &self.folders, &self.connections, &self.desktop).map_err(|e| format!("{e}. Open Cell again to go on."))?;
            moved
        });
        thread::scope(|scope| {
            for entry in &ran {
                scope.spawn(move || self.run(entry));
            }
        });
        moved
    }

    fn hello(&self) -> Hello {
        let listens = *self.listens.lock().unwrap();
        let Tools { workerd, esbuild } = Tools::from_env();
        Hello {
            program: self.program.clone(),
            workerd,
            esbuild,
            pid: std::process::id(),
            build: self.build.clone(),
            data: self.data.clone(),
            name: self.name.clone(),
            kept: self.kept.load(Ordering::Relaxed),
            address: listens.map(|at| self.access.address(at.port())),
            listens,
            secrets_file: cell_host::secrets::file().map(Path::to_owned),
            window: self.events.has_window(),
            running: self.up().into_iter().map(|e| (e.id, e.name)).collect(),
            shared: self.addresses_outside(),
        }
    }

    /// The same as `close` for someone who wants Cell to end: first the apps can finish what they're in the middle of.
    fn quit(self: &Arc<Self>, now: bool) -> Answer<()> {
        let _ready = if now { None } else { Some(self.ready_to_quit()?) };
        self.close();
        Ok(())
    }

    /// Waits for what every app and its containers are in the middle of.
    pub(crate) fn ready_to_quit(&self) -> Answer<Ready> {
        let ready = self.settle(&self.up(), StopsFor::Quit)?;
        self.host().finish();
        Ok(ready)
    }

    /// Stops every app, and waits for it. They start again with the next core, if the settings say so.
    fn close(self: &Arc<Self>) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            self.events.tell("quit", ());
        }
        self.updates.end();
        self.close_outside();
        self.backups.stop(None);
        self.host().close();
    }

    /// Whether anyone would miss it if it ended now.
    fn in_use(&self) -> bool {
        self.kept.load(Ordering::Relaxed) || self.events.watched() || self.clones.busy() || self.backups.busy() || self.registry.all().iter().any(|e| self.is_up(&e.id) || self.comes_back(&e.id))
    }
}

fn new_host(storage: &Path, logs: &Arc<Mutex<Logs>>, events: &Arc<Events>, folders: &Arc<Folders>, connections: &Arc<Connections>, desktop: &Arc<Desktop>) -> Answer<Arc<Host>> {
    let (to, files) = (events.clone(), logs.clone());
    let host = Host::new(Tools::from_env(), storage, move |event| match event {
        cell_host::Event::Status { id, status } => to.tell("status", (id, status)),
        cell_host::Event::Log { id, line } => {
            files.lock().unwrap().write(&id, &line);
            to.tell("log", (id, line));
        }
        cell_host::Event::Schedules { id } => to.tell("schedules", id),
        cell_host::Event::Containers { id } => to.tell("containers", id),
        cell_host::Event::Menus { id } => to.tell("menus", id),
        cell_host::Event::Waiting => to.tell("waiting", ()),
    })?;
    let to = events.clone();
    host.on_windows(move |app, call| to.ask(app, &call));
    let (registry, connections) = (folders.registry.clone(), connections.clone());
    host.on_connections(move |app, service| connections.give(&registry, app, service));
    let folders = folders.clone();
    host.on_folders(move |id, name| folders.chosen(id, name));
    let host = Arc::new(host);
    desktop.serve(&host);
    Ok(host)
}

//! Runs many apps side by side, and edits them. The library does the running.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod given;
mod logs;
mod market;
mod moved;
mod settings;
mod template;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, RwLock};

use cell_desktop::{Home, Margins, Opened, Place, Windows};
use cell_host::config::{Added, Extends, FILE, Gives, Network};
use cell_host::{App, Event, Host, LogLine, Status, Tools, secrets};
use serde::{Deserialize, Serialize};
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, EventTarget, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::DialogExt;

use logs::Logs;
use settings::{Settings, Store};

type Answer<T> = Result<T, String>;

/// The label of the manager's window, and of its own page in it.
const MAIN: &str = "main";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    dir: PathBuf,
    /// Kept from when app.json could last be read, so a broken one can still be stopped and fixed.
    id: String,
    name: String,
    /// Whether it was running when the manager last closed. If so, it starts again with it.
    on: bool,
    /// Windows that someone moved, and where to. The others go where the settings say.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    places: BTreeMap<String, Place>,
}

/// The apps that the manager knows, kept in one file.
struct Registry {
    file: PathBuf,
    entries: Mutex<Vec<Entry>>,
}

impl Registry {
    fn load(file: PathBuf) -> Answer<Self> {
        let entries = match fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", file.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        Ok(Self { file, entries: Mutex::new(entries) })
    }

    fn change<T>(&self, f: impl FnOnce(&mut Vec<Entry>) -> Answer<T>) -> Answer<T> {
        let mut entries = self.entries.lock().unwrap();
        let mut next = entries.clone();
        let result = f(&mut next)?;
        replace(&self.file, serde_json::to_string_pretty(&next).map_err(|e| e.to_string())?.as_bytes())?;
        *entries = next;
        Ok(result)
    }

    fn all(&self) -> Vec<Entry> {
        self.entries.lock().unwrap().clone()
    }

    /// Only folders that were added can be read, written or run.
    fn find(&self, id: &str) -> Answer<Entry> {
        self.all().into_iter().find(|e| e.id == id).ok_or_else(|| format!("{id} isn't in the list"))
    }

    fn edit(&self, id: &str, f: impl Fn(&mut Entry)) -> Answer<()> {
        self.change(|all| {
            all.iter_mut().filter(|e| e.id == id).for_each(f);
            Ok(())
        })
    }

    fn set_on(&self, id: &str, on: bool) -> Answer<()> {
        self.edit(id, |e| e.on = on)
    }
}

/// The host that runs the apps. Another one takes its place when the storage moves.
struct Hosting(RwLock<Arc<Host>>);

impl Hosting {
    fn get(&self) -> Arc<Host> {
        self.0.read().unwrap().clone()
    }
}

/// Apps show inside the manager's window.
struct Inside(AppHandle);

impl Inside {
    fn tell(&self, event: &str, what: impl Serialize + Clone) {
        let _ = self.0.emit_to(EventTarget::webview(MAIN), event, what);
    }
}

impl Home for Inside {
    fn window(&self) -> &str {
        MAIN
    }

    fn place(&self, id: &str, name: &str) -> Place {
        let moved = self.0.state::<Registry>().find(id).ok().and_then(|e| e.places.get(name).copied());
        moved.unwrap_or_else(|| self.0.state::<Store>().get().place)
    }

    fn changed(&self, id: &str) {
        self.tell("windows", id);
    }

    fn wanted(&self, id: &str, name: &str) {
        self.tell("wanted", (id, name));
    }

    fn returned(&self, id: &str, name: &str) {
        let _ = self.0.state::<Registry>().edit(id, |e| {
            e.places.remove(name);
        });
    }
}

/// Writes a file in one step, so that nobody can read half of it.
fn replace(file: &Path, bytes: &[u8]) -> Answer<()> {
    let temp = file.with_extension(format!("tmp-{}", std::process::id()));
    fs::write(&temp, bytes).and_then(|()| fs::rename(&temp, file)).map_err(|e| {
        let _ = fs::remove_file(&temp);
        format!("{}: {e}", file.display())
    })
}

/// What an app is to other apps and to lists of apps, from its app.json.
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Links {
    accepts: Vec<String>,
    extends: Option<Extends>,
    /// What it calls of the app it extends.
    uses: Vec<String>,
    /// The kinds of binding that it adds to Cell.
    kinds: Vec<NewKind>,
    /// What it uses of the kinds that extensions add.
    shares: Vec<Added>,
    /// Whether it has a picture of its own.
    icon: bool,
}

/// A kind of binding that an extension adds, as the list of kinds shows it.
#[derive(Serialize)]
struct NewKind {
    /// How a binding names it: the extension's id, and the kind's in it.
    from: String,
    name: String,
    about: String,
    gives: Gives,
}

impl Links {
    fn of(app: App) -> Self {
        let uses = app.uses().into_iter().map(str::to_owned).collect();
        let shares = app.added().into_iter().map(|(a, _)| a.clone()).collect();
        let kinds = app.kinds.iter().map(|(id, k)| NewKind { from: format!("{}/{id}", app.id), name: k.name.clone(), about: k.about.clone(), gives: k.gives }).collect();
        Self { uses, kinds, shares, icon: app.icon.is_some(), accepts: app.accepts, extends: app.extends }
    }
}

#[derive(Serialize)]
struct Listed {
    #[serde(flatten)]
    entry: Entry,
    #[serde(flatten)]
    links: Links,
    status: Status,
}

#[tauri::command(async)]
fn apps(registry: State<Registry>, host: State<Hosting>) -> Vec<Listed> {
    let list = |entry: Entry| Listed {
        status: host.get().status(&entry.id),
        links: App::load(&entry.dir).map(Links::of).unwrap_or_default(),
        entry,
    };
    registry.all().into_iter().map(list).collect()
}

/// Someone may give the file rather than its folder.
fn folder(dir: &Path) -> Answer<PathBuf> {
    let dir = if dir.file_name().is_some_and(|f| f == FILE) { dir.parent().unwrap_or(dir) } else { dir };
    dir.canonicalize().map_err(|e| format!("{}: {e}", dir.display()))
}

/// What a folder holds, to show before it's added.
#[derive(Serialize)]
struct Found {
    dir: PathBuf,
    id: String,
    name: String,
    description: Option<String>,
    version: Option<String>,
    /// Whether it opens windows, so that there's something to see.
    windows: bool,
    #[serde(flatten)]
    links: Links,
    /// The widest network access that any of its workers has.
    network: Network,
    services: Vec<String>,
    secrets: Vec<String>,
}

#[tauri::command(async)]
fn look(dir: PathBuf) -> Answer<Found> {
    let dir = folder(&dir)?;
    let app = App::load(&dir)?;
    let has = |n| app.workers.values().any(|w| w.network == n);
    Ok(Found {
        dir,
        description: app.description.clone(),
        version: app.version.clone(),
        windows: !app.windows.is_empty(),
        id: app.id.clone(),
        name: app.name.clone(),
        network: if has(Network::All) { Network::All } else if has(Network::Public) { Network::Public } else { Network::None },
        services: app.services.values().map(|s| s.command.join(" ")).collect(),
        secrets: app.secrets(),
        links: Links::of(app),
    })
}

#[tauri::command(async)]
fn add(dir: PathBuf, registry: State<Registry>) -> Answer<String> {
    let dir = folder(&dir)?;
    let app = App::load(&dir)?;
    registry.change(|all| {
        if let Some(same) = all.iter().find(|e| e.id == app.id) {
            return Err(if same.dir == dir {
                format!("{} is in the list already", app.name)
            } else {
                format!("{} has the same id, {}. Two apps with one id would share their data.", same.dir.display(), app.id)
            });
        }
        all.push(Entry { dir, id: app.id.clone(), name: app.name, on: false, places: BTreeMap::new() });
        Ok(app.id)
    })
}

#[tauri::command(async)]
fn create(dir: PathBuf, name: String, registry: State<Registry>) -> Answer<String> {
    let made = template::write(&dir, &name)?;
    add(made, registry)
}

/// Takes an app off the list. Its folder and its data stay.
#[tauri::command(async)]
fn forget(id: String, windows: State<Arc<Windows>>, registry: State<Registry>, host: State<Hosting>) -> Answer<()> {
    windows.close_all(&id);
    host.get().stop(&id);
    registry.change(|all| {
        all.retain(|e| e.id != id);
        Ok(())
    })
}

#[tauri::command(async)]
fn read(id: String, registry: State<Registry>) -> Answer<String> {
    let file = registry.find(&id)?.dir.join(FILE);
    fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))
}

/// What's wrong with an app.json, if anything.
#[tauri::command(async)]
fn check(id: String, text: String) -> Option<String> {
    match App::parse(&text) {
        Err(e) => Some(e),
        Ok(app) if app.id != id => Some(format!("{FILE}, id: it names the app's data and secrets, so it has to stay {id}")),
        Ok(_) => None,
    }
}

/// Saves app.json, unless someone else changed it since `base` was read.
#[tauri::command(async)]
fn write(id: String, base: String, text: String, registry: State<Registry>) -> Answer<()> {
    if let Some(problem) = check(id.clone(), text.clone()) {
        return Err(problem);
    }
    let file = registry.find(&id)?.dir.join(FILE);
    let now = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    if now != base {
        return Err("changed-on-disk".into());
    }
    replace(&file, text.as_bytes())?;
    let name = App::parse(&text)?.name;
    registry.change(|all| {
        all.iter_mut().filter(|e| e.id == id).for_each(|e| e.name = name.clone());
        Ok(())
    })
}

fn run(handle: &AppHandle, entry: &Entry) -> Answer<()> {
    let host = handle.state::<Hosting>().get();
    let id = host.start(&entry.dir)?;
    if id != entry.id {
        host.stop(&id);
        return Err(format!("{FILE}, id: it was {} when the app was added, and names its data", entry.id));
    }
    handle.state::<Arc<Windows>>().open_all(&App::load(&entry.dir)?)
}

#[tauri::command(async)]
fn start(id: String, app: AppHandle, registry: State<Registry>) -> Answer<()> {
    run(&app, &registry.find(&id)?)?;
    registry.set_on(&id, true)
}

#[tauri::command(async)]
fn stop(id: String, windows: State<Arc<Windows>>, registry: State<Registry>, host: State<Hosting>) -> Answer<()> {
    windows.close_all(&id);
    host.get().stop(&id);
    registry.set_on(&id, false)
}

/// Brings a window to the front, or opens one that app.json lists.
#[tauri::command(async)]
fn open_window(id: String, name: String, app: AppHandle, registry: State<Registry>, windows: State<Arc<Windows>>) -> Answer<()> {
    if windows.list(&id).iter().any(|w| w.name == name) {
        return windows.focus(&id, &name);
    }
    let spec = App::load(&registry.find(&id)?.dir)?;
    let window = spec.windows.get(&name).ok_or_else(|| format!("there is no window \"{name}\""))?;
    windows.open(&spec, &name, window, Inside(app).place(&id, &name), true)
}

/// Each app's open windows.
#[tauri::command(async)]
fn windows(registry: State<Registry>, windows: State<Arc<Windows>>) -> HashMap<String, Vec<Opened>> {
    registry.all().into_iter().map(|e| (e.id.clone(), windows.list(&e.id))).collect()
}

/// Shows one window inside the manager, in what these margins leave, or none.
#[tauri::command(async)]
fn show_window(which: Option<(String, String)>, margins: Margins, focus: bool, windows: State<Arc<Windows>>) -> Answer<()> {
    windows.show(which.as_ref().map(|(id, name)| (id.as_str(), name.as_str())), margins, focus)
}

/// What a window inside the manager shows now, to stand in for it behind a dialog.
#[tauri::command(async)]
fn picture(id: String, name: String, windows: State<Arc<Windows>>) -> Answer<Response> {
    windows.picture(&id, &name).map(Response::new)
}

/// Moves an open window into the manager or out of it. It opens there from then on.
#[tauri::command(async)]
fn place_window(id: String, name: String, place: Place, registry: State<Registry>, windows: State<Arc<Windows>>) -> Answer<()> {
    windows.put(&id, &name, place)?;
    registry.edit(&id, |e| {
        e.places.insert(name.clone(), place);
    })
}

#[tauri::command(async)]
fn logs(id: String, host: State<Hosting>) -> Vec<LogLine> {
    host.get().logs(&id)
}

#[tauri::command(async)]
fn memory(host: State<Hosting>) -> HashMap<String, u64> {
    host.get().memory()
}

/// Which of these secrets have a value. The values themselves never go to the page.
#[tauri::command(async)]
fn secrets(id: String, names: Vec<String>, registry: State<Registry>) -> Answer<HashMap<String, bool>> {
    registry.find(&id)?;
    names.into_iter().map(|name| secrets::get(&id, &name).map(|v| (name, v.is_some()))).collect()
}

#[tauri::command(async)]
fn set_secret(id: String, name: String, value: String, registry: State<Registry>) -> Answer<()> {
    registry.find(&id)?;
    secrets::set(&id, &name, &value)
}

#[tauri::command(async)]
fn delete_secret(id: String, name: String, registry: State<Registry>) -> Answer<()> {
    registry.find(&id)?;
    secrets::delete(&id, &name)
}

#[derive(Serialize)]
struct Stored {
    /// A Durable Object class or a bucket.
    name: String,
    /// The worker that has the class. A bucket belongs to the whole app.
    worker: Option<String>,
    /// How many Durable Objects or files.
    count: usize,
    bytes: u64,
    folder: PathBuf,
}

/// What each Durable Object class and each bucket has on disk.
#[tauri::command(async)]
fn storage(id: String, registry: State<Registry>, host: State<Hosting>) -> Answer<Vec<Stored>> {
    let app = App::load(&registry.find(&id)?.dir)?;
    let state = host.get().state_dir(&id);
    let mut all = Vec::new();
    for (worker, w) in &app.workers {
        for class in w.objects.keys() {
            let folder = state.join("objects").join(app.storage_key(worker, class));
            let (mut count, mut bytes) = (0, 0);
            for file in fs::read_dir(&folder).into_iter().flatten().flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                bytes += file.metadata().map_or(0, |m| m.len());
                count += usize::from(name.ends_with(".sqlite") && name != "metadata.sqlite");
            }
            all.push(Stored { name: class.clone(), worker: Some(worker.clone()), count, bytes, folder });
        }
    }
    for bucket in app.buckets() {
        // workerd keeps one small file about each object, and what's in it apart.
        let folder = state.join("buckets").join(bucket);
        let count = fs::read_dir(folder.join("objects")).into_iter().flatten().count();
        all.push(Stored { name: bucket.to_owned(), worker: None, count, bytes: settings::size(&folder.join("blobs")), folder });
    }
    Ok(all)
}

/// The workerd config that the app last started with.
#[tauri::command(async)]
fn generated(id: String, registry: State<Registry>, host: State<Hosting>) -> Answer<Option<String>> {
    registry.find(&id)?;
    Ok(fs::read_to_string(host.get().state_dir(&id).join("build/workerd.capnp")).ok())
}

/// Asks for a folder, or for an app by its app.json.
#[tauri::command(async)]
fn pick(app_file: bool, app: AppHandle) -> Option<PathBuf> {
    let ask = app.dialog().file();
    let picked = if app_file { ask.set_title("Choose an app.json").add_filter(FILE, &["json"]).blocking_pick_file() } else { ask.blocking_pick_folder() };
    picked?.into_path().ok()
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
}

#[tauri::command(async)]
fn settings(store: State<Store>) -> Shown {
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
    }
}

fn follow(store: &Store, logs: &Mutex<Logs>) {
    let now = store.get();
    Logs::set(logs, now.save_logs.then(|| store.logs()), now.log_megabytes);
}

#[tauri::command(async)]
fn change_settings(place: Place, resume: bool, save_logs: bool, log_megabytes: u32, store: State<Store>, logs: State<Arc<Mutex<Logs>>>) -> Answer<()> {
    store.change(|s| (s.place, s.resume, s.save_logs, s.log_megabytes) = (place, resume, save_logs, log_megabytes))?;
    follow(&store, &logs);
    Ok(())
}

/// Whether the sidebar is folded to a strip. Apart from the other settings, since those take a while
/// to read, and the page needs this one before it draws.
#[tauri::command(async)]
fn folded(store: State<Store>) -> bool {
    store.get().folded
}

#[tauri::command(async)]
fn fold(folded: bool, store: State<Store>) -> Answer<()> {
    store.change(|s| s.folded = folded).map(drop)
}

/// Sends logs somewhere else from now on, or back to the usual folder. The files so far stay.
#[tauri::command(async)]
fn move_logs(dir: Option<PathBuf>, store: State<Store>, logs: State<Arc<Mutex<Logs>>>) -> Answer<()> {
    if let Some(dir) = &dir {
        if !dir.is_absolute() {
            return Err("give the whole path of the folder".into());
        }
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    store.change(|s| s.logs = dir)?;
    follow(&store, &logs);
    Ok(())
}

/// Moves every app's data to another folder, or back to the usual one. Every app stops for it, and
/// those that ran start again. Gives back where the old copy is, if one had to stay.
#[tauri::command(async)]
fn move_storage(dir: Option<PathBuf>, app: AppHandle, registry: State<Registry>, store: State<Store>, windows: State<Arc<Windows>>, hosting: State<Hosting>) -> Answer<Option<PathBuf>> {
    let to = match dir {
        Some(dir) => settings::room_in(&dir, "cell")?,
        None => store.usual_storage().to_owned(),
    };
    let from = store.storage();
    if to == from {
        return Ok(None);
    }
    let up = |e: &Entry| matches!(hosting.get().status(&e.id), Status::Running { .. } | Status::Starting);
    let ran: Vec<_> = registry.all().into_iter().filter(up).collect();
    // Before the lock, since closing a window waits for the main thread and that may want the host.
    for entry in &ran {
        windows.close_all(&entry.id);
    }
    let moved = {
        let mut host = hosting.0.write().unwrap();
        host.close();
        let moved = settings::move_folder(&from, &to).and_then(|aside| match store.change(|s| s.storage = Some(to.clone())) {
            Ok(_) => Ok(aside),
            Err(e) => {
                // The settings still name the old folder, so it has to be there.
                let _ = fs::rename(aside.as_ref().unwrap_or(&to), &from);
                Err(e)
            }
        });
        *host = new_host(&app, &store.storage()).map_err(|e| format!("{e}. Open Cell again to go on."))?;
        windows.attach(&host);
        moved
    };
    for entry in ran {
        // One that doesn't start says so on its own page.
        let _ = run(&app, &entry);
    }
    moved
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
enum Shows {
    Storage,
    Logs,
    /// One app's log.
    Log(String),
}

/// Shows a folder or a file of the manager's in the Finder, or whatever shows files here.
#[tauri::command(async)]
fn reveal(what: Shows, registry: State<Registry>, store: State<Store>) -> Answer<()> {
    let at = match what {
        Shows::Storage => store.storage(),
        Shows::Logs => store.logs(),
        Shows::Log(id) => logs::file(&store.logs(), &registry.find(&id)?.id),
    };
    if !at.exists() {
        return Err(format!("{} isn't there yet", at.display()));
    }
    let mut show = Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" });
    if at.is_dir() {
        show.arg(&at);
    } else if cfg!(target_os = "macos") {
        show.arg("-R").arg(&at);
    } else {
        show.arg(at.parent().unwrap_or(&at));
    }
    match show.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("can't show {}: {status}", at.display())),
        Err(e) => Err(format!("can't show {}: {e}", at.display())),
    }
}

fn new_host(handle: &AppHandle, storage: &Path) -> Answer<Arc<Host>> {
    let to = handle.clone();
    let host = Host::new(Tools::from_env(), storage, move |event| {
        let page = EventTarget::webview(MAIN);
        let _ = match event {
            Event::Status { id, status } => {
                if matches!(status, Status::Failed { .. }) {
                    to.state::<Arc<Windows>>().close_all(&id);
                }
                to.emit_to(page, "status", (id, status))
            }
            Event::Log { id, line } => {
                to.state::<Arc<Mutex<Logs>>>().lock().unwrap().write(&id, &line);
                to.emit_to(page, "log", (id, line))
            }
        };
    })?;
    Ok(Arc::new(host))
}

/// Where a Mac keeps logs, and Console.app finds them. Elsewhere they go beside the data.
fn usual_logs(handle: &AppHandle, data: &Path) -> tauri::Result<PathBuf> {
    if cfg!(target_os = "macos") && std::env::var_os("CELL_DATA").is_none() {
        return Ok(handle.path().home_dir()?.join("Library/Logs/cell"));
    }
    Ok(data.join("logs"))
}

fn setup(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    let data = cell_desktop::data_dir(&handle, "cell")?;
    let given = std::env::args_os().nth(1).map(PathBuf::from);
    // Only one manager runs. A second one hands over what it was given, and leaves.
    if let Some(done) = given::hand_over(&data, given.as_deref()) {
        if let Err(e) = &done {
            eprintln!("{e}");
        }
        std::process::exit(done.is_err().into());
    }
    let logs = usual_logs(&handle, &data)?;
    if std::env::var_os("CELL_DATA").is_none() {
        moved::bring_over(&data, &logs)?;
        // Only if Cell ran here before, since other programs may be called manager too.
        if cfg!(target_os = "macos") && data.join("apps.json").exists() {
            moved::bring_over_web_storage(&handle.path().home_dir()?.join("Library/WebKit"));
        }
    }
    let store = Store::load(data.join("settings.json"), data.join("apps"), logs)?;
    let (storage, resume) = (store.storage(), store.get().resume);
    // An unplugged disk must not look like a lot of apps with no data.
    if store.get().storage.is_some() && !storage.exists() {
        return Err(format!("The apps' data is in {}, which isn't there. Connect that disk and try again.", storage.display()).into());
    }
    let logs = Arc::new(Mutex::new(Logs::default()));
    follow(&store, &logs);
    let windows = Windows::new(&handle, Some(Box::new(Inside(handle.clone()))));
    app.manage(store);
    app.manage(logs);
    app.manage(windows.clone());
    let host = new_host(&handle, &storage)?;
    windows.attach(&host);
    app.manage(Hosting(RwLock::new(host)));
    app.manage(Registry::load(data.join("apps.json"))?);

    let given = given.and_then(|dir| given::listed(&handle, &dir).inspect_err(|e| given::explain(&handle, e)).ok());
    // The page selects the app that its address names.
    let page = given.as_ref().map_or("index.html".into(), |entry| format!("index.html#{}", entry.id));
    let main = WebviewWindowBuilder::new(app, MAIN, WebviewUrl::App(page.into()))
        .title("Cell")
        .inner_size(1080.0, 720.0)
        .min_inner_size(760.0, 480.0)
        .build()?;
    // The manager is what keeps the apps running, so closing it closes them.
    let quit = handle.clone();
    main.on_window_event(move |event| match event {
        WindowEvent::Destroyed => quit.exit(0),
        WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => windows.refit(),
        _ => {}
    });

    given::listen(&handle, &data);
    let on = |e: &Entry| (resume && e.on) || given.as_ref().is_some_and(|g| g.id == e.id);
    for entry in app.state::<Registry>().all().into_iter().filter(on) {
        let handle = handle.clone();
        std::thread::spawn(move || {
            let started = run(&handle, &entry).and_then(|()| handle.state::<Registry>().set_on(&entry.id, true));
            if let Err(e) = started {
                eprintln!("{}: {e}", entry.name);
            }
        });
    }
    Ok(())
}

fn main() {
    cell_host::init();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            apps, look, add, create, forget, read, check, write, start, stop, open_window, windows, show_window, picture,
            place_window, logs, memory, secrets, set_secret, delete_secret, storage, generated, pick, settings,
            change_settings, folded, fold, move_storage, move_logs, reveal, market::market, market::icon, market::add_source,
            market::remove_source
        ])
        .setup(|app| {
            if let Err(e) = setup(app) {
                eprintln!("{e}");
                app.dialog().message(e.to_string()).title("Cell can't start").blocking_show();
                std::process::exit(1);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("start Tauri");
    app.run(|app, event| {
        if let RunEvent::Exit = event {
            app.state::<Hosting>().get().close();
        }
    });
}

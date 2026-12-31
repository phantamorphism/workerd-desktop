//! Runs many apps side by side, and edits them. The library does the running.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod given;
mod template;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::DialogExt;
use workerd_host::config::{Extends, FILE, Network};
use workerd_host::{App, Event, Host, LogLine, Status, Tools, secrets};

type Answer<T> = Result<T, String>;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    dir: PathBuf,
    /// Kept from when app.json could last be read, so a broken one can still be stopped and fixed.
    id: String,
    name: String,
    /// Whether it was running when the manager last closed. If so, it starts again with it.
    on: bool,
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

    fn set_on(&self, id: &str, on: bool) -> Answer<()> {
        self.change(|all| {
            all.iter_mut().filter(|e| e.id == id).for_each(|e| e.on = on);
            Ok(())
        })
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

/// What an app is to other apps, from its app.json.
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Links {
    accepts: Vec<String>,
    extends: Option<Extends>,
    /// What it calls of the app it extends.
    uses: Vec<String>,
}

impl Links {
    fn of(app: App) -> Self {
        let uses = app.uses().into_iter().map(str::to_owned).collect();
        Self { uses, accepts: app.accepts, extends: app.extends }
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
fn apps(registry: State<Registry>, host: State<Arc<Host>>) -> Vec<Listed> {
    let list = |entry: Entry| Listed {
        status: host.status(&entry.id),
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
    id: String,
    name: String,
    #[serde(flatten)]
    links: Links,
    /// The widest network access that any of its workers has.
    network: Network,
    services: Vec<String>,
    secrets: Vec<String>,
}

#[tauri::command(async)]
fn look(dir: PathBuf) -> Answer<Found> {
    let app = App::load(&folder(&dir)?)?;
    let has = |n| app.workers.values().any(|w| w.network == n);
    Ok(Found {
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
        all.push(Entry { dir, id: app.id.clone(), name: app.name, on: false });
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
fn forget(id: String, app: AppHandle, registry: State<Registry>, host: State<Arc<Host>>) -> Answer<()> {
    workerd_desktop::close_all(&app, &id);
    host.stop(&id);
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
    let host = handle.state::<Arc<Host>>();
    let id = host.start(&entry.dir)?;
    if id != entry.id {
        host.stop(&id);
        return Err(format!("{FILE}, id: it was {} when the app was added, and names its data", entry.id));
    }
    workerd_desktop::open_all(handle, &host, &App::load(&entry.dir)?)
}

#[tauri::command(async)]
fn start(id: String, app: AppHandle, registry: State<Registry>) -> Answer<()> {
    run(&app, &registry.find(&id)?)?;
    registry.set_on(&id, true)
}

#[tauri::command(async)]
fn stop(id: String, app: AppHandle, registry: State<Registry>, host: State<Arc<Host>>) -> Answer<()> {
    workerd_desktop::close_all(&app, &id);
    host.stop(&id);
    registry.set_on(&id, false)
}

#[tauri::command(async)]
fn open_window(id: String, name: String, app: AppHandle, registry: State<Registry>, host: State<Arc<Host>>) -> Answer<()> {
    let spec = App::load(&registry.find(&id)?.dir)?;
    let window = spec.windows.get(&name).ok_or_else(|| format!("there is no window \"{name}\""))?;
    workerd_desktop::open(&app, &host, &spec, &name, window).map(drop)
}

#[tauri::command(async)]
fn logs(id: String, host: State<Arc<Host>>) -> Vec<LogLine> {
    host.logs(&id)
}

#[tauri::command(async)]
fn memory(host: State<Arc<Host>>) -> HashMap<String, u64> {
    host.memory()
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
    worker: String,
    class: String,
    objects: usize,
    bytes: u64,
    folder: PathBuf,
}

/// What each Durable Object class has on disk.
#[tauri::command(async)]
fn storage(id: String, registry: State<Registry>, host: State<Arc<Host>>) -> Answer<Vec<Stored>> {
    let app = App::load(&registry.find(&id)?.dir)?;
    let root = host.state_dir(&id).join("objects");
    let mut all = Vec::new();
    for (worker, w) in &app.workers {
        for class in w.objects.keys() {
            let folder = root.join(app.storage_key(worker, class));
            let (mut objects, mut bytes) = (0, 0);
            for file in fs::read_dir(&folder).into_iter().flatten().flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                bytes += file.metadata().map_or(0, |m| m.len());
                objects += usize::from(name.ends_with(".sqlite") && name != "metadata.sqlite");
            }
            all.push(Stored { worker: worker.clone(), class: class.clone(), objects, bytes, folder });
        }
    }
    Ok(all)
}

/// The workerd config that the app last started with.
#[tauri::command(async)]
fn generated(id: String, registry: State<Registry>, host: State<Arc<Host>>) -> Answer<Option<String>> {
    registry.find(&id)?;
    Ok(fs::read_to_string(host.state_dir(&id).join("build/workerd.capnp")).ok())
}

#[tauri::command(async)]
fn pick_folder(app: AppHandle) -> Option<PathBuf> {
    app.dialog().file().blocking_pick_folder()?.into_path().ok()
}

fn setup(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    let data = workerd_desktop::data_dir(&handle, "workerd-manager")?;
    let to = handle.clone();
    let given = std::env::args_os().nth(1).map(PathBuf::from);
    // Only one manager runs. A second one hands over what it was given, and leaves.
    if let Some(done) = given::hand_over(&data, given.as_deref()) {
        if let Err(e) = &done {
            eprintln!("{e}");
        }
        std::process::exit(done.is_err().into());
    }
    let host = Host::new(Tools::from_env(), &data.join("apps"), move |event| {
        let _ = match event {
            Event::Status { id, status } => {
                if matches!(status, Status::Failed { .. }) {
                    workerd_desktop::close_all(&to, &id);
                }
                to.emit_to("main", "status", (id, status))
            }
            Event::Log { id, line } => to.emit_to("main", "log", (id, line)),
        };
    })?;
    let host = Arc::new(host);
    workerd_desktop::attach(&handle, &host);
    app.manage(host);
    app.manage(Registry::load(data.join("apps.json"))?);

    let given = given.and_then(|dir| given::listed(&handle, &dir).inspect_err(|e| given::explain(&handle, e)).ok());
    // The page selects the app that its address names.
    let page = given.as_ref().map_or("index.html".into(), |entry| format!("index.html#{}", entry.id));
    let main = WebviewWindowBuilder::new(app, "main", WebviewUrl::App(page.into()))
        .title("Workerd Manager")
        .inner_size(1080.0, 720.0)
        .min_inner_size(760.0, 480.0)
        .build()?;
    // The manager is what keeps the apps running, so closing it closes them.
    let quit = handle.clone();
    main.on_window_event(move |event| {
        if let WindowEvent::Destroyed = event {
            quit.exit(0);
        }
    });

    given::listen(&handle, &data);
    let on = |e: &Entry| e.on || given.as_ref().is_some_and(|g| g.id == e.id);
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
    workerd_host::init();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            apps, look, add, create, forget, read, check, write, start, stop, open_window, logs, memory, secrets, set_secret,
            delete_secret, storage, generated, pick_folder
        ])
        .setup(|app| {
            if let Err(e) = setup(app) {
                eprintln!("{e}");
                app.dialog().message(e.to_string()).title("Workerd Manager can't start").blocking_show();
                std::process::exit(1);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("start Tauri");
    app.run(|app, event| {
        if let RunEvent::Exit = event {
            app.state::<Arc<Host>>().close();
        }
    });
}

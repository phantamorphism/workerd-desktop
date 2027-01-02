//! Cell's desktop window: the manager's page, and the apps in webviews over it. The core, a program of its
//! own, has the list of apps and runs them, so they go on when this window closes.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod kept;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use cell_core::client::Client;
use cell_core::{Event, Hello, data_folder, patience};
use cell_desktop::{Apps, Bar, Home, Margins, Opened, Place, Presses, Windows};
#[cfg(target_os = "macos")]
use cell_host::KEPT;
use cell_host::native::{Ask, Menus};
use cell_host::{App, Press, Status, Waiting, WindowCall};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tauri::ipc::{InvokeResponseBody, Response};
use tauri::webview::{PermissionKind, PermissionResponse};
use tauri::{AppHandle, Emitter, EventTarget, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

type Answer<T> = Result<T, String>;

/// The label of this window, and of the manager's page in it.
const MAIN: &str = "main";
/// How long an answer waits for what happened before it.
const CATCH_UP: Duration = Duration::from_secs(5);

/// The core, and how much of what happened there has been dealt with here.
#[derive(Clone)]
struct Core {
    client: Client,
    seen: Arc<(Mutex<u64>, Condvar)>,
}

impl Core {
    fn ask<T: DeserializeOwned>(&self, command: &str, args: Value) -> Answer<T> {
        self.client.ask(command, args)
    }

    /// Runs a command for the page. By the time it has the answer, the windows are as the answer says: an
    /// app that started has its windows, for example.
    fn say(&self, command: &str, args: &Value) -> Answer<Response> {
        let said = self.client.say(command, args)?;
        let (seen, changed) = &*self.seen;
        drop(changed.wait_timeout_while(seen.lock().unwrap(), CATCH_UP, |seen| *seen < said.n));
        Ok(Response::new(if said.json { InvokeResponseBody::Json(String::from_utf8_lossy(&said.body).into_owned()) } else { InvokeResponseBody::Raw(said.body) }))
    }

    fn saw(&self, n: u64) {
        *self.seen.0.lock().unwrap() = n;
        self.seen.1.notify_all();
    }

    fn running(&self) -> BTreeMap<String, String> {
        self.ask::<Hello>("hello", json!({})).map(|h| h.running).unwrap_or_default()
    }
}

impl Apps for Core {
    fn window_url(&self, id: &str, path: &str) -> Answer<String> {
        self.ask("window_url", json!({ "id": id, "path": path }))
    }
    fn state_dir(&self, id: &str) -> Answer<PathBuf> {
        self.ask("state_dir", json!({ "id": id }))
    }
    fn microphone(&self, id: &str) -> Answer<Option<bool>> {
        self.ask("microphone", json!({ "id": id }))
    }
    fn set_microphone(&self, id: &str, yes: bool) -> Answer<()> {
        self.ask::<Value>("set_microphone", json!({ "id": id, "allow": yes })).map(drop)
    }
}

/// Apps show inside this window.
struct Inside {
    handle: AppHandle,
    core: Core,
}

fn tell(handle: &AppHandle, event: &str, what: impl Serialize + Clone) {
    let _ = handle.emit_to(EventTarget::webview(MAIN), event, what);
}

impl Home for Inside {
    fn window(&self) -> &str {
        MAIN
    }
    fn place(&self, id: &str, name: &str) -> Place {
        self.core.ask("place", json!({ "id": id, "name": name })).unwrap_or(Place::Inside)
    }
    fn changed(&self, id: &str) {
        tell(&self.handle, "windows", id);
    }
    fn wanted(&self, id: &str, name: &str) {
        tell(&self.handle, "wanted", (id, name));
    }
    fn returned(&self, id: &str, name: &str) {
        let _ = self.core.ask::<Value>("set_place", json!({ "id": id, "name": name, "place": null }));
    }
    fn asking(&self) {
        tell(&self.handle, "microphone", ());
    }
}

/// What someone chooses in an app's menus or its icon's.
struct Chosen {
    handle: AppHandle,
    windows: Arc<Windows>,
    core: Core,
}

impl Presses for Chosen {
    fn press(&self, id: &str, press: Press) {
        if let Err(e) = self.core.ask::<Value>("press", json!({ "id": id, "press": press })) {
            eprintln!("{id}: {e}");
        }
    }
    fn open(&self, id: &str) {
        come_to_front(&self.handle);
        if let Err(e) = self.core.ask::<App>("app", json!({ "id": id })).and_then(|app| self.windows.open_all(&app)) {
            eprintln!("{id}: {e}");
        }
    }
}

/// Shows what the apps have in menus and in the tray now. A program that's out of sight and has no icon left there ends.
fn show_menus(handle: &AppHandle, core: &Core) {
    match core.ask::<Menus>("menus", json!({})) {
        Ok(menus) => handle.state::<Arc<Bar>>().show(menus),
        Err(e) => return eprintln!("{e}"),
    }
    if !cfg!(target_os = "macos") {
        let handle = handle.clone();
        // After the icons, which change on the main thread too.
        let _ = handle.clone().run_on_main_thread(move || {
            let hidden = handle.get_window(MAIN).is_some_and(|main| !main.is_visible().unwrap_or(true));
            if hidden && !handle.state::<Arc<Bar>>().has_icon() && !handle.webviews().keys().any(|label| handle.get_webview(label).is_some_and(|w| w.window().is_visible().unwrap_or(false))) {
                handle.state::<Leaves>().0.store(true, Ordering::SeqCst);
                handle.exit(0);
            }
        });
    }
}

/// Whether the core goes on, or has been told to end already, when this program ends.
struct Leaves(AtomicBool);
/// Whether someone chose Quit here, and the core waits for what its apps are in the middle of.
struct Quits(AtomicBool);

// --- What the page can ask. Everything but windows and this computer's own dialogs is for the core ---

#[tauri::command(async)]
fn core(command: String, args: Value, core: State<Core>) -> Answer<Response> {
    core.say(&command, &args)
}

/// Waits until these apps can stop. Their windows stay meanwhile, since an app may go on after all.
fn settle(core: &Core, ids: &[String], stops_for: &str) -> Answer<()> {
    core.ask::<Value>("settle", json!({ "ids": ids, "for": stops_for })).map(drop)
}

/// Stops an app. Its windows go first, since an open page would keep it waiting.
#[tauri::command(async)]
fn stop(id: String, r#for: Option<String>, windows: State<Arc<Windows>>, core: State<Core>) -> Answer<Response> {
    settle(&core, std::slice::from_ref(&id), r#for.as_deref().unwrap_or("stop"))?;
    windows.close_all(&id);
    core.say("stop", &json!({ "id": id, "for": r#for }))
}

#[tauri::command(async)]
fn forget(id: String, volumes: Option<bool>, windows: State<Arc<Windows>>, core: State<Core>) -> Answer<Response> {
    settle(&core, std::slice::from_ref(&id), "remove")?;
    windows.close_all(&id);
    core.say("forget", &json!({ "id": id, "volumes": volumes }))
}

#[tauri::command(async)]
fn move_storage(dir: Option<PathBuf>, windows: State<Arc<Windows>>, core: State<Core>) -> Answer<Response> {
    let ids: Vec<_> = core.running().into_keys().collect();
    settle(&core, &ids, "move")?;
    // What their webviews keep moves too.
    ids.iter().for_each(|id| windows.close_all(id));
    core.say("move_storage", &json!({ "dir": dir }))
}

/// Brings a window to the front, or opens one that app.json lists.
#[tauri::command(async)]
fn open_window(id: String, name: String, windows: State<Arc<Windows>>, core: State<Core>) -> Answer<()> {
    if windows.list(&id).iter().any(|w| w.name == name) {
        return windows.focus(&id, &name);
    }
    let app: App = core.ask("app", json!({ "id": id }))?;
    let window = app.windows.get(&name).ok_or_else(|| format!("there is no window \"{name}\""))?;
    windows.open(&app, &name, window, core.ask("place", json!({ "id": id, "name": name }))?, true)
}

/// Each app's open windows.
#[tauri::command(async)]
fn windows(windows: State<Arc<Windows>>, core: State<Core>) -> HashMap<String, Vec<Opened>> {
    core.running().into_keys().map(|id| (id.clone(), windows.list(&id))).collect()
}

/// Shows one window inside this one, in what these margins leave, or none.
#[tauri::command(async)]
fn show_window(which: Option<(String, String)>, margins: Margins, focus: bool, windows: State<Arc<Windows>>) -> Answer<()> {
    windows.show(which.as_ref().map(|(id, name)| (id.as_str(), name.as_str())), margins, focus)
}

/// What a window inside this one shows now, to stand in for it behind a dialog.
#[tauri::command(async)]
fn picture(id: String, name: String, windows: State<Arc<Windows>>) -> Answer<Response> {
    windows.picture(&id, &name).map(Response::new)
}

/// Moves an open window into this one or out of it. It opens there from then on.
#[tauri::command(async)]
fn place_window(id: String, name: String, place: Place, windows: State<Arc<Windows>>, core: State<Core>) -> Answer<()> {
    windows.put(&id, &name, place)?;
    core.ask::<Value>("set_place", json!({ "id": id, "name": name, "place": place })).map(drop)
}

/// The apps inside this window that wait to hear whether they can use the microphone.
#[tauri::command(async)]
fn who_asks(windows: State<Arc<Windows>>) -> Vec<String> {
    windows.asking()
}

#[tauri::command(async)]
fn answer_microphone(id: String, allow: bool, windows: State<Arc<Windows>>) -> Answer<()> {
    windows.answer_microphone(&id, allow)
}

/// Asks for a folder, or for an app by its app.json.
#[tauri::command(async)]
fn pick(app_file: bool, app: AppHandle) -> Option<PathBuf> {
    let ask = app.dialog().file();
    let picked = if app_file { ask.set_title("Choose an app.json").add_filter("app.json", &["json"]).blocking_pick_file() } else { ask.blocking_pick_folder() };
    picked?.into_path().ok()
}

fn open_outside(what: &str, args: &[&std::ffi::OsStr]) -> Answer<()> {
    match Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).args(args).status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("can't show {what}: {status}")),
        Err(e) => Err(format!("can't show {what}: {e}")),
    }
}

/// Shows a folder or a file of Cell's in the Finder, or whatever shows files here.
#[tauri::command(async)]
fn reveal(what: Value, core: State<Core>) -> Answer<()> {
    let at: PathBuf = core.ask("where", json!({ "what": what }))?;
    if !at.exists() {
        return Err(format!("{} isn't there yet", at.display()));
    }
    let shown = at.display().to_string();
    if at.is_dir() {
        open_outside(&shown, &[at.as_os_str()])
    } else if cfg!(target_os = "macos") {
        open_outside(&shown, &["-R".as_ref(), at.as_os_str()])
    } else {
        open_outside(&shown, &[at.parent().unwrap_or(&at).as_os_str()])
    }
}

/// Shows this same page in a browser.
#[tauri::command(async)]
fn browse(core: State<Core>) -> Answer<()> {
    let address: String = core.ask("listen", json!({}))?;
    open_outside("the page", &[address.as_ref()])
}

/// Shows a page of another site in someone's own browser, such as the one at GitHub where they make a token.
#[tauri::command(async)]
fn visit(url: String) -> Answer<()> {
    if !url.starts_with("https://") || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("that isn't the address of a site".into());
    }
    open_outside("that page", &[url.as_ref()])
}

// --- What the core says ---

fn come_to_front(handle: &AppHandle) {
    if let Some(main) = handle.get_window(MAIN) {
        let _ = main.show();
        let _ = main.unminimize();
        let _ = main.set_focus();
    }
}

fn open_missing(windows: &Arc<Windows>, core: &Core, id: &str) {
    if let Err(e) = core.ask::<App>("app", json!({ "id": id })).and_then(|app| windows.open_missing(&app)) {
        eprintln!("{id}: {e}");
    }
}

fn happened(handle: &AppHandle, windows: &Arc<Windows>, core: &Core, event: &str, payload: Value) -> serde_json::Result<()> {
    match event {
        "status" => {
            let (id, status): (String, Status) = serde_json::from_value(payload)?;
            match status {
                Status::Running { .. } => open_missing(windows, core, &id),
                Status::Starting => {}
                _ => windows.close_all(&id),
            }
            show_menus(handle, core);
            tell(handle, "status", (id, status));
        }
        // An app that someone named in a terminal, or nothing but the wish to see this window.
        "given" => {
            come_to_front(handle);
            if let Some(id) = serde_json::from_value::<Option<String>>(payload)? {
                tell(handle, "given", &id);
                if core.running().contains_key(&id) && !windows.list(&id).is_empty() {
                    let _ = core.ask::<App>("app", json!({ "id": id })).and_then(|app| windows.open_all(&app));
                }
            }
        }
        "window-call" => {
            let (n, mut app, call): (u64, App, WindowCall) = serde_json::from_value(payload)?;
            let (windows, core) = (windows.clone(), core.clone());
            thread::spawn(move || {
                // A new window has the name that the app goes by here, which its host doesn't know.
                if matches!(call, WindowCall::Open { .. }) && let Ok(named) = core.ask::<App>("app", json!({ "id": app.id })) {
                    app.name = named.name;
                }
                core.ask::<Value>("answer", json!({ "n": n, "answer": windows.answer(&app, call) }))
            });
        }
        // An app wants someone to pick a file. That takes as long as they like.
        "dialog" => {
            let (n, id, name, ask): (u64, String, String, Ask) = serde_json::from_value(payload)?;
            let (windows, core) = (windows.clone(), core.clone());
            thread::spawn(move || core.ask::<Value>("answer", json!({ "n": n, "answer": windows.ask(&id, &name, &ask) })));
        }
        "menus" => show_menus(handle, core),
        // One of them may go by another name.
        "apps" => {
            for id in core.running().keys() {
                if let Ok(app) = core.ask::<App>("app", json!({ "id": id })) {
                    windows.rename(id, &app.name);
                }
            }
            show_menus(handle, core);
            // And someone may have changed who can use the microphone.
            windows.look_at_microphones();
            tell(handle, event, payload);
        }
        // Someone chose Quit, and something isn't done yet. The page says what, and this window may be out of sight.
        "waiting" => {
            if handle.state::<Quits>().0.load(Ordering::SeqCst) && core.ask::<Vec<Waiting>>("waiting", json!({})).is_ok_and(|all| !all.is_empty()) {
                come_to_front(handle);
            }
            tell(handle, event, payload);
        }
        "quit" => {
            if !handle.state::<Leaves>().0.swap(true, Ordering::SeqCst) {
                handle.exit(0);
            }
        }
        _ => tell(handle, event, payload),
    }
    Ok(())
}

fn follow(handle: &AppHandle, windows: &Arc<Windows>, core: &Core, events: impl Iterator<Item = Event>) {
    // Those that ran before this window opened.
    for id in core.running().keys() {
        open_missing(windows, core, id);
    }
    show_menus(handle, core);
    for Event { n, event, payload } in events {
        if let Err(e) = happened(handle, windows, core, &event, payload) {
            eprintln!("{event}: {e}");
        }
        core.saw(n);
    }
    if !handle.state::<Leaves>().0.swap(true, Ordering::SeqCst) {
        let problem = "Cell's core stopped, and the apps with it. Open Cell again to start them.";
        eprintln!("{problem}");
        handle.dialog().message(problem).title("Cell stopped").blocking_show();
        handle.exit(1);
    }
}

// --- This program ---

type Setup<T> = Result<T, Box<dyn std::error::Error>>;

/// Finds the core or starts it, and opens the window on it.
fn setup(handle: &AppHandle) -> Setup<()> {
    let (mut other, program) = (None, std::env::current_exe()?.with_file_name("cell-core"));
    let found = Client::find_or_start(&data_folder()?, &program, |running| {
        other = Some(running.to_owned());
        false
    });
    let Some(other) = other else { return open(handle, found?) };
    // Another copy of Cell runs with this data, and nothing takes its place without a word. A dialog shows only
    // once this function has returned.
    let handle = handle.clone();
    thread::spawn(move || {
        let ask = handle.dialog().message(format!("{other} If this one takes over, the apps stop for a moment.")).title("Cell runs already");
        if !ask.buttons(MessageDialogButtons::OkCancelCustom("Use this one".into(), "Leave it".into())).blocking_show() {
            eprintln!("{}", found.err().unwrap_or_default());
            std::process::exit(1);
        }
        let found = data_folder().and_then(|data| {
            let over = AtomicBool::new(false);
            thread::scope(|scope| {
                scope.spawn(|| offer_to_hurry(&handle, &data, &over));
                let found = Client::find_or_start(&data, &program, |_| true);
                over.store(true, Ordering::SeqCst);
                found
            })
        });
        let on_main = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            if let Err(e) = found.map_err(Into::into).and_then(|client| open(&on_main, client)) {
                give_up(&on_main, e.to_string());
            }
        });
    });
    Ok(())
}

/// The other copy of Cell waits for what its apps are in the middle of, before it makes room. Someone can choose not to.
fn offer_to_hurry(handle: &AppHandle, data: &Path, over: &AtomicBool) {
    let Some(other) = Client::find(data) else { return };
    while !over.load(Ordering::SeqCst) {
        let all: Vec<Waiting> = other.ask("waiting", json!({})).unwrap_or_default();
        if !all.is_empty() {
            let what: Vec<_> = all.iter().map(patience::line).collect();
            let other = other.clone();
            // This one may still show when the wait is over. Then neither answer does anything.
            handle.dialog().message(what.join("\n")).title("Cell waits until this is done").buttons(MessageDialogButtons::OkCancelCustom("Stop now".into(), "Wait".into())).show(move |now| {
                if now {
                    let _ = other.ask::<Value>("stop_now", json!({}));
                }
            });
            return;
        }
        thread::sleep(Duration::from_millis(500));
    }
}

/// Says why there's no window, and ends.
fn give_up(handle: &AppHandle, problem: String) {
    eprintln!("{problem}");
    let handle = handle.clone();
    thread::spawn(move || {
        handle.dialog().message(problem).title("Cell can't start").blocking_show();
        std::process::exit(1);
    });
}

fn open(app: &AppHandle, client: Client) -> Setup<()> {
    let handle = app.clone();
    let given = std::env::args_os().nth(1).map(|dir| std::path::absolute(&dir).unwrap_or_else(|_| dir.into()));
    let data = data_folder()?;
    let core = Core { client, seen: Arc::default() };
    // There is one window. A second one hands over what it was given, and leaves.
    let Some(events) = core.client.watch_as_window()? else {
        let done = core.ask::<Value>("open", json!({ "dir": given }));
        if let Err(e) = &done {
            eprintln!("{e}");
        }
        std::process::exit(done.is_err().into());
    };
    // Only if Cell ran here before, since other programs may be called manager too.
    if cfg!(target_os = "macos") && std::env::var_os("CELL_DATA").is_none() && data.join("apps.json").exists() {
        kept::bring_over_web_storage(&handle.path().home_dir()?.join("Library/WebKit"));
    }
    let windows = Windows::new(&handle, Box::new(core.clone()), Some(Box::new(Inside { handle: handle.clone(), core: core.clone() })));
    app.manage(core.clone());
    app.manage(windows.clone());
    app.manage(Bar::new(&handle, &windows, Chosen { handle: handle.clone(), windows: windows.clone(), core: core.clone() }));
    app.manage(Leaves(false.into()));
    app.manage(Quits(false.into()));
    #[cfg(target_os = "macos")]
    {
        let handle = handle.clone();
        cell_desktop::quit::ask_before(move || quit(&handle));
    }

    let listed = |dir: &PathBuf| core.ask::<String>("listed", json!({ "dir": dir }));
    let id = given.as_ref().and_then(|dir| listed(dir).inspect_err(|e| explain(&handle, e)).ok());
    // The page selects the app that its address names.
    let page = id.as_ref().map_or("index.html".into(), |id| format!("index.html#{id}"));
    let hello: Hello = core.ask("hello", json!({}))?;
    let main = WebviewWindowBuilder::new(app, MAIN, WebviewUrl::App(page.into()))
        .title(hello.name.map_or("Cell".into(), |name| format!("{name} · Cell")))
        .inner_size(1080.0, 720.0)
        .min_inner_size(760.0, 480.0)
        // This page never listens, and a Mac would let it without asking.
        .on_permission_request(|_, kind| if matches!(kind, PermissionKind::Microphone | PermissionKind::Camera) { PermissionResponse::Deny } else { PermissionResponse::Default })
        .build()?;
    let (closing, fits) = (handle.clone(), windows.clone());
    main.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            if !close(&closing) {
                api.prevent_close();
            }
        }
        WindowEvent::Destroyed => closing.exit(0),
        WindowEvent::Focused(true) => fits.front(),
        WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => fits.refit(),
        _ => {}
    });

    if let (Some(_), Some(dir)) = (id, given) {
        let core = core.clone();
        thread::spawn(move || {
            // The app's page says it too.
            if let Err(e) = core.ask::<Value>("open", json!({ "dir": dir })) {
                eprintln!("{e}");
            }
        });
    }
    thread::spawn(move || follow(&handle, &windows, &core, events));
    Ok(())
}

fn explain(handle: &AppHandle, problem: &str) {
    eprintln!("{problem}");
    handle.dialog().message(problem).title("This app can't be opened").show(|_| {});
}

/// Someone closes the window. Apps that run go on. On a Mac so does this program, out of sight, with its
/// icon in the Dock to open it again or to quit. Elsewhere it ends, unless an app has its icon in the tray. Gives back whether the window may go.
fn close(handle: &AppHandle) -> bool {
    let running = handle.state::<Core>().running();
    if running.is_empty() {
        return true;
    }
    if cfg!(target_os = "macos") || handle.state::<Arc<Bar>>().has_icon() {
        let _ = handle.get_window(MAIN).map(|main| main.hide());
        return false;
    }
    handle.state::<Leaves>().0.store(true, Ordering::SeqCst);
    let names: Vec<_> = running.into_values().collect();
    eprintln!("Still running: {}. `cell` opens the window again, and `cell stop` stops everything.", names.join(", "));
    true
}

/// Someone chose Quit. Gives back whether this program can end at once. Otherwise it ends once the core has, which waits
/// for what the apps are in the middle of, and it goes on when someone chooses that.
#[cfg(target_os = "macos")]
fn quit(handle: &AppHandle) -> bool {
    if handle.state::<Leaves>().0.load(Ordering::SeqCst) {
        return true;
    }
    if handle.state::<Quits>().0.swap(true, Ordering::SeqCst) {
        come_to_front(handle);
        return false;
    }
    let handle = handle.clone();
    thread::spawn(move || {
        let done = handle.state::<Core>().ask::<Value>("quit", json!({}));
        handle.state::<Quits>().0.store(false, Ordering::SeqCst);
        // Otherwise `RunEvent::Exit` has the core stop now.
        if done.is_ok() {
            handle.state::<Leaves>().0.store(true, Ordering::SeqCst);
        }
        if !done.is_err_and(|e| e == KEPT) {
            handle.exit(0);
        }
    });
    false
}

fn main() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            core, stop, forget, move_storage, open_window, windows, show_window, picture, place_window, who_asks, answer_microphone, pick, reveal, browse, visit
        ])
        .setup(|app| {
            if let Err(e) = setup(app.handle()) {
                give_up(app.handle(), e.to_string());
            }
            Ok(())
        })
        .build(tauri::generate_context!(assets = cell_desktop::Page(cell_core::PAGES)))
        .expect("start Tauri");
    app.run(|app, event| match event {
        // Quit stops everything, unlike closing the window. By now it's too late to wait: on a Mac that came before, and
        // here the computer shuts down.
        RunEvent::Exit => {
            if app.try_state::<Leaves>().is_some_and(|leaves| !leaves.0.swap(true, Ordering::SeqCst)) {
                let _ = app.state::<Core>().ask::<Value>("quit", json!({ "now": true }));
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => come_to_front(app),
        _ => {}
    });
}

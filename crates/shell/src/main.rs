//! Runs one app as a desktop app of its own: the published one in its resources, or in development
//! the one it's given. Usage: shell <app folder>

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;

use cell_desktop::{Bar, Presses, Windows};
use cell_host::config::FILE;
use cell_host::native::{Ask, Native, Note};
use cell_host::{App, Event, Host, Press, Status, StopsFor, Tools, Waiting};
use cell_notify::{Notice, Notifier};
use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

/// What shows when the app can't run.
const PAGE: cell_palette::Files = &[("index.html", include_bytes!("../ui/index.html")), ("problem.css", include_bytes!("../ui/problem.css")), ("problem.js", include_bytes!("../ui/problem.js"))];

static HOST: OnceLock<Arc<Host>> = OnceLock::new();
/// The app, once it runs, and its windows.
static SHOWS: OnceLock<(Arc<App>, Arc<Windows>)> = OnceLock::new();
/// Its menus and its icon.
static BAR: OnceLock<Arc<Bar>> = OnceLock::new();

/// What someone chooses in its menus or its icon's.
struct Chosen(AppHandle);

impl Presses for Chosen {
    fn press(&self, id: &str, press: Press) {
        if let Some(Err(e)) = HOST.get().map(|h| h.press(id, press)) {
            eprintln!("{e}");
        }
    }
    fn open(&self, _: &str) {
        if let Some((app, windows)) = SHOWS.get()
            && let Err(e) = windows.open_all(app)
        {
            eprintln!("{e}");
        }
    }
    fn quits(&self) -> bool {
        true
    }
    fn quit(&self) {
        if end(&self.0) {
            self.0.exit(0);
        }
    }
}

/// Notifications and file dialogs for this one app.
struct Shows {
    notifier: Notifier,
    windows: Arc<Windows>,
}

impl Native for Shows {
    fn show(&self, app: &App, icon: Option<&Path>, note: &Note) -> Result<(), String> {
        let buttons = note.buttons.iter().map(|b| (b.id.clone(), b.label.clone())).collect();
        self.notifier.show(Notice { key: note.id.clone(), app: app.name.clone(), icon: icon.map(Path::to_owned), title: note.title.clone(), body: note.body.clone(), buttons, silent: note.silent })
    }
    fn remove(&self, _: &App, id: &str) {
        self.notifier.remove(id);
    }
    // Its windows are here, so the one for it has opened.
    fn come(&self, _: &App, _: Option<&str>, _: &Note) {}
    fn has_dialogs(&self) -> bool {
        true
    }
    fn ask(&self, app: &App, ask: &Ask) -> Result<Option<Vec<PathBuf>>, String> {
        let picked = self.windows.ask(&app.id, &app.name, ask)?;
        let own = HOST.get().and_then(|h| h.state_dir(&app.id).canonicalize().ok());
        let is_own = |f: &PathBuf| own.as_ref().is_some_and(|own| f.parent().and_then(|p| p.canonicalize().ok()).is_some_and(|p| p.starts_with(own)));
        if picked.iter().any(is_own) { Err("that's among the app's own data".into()) } else { Ok(Some(picked)) }
    }
}

/// Shows its menus and its icon as they are now.
fn show_menus() {
    if let (Some(host), Some(bar)) = (HOST.get(), BAR.get()) {
        bar.show(host.menus());
    }
}

fn start(handle: &AppHandle) -> Result<(), String> {
    let resources = handle.path().resource_dir().map_err(|e| e.to_string())?;
    // A published app runs what it was published with, whatever it's given.
    let published = Some(resources.join("app")).filter(|dir| dir.join(FILE).exists());
    let mut tools = if published.is_some() { Tools::beside_this_program() } else { Tools::from_env() };
    let dir = match (&published, std::env::args_os().nth(1)) {
        (Some(dir), _) => dir.clone(),
        (None, Some(dir)) => PathBuf::from(dir),
        (None, None) => return Err("Usage: shell <app folder>".into()),
    };
    // On a Mac, programs sit beside this one, where they get signed. On Linux they're resources, so
    // that two published apps don't both install a /usr/bin/workerd.
    if !tools.workerd.exists() {
        tools.workerd = resources.join("bin/workerd");
    }
    let programs = tools.workerd.parent().unwrap_or(&resources).to_owned();
    let app = App::load(&dir)?;
    let data = cell_desktop::data_dir(handle, &app.id).map_err(|e| e.to_string())?;
    let windows = Arc::new(OnceLock::<Arc<Windows>>::new());
    let (to, closing) = (handle.clone(), windows.clone());
    let host = Host::new(tools, &data, move |event| match event {
        Event::Log { line, .. } => eprintln!("{}: {}", line.source, line.text),
        // Failing to start is reported below, by whoever started it.
        Event::Status { id, status: Status::Failed { reason, again } } if HOST.get().is_some() => {
            // This order, since closing the last window ends the app.
            fail(&to, &format!("The app stopped.{}\n\n{reason}", if again.is_some() { " It starts again in a moment." } else { "" }));
            if let Some(windows) = closing.get() {
                windows.close_all(&id);
            }
        }
        // It fell over, and is back.
        Event::Status { id, status: Status::Running { .. } } => {
            if let (Some(problem), Some(app), Some(windows)) = (to.get_webview_window("problem"), HOST.get().and_then(|h| h.app(&id)), closing.get()) {
                let _ = windows.open_all(&app);
                let _ = problem.close();
            }
            show_menus();
        }
        Event::Menus { .. } => show_menus(),
        Event::Status { .. } | Event::Schedules { .. } | Event::Containers { .. } | Event::Waiting => {}
    })?;
    let host = Arc::new(host);
    let windows = windows.get_or_init(|| Windows::of_host(handle, &host));
    let pressed = {
        let id = app.id.clone();
        move |note: String, button| {
            if let Some(Err(e)) = HOST.get().map(|h| h.press(&id, Press::Notification { id: note, button, data: Default::default() })) {
                eprintln!("{e}");
            }
        }
    };
    host.on_native(Shows { notifier: Notifier::new(data.join("notifications"), pressed), windows: windows.clone() });
    let _ = BAR.set(Bar::new(handle, windows, Chosen(handle.clone())));
    // A published app has a name of its own on a Mac, and macOS asks about it and keeps the answer.
    if cfg!(target_os = "macos") && published.is_some() {
        windows.leave_microphone_to_the_system(&app.id);
    }
    match published {
        Some(_) => host.start_published(&dir, &programs)?,
        None => host.start(&dir)?,
    };
    let _ = HOST.set(host);
    let _ = SHOWS.set((Arc::new(app.clone()), windows.clone()));
    show_menus();
    if !app.windows.values().any(|w| w.open) && app.tray.is_none() {
        return Err("app.json, windows: none of them opens with the app, and it has no \"tray\" either".into());
    }
    windows.open_all(&app)
}

fn fail(handle: &AppHandle, reason: &str) {
    eprintln!("{reason}");
    let page = format!("index.html#{}", reason.bytes().map(|b| format!("%{b:02x}")).collect::<String>());
    if let Some(last) = handle.get_webview_window("problem") {
        let _ = last.destroy();
    }
    let _ = WebviewWindowBuilder::new(handle, "problem", WebviewUrl::App(page.into()))
        .title("This app can't run")
        .inner_size(560.0, 320.0)
        .build();
}

/// Whether this waits for what the app is in the middle of, and whether that's over.
static ENDS: AtomicBool = AtomicBool::new(false);
static OVER: AtomicBool = AtomicBool::new(false);

/// Someone closed the last window or chose Quit. Gives back whether this program can end at once. Otherwise it ends when
/// the app and its containers are done with what they're in the middle of, and stays when someone chooses that.
fn end(handle: &AppHandle) -> bool {
    let (Some(host), Some((app, windows))) = (HOST.get(), SHOWS.get()) else { return true };
    if OVER.load(Ordering::SeqCst) || !app.says_busy() && app.containers().is_empty() {
        return true;
    }
    if ENDS.swap(true, Ordering::SeqCst) {
        return false;
    }
    let handle = handle.clone();
    thread::spawn(move || {
        let asks = handle.clone();
        thread::spawn(move || {
            while ENDS.load(Ordering::SeqCst) {
                if let [one, ..] = &host.waiting()[..] {
                    return offer(&asks, host, one);
                }
                thread::sleep(Duration::from_millis(100));
            }
        });
        let ready = host.settle(std::slice::from_ref(&app.id), StopsFor::Quit);
        if ready.is_ok() {
            host.finish();
            OVER.store(true, Ordering::SeqCst);
            handle.exit(0);
        }
        ENDS.store(false, Ordering::SeqCst);
        if ready.is_err() {
            let _ = windows.open_all(app);
        }
    });
    false
}

/// Says what this waits for. The dialog may still show when that's over, and then this program ends under it.
fn offer(handle: &AppHandle, host: &Arc<Host>, w: &Waiting) {
    let what = if w.work.is_empty() { "Its containers finish what they're doing.".to_owned() } else { w.work.iter().map(|one| one.what.clone()).collect::<Vec<_>>().join("\n") };
    let (host, keeps) = (host.clone(), w.keeps);
    let other = if keeps { "Keep it open" } else { "Wait" };
    handle.dialog().message(what).title(format!("{} closes when this is done", w.name)).buttons(MessageDialogButtons::OkCancelCustom("Close now".into(), other.into())).show(move |now| {
        if now {
            host.stop_now(None);
        } else if keeps {
            host.keep(None);
        }
    });
}

fn main() {
    cell_host::init();
    cell_notify::init();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let handle = app.handle().clone();
            #[cfg(target_os = "macos")]
            {
                let handle = handle.clone();
                cell_desktop::quit::ask_before(move || end(&handle));
            }
            // Off the main thread, so that the system sees a live app while workerd starts.
            std::thread::spawn(move || {
                if let Err(reason) = start(&handle) {
                    fail(&handle, &reason);
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!(assets = cell_desktop::Page(&[PAGE, cell_palette::FILES])))
        .expect("start Tauri")
        .run(|handle, event| match event {
            // The last window has closed. With its icon in the tray the app goes on, and can be quit there.
            RunEvent::ExitRequested { code: None, api, .. } if BAR.get().is_some_and(|b| b.has_icon()) => api.prevent_exit(),
            RunEvent::ExitRequested { code: None, api, .. } if !end(handle) => api.prevent_exit(),
            // With none of its windows open, its icon in the Dock brings them back.
            #[cfg(target_os = "macos")]
            RunEvent::Reopen { has_visible_windows: false, .. } => {
                if let Some((app, windows)) = SHOWS.get() {
                    thread::spawn(move || windows.open_all(app));
                }
            }
            RunEvent::Exit => {
                if let Some(host) = HOST.get() {
                    host.close();
                }
            }
            _ => {}
        });
}

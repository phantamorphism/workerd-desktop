//! Runs one app as a desktop app of its own: the published one in its resources, or in development
//! the one it's given. Usage: shell <app folder>

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;

use cell_desktop::Windows;
use cell_host::config::FILE;
use cell_host::{App, Event, Host, Status, StopsFor, Tools, Waiting};
use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

/// What shows when the app can't run.
const PAGE: cell_palette::Files = &[("index.html", include_bytes!("../ui/index.html")), ("problem.css", include_bytes!("../ui/problem.css")), ("problem.js", include_bytes!("../ui/problem.js"))];

static HOST: OnceLock<Arc<Host>> = OnceLock::new();
/// The app, once it runs, and its windows.
static SHOWS: OnceLock<(Arc<App>, Arc<Windows>)> = OnceLock::new();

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
        }
        Event::Status { .. } | Event::Schedules { .. } | Event::Containers { .. } | Event::Waiting => {}
    })?;
    let host = Arc::new(host);
    let windows = windows.get_or_init(|| Windows::of_host(handle, &host));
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
    if !app.windows.values().any(|w| w.open) {
        return Err("app.json, windows: none of them opens with the app".into());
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
            // The last window has closed.
            RunEvent::ExitRequested { code: None, api, .. } if !end(handle) => api.prevent_exit(),
            RunEvent::Exit => {
                if let Some(host) = HOST.get() {
                    host.close();
                }
            }
            _ => {}
        });
}

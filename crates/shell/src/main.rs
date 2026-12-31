//! Runs one app as a desktop app of its own. Usage: shell <app folder>

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};
use workerd_host::{App, Event, Host, Status, Tools};

static HOST: OnceLock<Arc<Host>> = OnceLock::new();

fn start(handle: &AppHandle) -> Result<(), String> {
    // A packaged app has its folder in its resources.
    let dir = match std::env::args_os().nth(1) {
        Some(dir) => PathBuf::from(dir),
        None => handle.path().resource_dir().map_err(|e| e.to_string())?.join("app"),
    };
    let app = App::load(&dir)?;
    let data = workerd_desktop::data_dir(handle, &app.id).map_err(|e| e.to_string())?;
    let to = handle.clone();
    let host = Host::new(Tools::beside_this_program(), &data, move |event| match event {
        Event::Log { line, .. } => eprintln!("{}: {}", line.source, line.text),
        // Failing to start is reported below, by whoever started it.
        Event::Status { id, status: Status::Failed { reason } } if HOST.get().is_some() => {
            // This order, since closing the last window ends the app.
            fail(&to, &format!("The app stopped.\n\n{reason}"));
            workerd_desktop::close_all(&to, &id);
        }
        Event::Status { .. } => {}
    })?;
    let host = Arc::new(host);
    workerd_desktop::attach(handle, &host);
    host.start(&dir)?;
    let host = HOST.get_or_init(|| host);
    if !app.windows.values().any(|w| w.open) {
        return Err("app.json, windows: none of them opens with the app".into());
    }
    workerd_desktop::open_all(handle, host, &app)
}

fn fail(handle: &AppHandle, reason: &str) {
    eprintln!("{reason}");
    let page = format!("index.html#{}", reason.bytes().map(|b| format!("%{b:02x}")).collect::<String>());
    let _ = WebviewWindowBuilder::new(handle, "problem", WebviewUrl::App(page.into()))
        .title("This app can't run")
        .inner_size(560.0, 320.0)
        .build();
}

fn main() {
    workerd_host::init();
    tauri::Builder::default()
        .setup(|app| {
            let handle = app.handle().clone();
            // Off the main thread, so that the system sees a live app while workerd starts.
            std::thread::spawn(move || {
                if let Err(reason) = start(&handle) {
                    fail(&handle, &reason);
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("start Tauri")
        .run(|_, event| {
            if let RunEvent::Exit = event
                && let Some(host) = HOST.get()
            {
                host.close();
            }
        });
}

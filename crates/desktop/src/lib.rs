//! App windows: the system webview on an app that a [`Host`] runs.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Wry};
use workerd_host::config::{App, Window, is_name, is_path};
use workerd_host::{Host, WindowCall};

/// Enough for any app, and few enough that one in a loop can't bury the screen.
const MOST_WINDOWS: usize = 32;

/// A window's label. An app's id has no `/` or `:`, so the label says whose window it is.
pub fn label(id: &str, name: &str) -> String {
    format!("{}/{name}", id.replace('.', ":"))
}

/// Where data goes, unless the environment says otherwise.
pub fn data_dir(app: &AppHandle, name: &str) -> tauri::Result<PathBuf> {
    match std::env::var_os("WORKERD_DESKTOP_DATA") {
        Some(dir) => Ok(dir.into()),
        None => Ok(app.path().data_dir()?.join(name)),
    }
}

/// Opens one of an app's windows, or brings it to the front when it's open already.
pub fn open(handle: &AppHandle, host: &Host, app: &App, name: &str, window: &Window) -> Result<WebviewWindow, String> {
    let label = label(&app.id, name);
    if let Some(open) = handle.get_webview_window(&label) {
        let _ = open.unminimize();
        open.set_focus().map_err(|e| e.to_string())?;
        return Ok(open);
    }
    let url: tauri::Url = host.window_url(&app.id, &window.path)?.parse().map_err(|e| format!("{e}"))?;
    let origin = url.origin();
    let mut builder = WebviewWindowBuilder::new(handle, label, WebviewUrl::External(url))
        .title(window.title.as_ref().unwrap_or(&app.name))
        .inner_size(window.width.unwrap_or(900).into(), window.height.unwrap_or(700).into())
        // The page has no Tauri commands, and it can't leave its own app.
        .on_navigation(move |to| to.origin() == origin);
    // Every app has its own cookies and storage. They all live on 127.0.0.1, and cookies don't
    // tell ports apart, so sharing them would show one app's cookies to another.
    builder = separate_storage(builder, host, &app.id);
    builder.build().map_err(|e| e.to_string())
}

#[cfg(not(target_os = "macos"))]
fn separate_storage<'a>(
    builder: WebviewWindowBuilder<'a, Wry, AppHandle>,
    host: &Host,
    id: &str,
) -> WebviewWindowBuilder<'a, Wry, AppHandle> {
    builder.data_directory(host.state_dir(id).join("webview"))
}

/// macOS 14 and later. Before that, the apps in one manager share their web storage.
#[cfg(target_os = "macos")]
fn separate_storage<'a>(
    builder: WebviewWindowBuilder<'a, Wry, AppHandle>,
    _: &Host,
    id: &str,
) -> WebviewWindowBuilder<'a, Wry, AppHandle> {
    // FNV-1a, 128 bits: the same id gives the same store, on every run and version.
    let hash = id.bytes().fold(0x6c62272e07bb014262b821756295c58d_u128, |h, b| {
        (h ^ u128::from(b)).wrapping_mul(0x0000000001000000000000000000013b)
    });
    builder.profile_identifier(hash.to_be_bytes())
}

/// Lets workers open and control their own app's windows, through a windows binding.
pub fn attach(handle: &AppHandle, host: &Arc<Host>) {
    let (handle, to) = (handle.clone(), Arc::downgrade(host));
    host.on_windows(move |app, call| {
        let host = to.upgrade().ok_or("the host is closing")?;
        answer(&handle, &host, app, call)
    });
}

/// The app comes from the host, which knows who called. Every label below starts with its id, so no
/// call can reach another app's windows.
fn answer(handle: &AppHandle, host: &Host, app: &App, call: WindowCall) -> Result<Value, String> {
    let prefix = label(&app.id, "");
    let find = |name: &str| handle.get_webview_window(&label(&app.id, name));
    let done = |r: tauri::Result<()>| r.map(|()| json!(true)).map_err(|e| e.to_string());
    match call {
        WindowCall::Open { name, path, title, width, height } => {
            if !is_name(&name) || name.len() > 100 {
                return Err("use letters, digits, - and _ in a window's name".into());
            }
            if path.as_ref().is_some_and(|p| !is_path(p)) {
                return Err("a window's path starts with one /".into());
            }
            let count = handle.webview_windows().keys().filter(|l| l.starts_with(&prefix)).count();
            if find(&name).is_none() && count >= MOST_WINDOWS {
                return Err(format!("an app can have {MOST_WINDOWS} windows open"));
            }
            let mut window = app.windows.get(&name).cloned().unwrap_or_else(|| Window { path: "/".into(), ..Window::default() });
            window.path = path.unwrap_or(window.path);
            window.title = title.or(window.title);
            window.width = width.or(window.width);
            window.height = height.or(window.height);
            open(handle, host, app, &name, &window).map(|_| json!(true))
        }
        WindowCall::Close { name } => find(&name).map_or(Ok(json!(false)), |w| done(w.close())),
        WindowCall::Focus { name } => find(&name).map_or(Ok(json!(false)), |w| {
            let _ = w.unminimize();
            done(w.set_focus())
        }),
        WindowCall::SetTitle { name, title } => find(&name).map_or(Ok(json!(false)), |w| done(w.set_title(&title))),
        WindowCall::List {} => {
            let mut all: Vec<_> = handle.webview_windows().into_iter().filter_map(|(l, w)| Some((l.strip_prefix(&prefix)?.to_owned(), w))).collect();
            all.sort_by(|a, b| a.0.cmp(&b.0));
            Ok(all
                .into_iter()
                .map(|(name, w)| json!({ "name": name, "title": w.title().unwrap_or_default(), "focused": w.is_focused().unwrap_or(false) }))
                .collect())
        }
    }
}

/// Opens the windows that open with the app.
pub fn open_all(handle: &AppHandle, host: &Host, app: &App) -> Result<(), String> {
    for (name, window) in app.windows.iter().filter(|(_, w)| w.open) {
        open(handle, host, app, name, window)?;
    }
    Ok(())
}

pub fn close_all(handle: &AppHandle, id: &str) {
    let prefix = label(id, "");
    for (label, window) in handle.webview_windows() {
        if label.starts_with(&prefix) {
            let _ = window.destroy();
        }
    }
}

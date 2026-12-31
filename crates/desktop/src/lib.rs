//! App windows: the system webview on an app that a [`Host`] runs.

use std::path::PathBuf;

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Wry};
use workerd_host::Host;
use workerd_host::config::{App, Window};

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
    builder.data_store_identifier(hash.to_be_bytes())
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

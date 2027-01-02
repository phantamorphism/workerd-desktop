//! The system's own dialogs for files: for an app that asks for one, and for what its pages download.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cell_host::native::Ask;
use tauri::webview::DownloadEvent;
use tauri::{AppHandle, Window, Wry};
use tauri_plugin_dialog::{DialogExt, FileDialogBuilder, FilePath};

use crate::{Windows, text};

/// What's on its way, by the app and the address. Every webview of an app hears of each download there, so the same one
/// can be asked about more than once.
#[derive(Default)]
pub(crate) struct Downloads {
    coming: Mutex<HashMap<(String, String), Vec<(PathBuf, Instant)>>>,
    /// The apps where a dialog shows for one. Another one is dropped then, so that a page can't bury the screen.
    asking: Mutex<HashSet<String>>,
}

/// So soon after another for the same address, it's the same one.
const THE_SAME: Duration = Duration::from_millis(200);

impl Downloads {
    /// Where it goes until someone has said where they want it. The name is the one that it has to have in the end.
    fn begin(&self, id: &str, url: &str, name: &Path) -> std::io::Result<PathBuf> {
        let mut coming = self.coming.lock().unwrap();
        let all = coming.entry((id.to_owned(), url.to_owned())).or_default();
        if let Some((same, _)) = all.iter().find(|(_, since)| since.elapsed() < THE_SAME) {
            return Ok(same.clone());
        }
        let folder = std::env::temp_dir().join(format!("cell-download-{}-{}", std::process::id(), cell_host::random_hex().map_err(std::io::Error::other)?));
        fs::DirBuilder::new().mode(0o700).create(&folder)?;
        let to = folder.join(name.file_name().unwrap_or("download".as_ref()));
        all.push((to.clone(), Instant::now()));
        Ok(to)
    }

    fn end(&self, id: &str, url: &str) -> Option<PathBuf> {
        let (mut coming, key) = (self.coming.lock().unwrap(), (id.to_owned(), url.to_owned()));
        let all = coming.get_mut(&key)?;
        let (file, _) = all.remove(0);
        if all.is_empty() {
            coming.remove(&key);
        }
        Some(file)
    }
}

/// To another disk too.
fn move_to(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::rename(from, to).or_else(|_| fs::copy(from, to).map(drop))
}

/// A dialog over `parent`, if that can be seen. On a Mac it hangs from there.
fn dialog(handle: &AppHandle, parent: Option<Window>, title: &str) -> FileDialogBuilder<Wry> {
    let ask = handle.dialog().file().set_title(title);
    match parent.filter(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false)) {
        Some(window) => ask.set_parent(&window),
        None => ask,
    }
}

impl Windows {
    /// Shows a file dialog for an app, and waits for what someone picks. Nothing if they pick nothing. Not for the main
    /// thread. `name` is what the app is called, which the dialog says.
    pub fn ask(&self, id: &str, name: &str, ask: &Ask) -> Result<Vec<PathBuf>, String> {
        let what = ask.title.as_deref().unwrap_or(match (ask.save, ask.multiple) {
            (true, _) => "Save a file",
            (_, true) => "Open files",
            _ => "Open a file",
        });
        let mut dialog = dialog(&self.handle, self.over(id), &format!("{name}: {what}"));
        for t in &ask.types {
            dialog = dialog.add_filter(&t.name, &t.extensions.iter().map(String::as_str).collect::<Vec<_>>());
        }
        let picked = if ask.save {
            let dialog = match &ask.name {
                Some(name) => dialog.set_file_name(name),
                None => dialog,
            };
            dialog.blocking_save_file().map(|f| vec![f])
        } else if ask.multiple {
            dialog.blocking_pick_files()
        } else {
            dialog.blocking_pick_file().map(|f| vec![f])
        };
        picked.unwrap_or_default().into_iter().map(FilePath::into_path).collect::<Result<_, _>>().map_err(text)
    }

    /// A page of an app's downloads something. Gives back whether that goes on.
    pub(crate) fn download(self: &Arc<Self>, id: &str, event: DownloadEvent) -> bool {
        match event {
            DownloadEvent::Requested { url, destination } => match self.downloads.begin(id, url.as_str(), destination) {
                Ok(to) => *destination = to,
                Err(e) => {
                    eprintln!("{id}: a download has nowhere to go: {e}");
                    return false;
                }
            },
            DownloadEvent::Finished { url, success, .. } => {
                let Some(file) = self.downloads.end(id, url.as_str()) else { return true };
                let (windows, id) = (self.clone(), id.to_owned());
                // The dialog needs the main thread, which this is.
                std::thread::spawn(move || {
                    if success && windows.downloads.asking.lock().unwrap().insert(id.clone()) {
                        windows.keep(&id, &file);
                        windows.downloads.asking.lock().unwrap().remove(&id);
                    }
                    let _ = file.parent().map(fs::remove_dir_all);
                });
            }
            _ => {}
        }
        true
    }

    /// Asks where a file that came is to stay.
    fn keep(&self, id: &str, file: &Path) {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let app = self.state().views.values().find(|v| v.id == id).map_or_else(|| id.to_owned(), |v| v.app.clone());
        let Some(to) = dialog(&self.handle, self.over(id), &format!("{app}: Save a download")).set_file_name(name).blocking_save_file().and_then(|f| f.into_path().ok()) else { return };
        if let Err(e) = move_to(file, &to) {
            let problem = format!("{}: {e}", to.display());
            eprintln!("{id}: {problem}");
            self.handle.dialog().message(problem).title("The download can't be saved there").show(|_| {});
        }
    }
}

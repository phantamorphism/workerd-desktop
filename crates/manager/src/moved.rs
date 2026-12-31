//! Cell used to be called workerd desktop, and Workerd Manager kept everything in its own folders.
//! This brings them over the first time that Cell starts.

use std::fs::{self, File, TryLockError};
use std::io::ErrorKind;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixStream;
use std::path::Path;

use crate::Answer;
use crate::given::SOCKET;

const BEFORE: &str = "workerd-manager";
/// Any of these says that a folder is in use as the manager's own.
const OURS: [&str; 3] = ["apps", "apps.json", "settings.json"];

/// `data` and `logs` are where Cell keeps things. The old folders are beside them, so nothing is
/// copied: each one moves in one step, or not at all. Storage that the settings put elsewhere stays.
pub fn bring_over(data: &Path, logs: &Path) -> Answer<()> {
    let (old, old_logs) = (data.with_file_name(BEFORE), logs.with_file_name(BEFORE));
    let ours = |folder: &Path| OURS.iter().any(|name| folder.join(name).exists());
    if !ours(&old) || ours(data) {
        return Ok(());
    }
    if in_use(&old) {
        return Err("Workerd Manager, which is now called Cell, is still open. Close it, and open Cell again.".into());
    }
    let say = |e: std::io::Error| format!("can't bring over {}: {e}", old.display());
    // The command may have made this folder already, for an app that is one file.
    match fs::read_dir(data) {
        Ok(files) => {
            for file in files {
                let file = file.map_err(say)?;
                fs::rename(file.path(), old.join(file.file_name())).map_err(say)?;
            }
            fs::remove_dir(data).map_err(say)?;
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(say(e)),
    }
    fs::rename(&old, data).map_err(say)?;
    // If the list or the settings name something in the old folder, that path has to go on working.
    let names_old = |file: &str| fs::read_to_string(data.join(file)).is_ok_and(|text| text.contains(&*old.to_string_lossy()));
    if OURS[1..].iter().any(|file| names_old(file)) {
        symlink(data, &old).map_err(say)?;
    }
    // On a Mac, logs have a folder of their own. No app needs the old ones, so this may fail.
    if old_logs.is_dir() && !logs.exists() {
        let _ = fs::rename(&old_logs, logs);
    }
    Ok(())
}

/// The program's file was called manager before, and macOS names a folder of web storage after it.
/// All that apps keep there, such as localStorage, moves in one step. `kept` is the Library's WebKit
/// folder. What Cell has is never replaced.
pub fn bring_over_web_storage(kept: &Path) {
    let (old, new) = (kept.join("manager"), kept.join(env!("CARGO_BIN_NAME")));
    if old.is_dir() && !new.exists() && let Err(e) = fs::rename(&old, &new) {
        // The apps' own data is elsewhere, so they can still open.
        eprintln!("can't bring over {}: {e}", old.display());
    }
}

fn in_use(old: &Path) -> bool {
    let locked = |file: File| matches!(file.try_lock(), Err(TryLockError::WouldBlock));
    UnixStream::connect(old.join(SOCKET)).is_ok() || File::open(old.join("apps/supervisor.lock")).is_ok_and(locked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_old_manager_kept_comes_over_once() {
        let root = std::env::temp_dir().join(format!("wdt-moved-{}", std::process::id()));
        let (old, data, old_logs, logs) = (root.join(BEFORE), root.join("cell"), root.join("Logs").join(BEFORE), root.join("Logs/cell"));
        let write = |file: &Path, text: &str| {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        };
        let read = |file: &str| fs::read_to_string(data.join(file)).unwrap_or_default();
        bring_over(&data, &logs).unwrap();
        assert!(!data.exists(), "with nothing to bring over, nothing is made");

        write(&old.join("apps/a/port"), "1234");
        write(&old.join("apps.json"), "[]");
        write(&old_logs.join("a.log"), "said");
        write(&data.join("files/one/app.json"), "{}");
        let lock = File::create(old.join("apps/supervisor.lock")).unwrap();
        lock.lock().unwrap();
        assert!(bring_over(&data, &logs).unwrap_err().contains("still open"));
        assert!(old.join("apps.json").exists() && !data.join("apps.json").exists(), "an open manager keeps its data");
        drop(lock);

        bring_over(&data, &logs).unwrap();
        assert_eq!([read("apps.json"), read("apps/a/port"), read("files/one/app.json")], ["[]", "1234", "{}"]);
        assert!(!old.exists() && !old_logs.exists() && logs.join("a.log").exists());

        write(&old.join("apps.json"), "[1]");
        bring_over(&data, &logs).unwrap();
        assert_eq!(read("apps.json"), "[]", "what Cell has is never replaced");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn web_storage_comes_over_once() {
        let root = std::env::temp_dir().join(format!("wdt-moved-web-{}", std::process::id()));
        let write = |file: &str, text: &str| {
            let file = root.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        };
        bring_over_web_storage(&root);
        assert!(!root.exists(), "with nothing to bring over, nothing is made");
        write("manager/WebsiteDataStore/a/kept", "1");
        bring_over_web_storage(&root);
        write("manager/WebsiteDataStore/a/kept", "2");
        bring_over_web_storage(&root);
        assert_eq!(fs::read_to_string(root.join("Cell/WebsiteDataStore/a/kept")).unwrap(), "1");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_path_into_the_old_folder_goes_on_working() {
        let root = std::env::temp_dir().join(format!("wdt-moved-in-{}", std::process::id()));
        let (old, data) = (root.join(BEFORE), root.join("cell"));
        fs::create_dir_all(old.join("mine")).unwrap();
        // With the storage elsewhere, there is no apps folder.
        fs::write(old.join("settings.json"), serde_json::json!({ "storage": old.join("mine") }).to_string()).unwrap();
        bring_over(&data, &data.join("logs")).unwrap();
        assert!(data.join("mine").is_dir() && old.join("mine").is_dir() && old.is_symlink());
        bring_over(&data, &data.join("logs")).unwrap();
        fs::remove_dir_all(&root).unwrap();
    }
}

//! Secret values. They live in the system's keychain and never in app.json or a log. A machine with no
//! keychain, such as a container, can have them in a file that only its user can read.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use keyring::{Entry, Error};

const SERVICE: &str = "cell";
/// Cell's name before. What was saved under it is still read, until it's saved again or deleted.
const BEFORE: &str = "workerd-desktop";

static FILE: OnceLock<PathBuf> = OnceLock::new();
static TURN: Mutex<()> = Mutex::new(());

/// Keeps secrets in this file from now on, and leaves the keychain alone. Call it before anything else here.
pub fn keep_in(file: PathBuf) {
    let _ = FILE.set(file);
}

/// The file that has them, if they aren't in the keychain.
pub fn file() -> Option<&'static Path> {
    FILE.get().map(PathBuf::as_path)
}

type Kept = BTreeMap<String, BTreeMap<String, String>>;

fn read(file: &Path) -> Result<Kept, String> {
    match fs::read(file) {
        // Where it's wrong, and not what's there, since that may be a secret.
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("{}: line {} isn't {{ \"app id\": {{ \"NAME\": \"value\" }} }}", file.display(), e.line())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Kept::new()),
        Err(e) => Err(format!("{}: {e}", file.display())),
    }
}

fn change(file: &Path, f: impl FnOnce(&mut Kept)) -> Result<(), String> {
    let _turn = TURN.lock().unwrap();
    let mut kept = read(file)?;
    f(&mut kept);
    let temp = file.with_extension("tmp");
    // The first secret can come before anything else that Cell keeps.
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    }
    let _ = fs::remove_file(&temp);
    let write = || {
        let mut to = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temp)?;
        to.write_all(serde_json::to_string_pretty(&kept)?.as_bytes())?;
        fs::rename(&temp, file)
    };
    write().map_err(|e| format!("{}: {e}", file.display()))
}

fn entry(service: &str, app: &str, name: &str) -> Result<Entry, String> {
    Entry::new(&format!("{service}/{app}"), name).map_err(|e| e.to_string())
}

fn why(e: &Error) -> String {
    match e {
        Error::PlatformFailure(_) | Error::NoStorageAccess(_) => format!("{e}. Where there is no keychain, CELL_SECRETS=file keeps them in a file"),
        _ => e.to_string(),
    }
}

pub fn get(app: &str, name: &str) -> Result<Option<String>, String> {
    if let Some(file) = FILE.get() {
        return Ok(read(file)?.get(app).and_then(|a| a.get(name)).cloned());
    }
    for service in [SERVICE, BEFORE] {
        match entry(service, app, name)?.get_password() {
            Ok(value) => return Ok(Some(value)),
            Err(Error::NoEntry) => {}
            Err(e) => return Err(format!("can't read the secret {name}: {}", why(&e))),
        }
    }
    Ok(None)
}

pub fn set(app: &str, name: &str, value: &str) -> Result<(), String> {
    if let Some(file) = FILE.get() {
        return change(file, |all| drop(all.entry(app.to_owned()).or_default().insert(name.to_owned(), value.to_owned())));
    }
    entry(SERVICE, app, name)?.set_password(value).map_err(|e| format!("can't save the secret {name}: {}", why(&e)))
}

pub fn delete(app: &str, name: &str) -> Result<(), String> {
    if let Some(file) = FILE.get() {
        return change(file, |all| drop(all.get_mut(app).and_then(|a| a.remove(name))));
    }
    for service in [SERVICE, BEFORE] {
        match entry(service, app, name)?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => {}
            Err(e) => return Err(format!("can't delete the secret {name}: {}", why(&e))),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_file_of_secrets_is_for_its_user_only() {
        let file = std::env::temp_dir().join(format!("wdt-secrets-{}.json", std::process::id()));
        change(&file, |all| drop(all.entry("a".into()).or_default().insert("KEY".into(), "1".into()))).unwrap();
        change(&file, |all| drop(all.entry("b".into()).or_default().insert("KEY".into(), "2".into()))).unwrap();
        let kept = read(&file).unwrap();
        assert_eq!((kept["a"]["KEY"].as_str(), kept["b"]["KEY"].as_str()), ("1", "2"));
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        fs::write(&file, r#"{"a":"hush"}"#).unwrap();
        assert!(!read(&file).unwrap_err().contains("hush"));
        fs::remove_file(file).unwrap();
    }
}

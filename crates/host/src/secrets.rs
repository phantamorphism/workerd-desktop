//! Secret values. They live in the system's keychain and never in app.json or a log.

use keyring::{Entry, Error};

fn entry(app: &str, name: &str) -> Result<Entry, String> {
    Entry::new(&format!("workerd-desktop/{app}"), name).map_err(|e| e.to_string())
}

pub fn get(app: &str, name: &str) -> Result<Option<String>, String> {
    match entry(app, name)?.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("can't read the secret {name}: {e}")),
    }
}

pub fn set(app: &str, name: &str, value: &str) -> Result<(), String> {
    entry(app, name)?.set_password(value).map_err(|e| format!("can't save the secret {name}: {e}"))
}

pub fn delete(app: &str, name: &str) -> Result<(), String> {
    match entry(app, name)?.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("can't delete the secret {name}: {e}")),
    }
}

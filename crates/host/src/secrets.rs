//! Secret values. They live in the system's keychain and never in app.json or a log.

use keyring::{Entry, Error};

const SERVICE: &str = "cell";
/// Cell's name before. What was saved under it is still read, until it's saved again or deleted.
const BEFORE: &str = "workerd-desktop";

fn entry(service: &str, app: &str, name: &str) -> Result<Entry, String> {
    Entry::new(&format!("{service}/{app}"), name).map_err(|e| e.to_string())
}

pub fn get(app: &str, name: &str) -> Result<Option<String>, String> {
    for service in [SERVICE, BEFORE] {
        match entry(service, app, name)?.get_password() {
            Ok(value) => return Ok(Some(value)),
            Err(Error::NoEntry) => {}
            Err(e) => return Err(format!("can't read the secret {name}: {e}")),
        }
    }
    Ok(None)
}

pub fn set(app: &str, name: &str, value: &str) -> Result<(), String> {
    entry(SERVICE, app, name)?.set_password(value).map_err(|e| format!("can't save the secret {name}: {e}"))
}

pub fn delete(app: &str, name: &str) -> Result<(), String> {
    for service in [SERVICE, BEFORE] {
        match entry(service, app, name)?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => {}
            Err(e) => return Err(format!("can't delete the secret {name}: {e}")),
        }
    }
    Ok(())
}

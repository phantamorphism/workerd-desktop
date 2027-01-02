//! What someone filled in for the settings that an app names in `app.json`. It's for this computer only, so it lies beside
//! the app's data, in a file that anyone can read and edit, and backups leave it out.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Mutex;

use serde_json::Value;

pub(crate) const FILE: &str = "settings.json";

static TURN: Mutex<()> = Mutex::new(());

pub type Filled = BTreeMap<String, Value>;

/// What's filled in, by the settings' names. `state` is the app's own folder of data.
pub fn read(state: &Path) -> Result<Filled, String> {
    let file = state.join(FILE);
    match fs::read(&file) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", file.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Filled::new()),
        Err(e) => Err(format!("{}: {e}", file.display())),
    }
}

/// Fills one in, or with nothing leaves it to the app again. It counts from the app's next start.
pub fn set(state: &Path, name: &str, value: Option<Value>) -> Result<(), String> {
    let _turn = TURN.lock().unwrap();
    let mut all = read(state)?;
    let had = match value {
        Some(value) => all.insert(name.to_owned(), value),
        None => all.remove(name),
    };
    if had.is_none() && !all.contains_key(name) {
        return Ok(());
    }
    let (file, temp) = (state.join(FILE), state.join("settings.tmp"));
    let text = serde_json::to_string_pretty(&all).expect("plain data") + "\n";
    fs::create_dir_all(state).and_then(|()| fs::write(&temp, text)).and_then(|()| fs::rename(&temp, &file)).map_err(|e| format!("{}: {e}", file.display()))
}

//! Cell's own settings, kept in one file beside its list of apps.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use cell_host::Place;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::backup::Backup;
use crate::market::Source;
use crate::{Answer, replace};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Where an app's windows open, unless someone moved one.
    pub place: Place,
    /// Start the apps that ran when the manager last closed.
    pub resume: bool,
    pub save_logs: bool,
    /// Look once a day for new versions: of the apps that came from Git, and of Cell itself where it runs from a clone.
    pub updates: bool,
    /// Have the system hold each app's workerd to what the app needs, where it can.
    pub sandbox: bool,
    /// How big an app's log file gets before a new one takes its place.
    pub log_megabytes: u32,
    /// Whether the sidebar is only a strip of icons.
    pub folded: bool,
    /// Folders, when they aren't the usual ones.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logs: Option<PathBuf>,
    /// Where the marketplace looks, besides what comes with the manager.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Source>,
    #[serde(skip_serializing_if = "Backup::is_usual")]
    pub backup: Backup,
    /// Settings of another version of Cell. They stay in the file for when that one runs again.
    #[serde(flatten)]
    pub others: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { place: Place::Inside, resume: true, save_logs: true, updates: true, sandbox: true, log_megabytes: 10, folded: false, storage: None, logs: None, sources: Vec::new(), backup: Backup::default(), others: Map::new() }
    }
}

pub struct Store {
    file: PathBuf,
    /// Where data and logs go when the settings don't say.
    usual: (PathBuf, PathBuf),
    now: Mutex<Settings>,
    /// Settings of ours with a value that only another version of Cell knows. The usual one counts here, and
    /// the file keeps what it says until someone changes that setting.
    unread: Mutex<Map<String, Value>>,
}

/// These can't fall back to the usual folder, which would look like a lot of apps with no data.
const NEEDED: [&str; 2] = ["storage", "logs"];

/// Another version of Cell may have written this, and its settings shouldn't keep this one from starting.
fn read(bytes: &[u8]) -> serde_json::Result<(Settings, Map<String, Value>)> {
    let (mut known, mut unread) = (Map::new(), Map::new());
    for (name, value) in serde_json::from_slice::<Map<_, _>>(bytes)? {
        let alone = Map::from_iter([(name.clone(), value.clone())]);
        let fits = NEEDED.contains(&name.as_str()) || serde_json::from_value::<Settings>(alone.into()).is_ok();
        if fits { &mut known } else { &mut unread }.insert(name, value);
    }
    Ok((serde_json::from_value(known.into())?, unread))
}

impl Store {
    pub fn load(file: PathBuf, storage: PathBuf, logs: PathBuf) -> Answer<Self> {
        let (now, unread) = match fs::read(&file) {
            Ok(bytes) => read(&bytes).map_err(|e| format!("{}: {e}", file.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Settings::default(), Map::new()),
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        Ok(Self { file, usual: (storage, logs), now: Mutex::new(now), unread: Mutex::new(unread) })
    }

    pub fn get(&self) -> Settings {
        self.now.lock().unwrap().clone()
    }

    pub fn change(&self, f: impl FnOnce(&mut Settings)) -> Answer<Settings> {
        let mut now = self.now.lock().unwrap();
        let mut next = now.clone();
        f(&mut next);
        next.log_megabytes = next.log_megabytes.clamp(1, 1000);
        // The usual folder needs no mention, so it still follows the usual one later.
        next.storage.take_if(|s| *s == self.usual.0);
        next.logs.take_if(|l| *l == self.usual.1);
        let (Ok(Value::Object(before)), Ok(Value::Object(mut after))) = (serde_json::to_value(&*now), serde_json::to_value(&next)) else { unreachable!("settings are an object") };
        let mut unread = self.unread.lock().unwrap();
        let mut still = unread.clone();
        still.retain(|name, _| before.get(name) == after.get(name));
        after.extend(still.clone());
        replace(&self.file, serde_json::to_string_pretty(&after).map_err(|e| e.to_string())?.as_bytes())?;
        (*now, *unread) = (next.clone(), still);
        Ok(next)
    }

    pub fn storage(&self) -> PathBuf {
        self.get().storage.unwrap_or_else(|| self.usual.0.clone())
    }

    pub fn logs(&self) -> PathBuf {
        self.get().logs.unwrap_or_else(|| self.usual.1.clone())
    }

    pub fn usual_storage(&self) -> &Path {
        &self.usual.0
    }

    pub fn usual_logs(&self) -> &Path {
        &self.usual.1
    }
}

/// The folder to use when someone picks `picked`: that one if it's empty, or else a new one in it,
/// so that nothing gets mixed up with files that are there.
pub fn room_in(picked: &Path, name: &str) -> Answer<PathBuf> {
    let io = |e: std::io::Error| format!("{}: {e}", picked.display());
    if !picked.is_absolute() {
        return Err("give the whole path of the folder".into());
    }
    if !picked.exists() || fs::read_dir(picked).map_err(io)?.next().is_none() {
        return Ok(picked.to_owned());
    }
    let inner = picked.join(name);
    if inner.exists() && fs::read_dir(&inner).map_err(io)?.next().is_some() {
        return Err(format!("{} has files in it already", inner.display()));
    }
    Ok(inner)
}

/// Moves a folder of data, with nothing using it. Gives back where the old copy is, if one stays:
/// on another disk the files are copied, and the old ones are only set aside.
pub fn move_folder(from: &Path, to: &Path) -> Answer<Option<PathBuf>> {
    let io = |at: &Path, e: std::io::Error| format!("{}: {e}", at.display());
    if to.starts_with(from) || from.starts_with(to) {
        return Err("choose a folder outside the one in use".into());
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
    }
    // Only an empty folder goes, so nothing can be lost here.
    match fs::remove_dir(to) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(to, e)),
        _ => {}
    }
    match fs::rename(from, to) {
        Ok(()) => return Ok(None),
        Err(e) if e.kind() != std::io::ErrorKind::CrossesDevices => return Err(io(from, e)),
        Err(_) => {}
    }
    if let Err(e) = copy(from, to) {
        // What was copied so far is ours, and the folder was empty before.
        let _ = fs::remove_dir_all(to);
        return Err(e);
    }
    let aside = (1..).map(|n| from.with_extension(format!("moved-{n}"))).find(|p| !p.exists()).unwrap();
    fs::rename(from, &aside).map_err(|e| io(from, e))?;
    Ok(Some(aside))
}

pub fn copy(from: &Path, to: &Path) -> Answer<()> {
    let at = |p: &Path| { let p = p.display().to_string(); move |e: std::io::Error| format!("{p}: {e}") };
    fs::create_dir(to).map_err(at(to))?;
    fs::set_permissions(to, fs::metadata(from).map_err(at(from))?.permissions()).map_err(at(to))?;
    for entry in fs::read_dir(from).map_err(at(from))? {
        let entry = entry.map_err(at(from))?;
        let (old, new, kind) = (entry.path(), to.join(entry.file_name()), entry.file_type().map_err(at(from))?);
        if kind.is_dir() {
            copy(&old, &new)?;
        } else if kind.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(&old).map_err(at(&old))?, &new).map_err(at(&new))?;
        } else if kind.is_file() {
            fs::copy(&old, &new).map_err(at(&old))?;
        }
    }
    Ok(())
}

pub fn size(folder: &Path) -> u64 {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_moves_whole_and_never_into_other_files() {
        let temp = std::env::temp_dir().join(format!("wdt-settings-{}", std::process::id()));
        let (old, busy) = (temp.join("old"), temp.join("busy"));
        fs::create_dir_all(old.join("app/objects")).unwrap();
        fs::write(old.join("app/objects/a.sqlite"), "data").unwrap();
        fs::create_dir_all(&busy).unwrap();
        fs::write(busy.join("mine.txt"), "mine").unwrap();

        let to = room_in(&busy, "storage").unwrap();
        assert_eq!(to, busy.join("storage"));
        assert!(move_folder(&old, &old.join("app/new")).is_err());
        assert_eq!(move_folder(&old, &to), Ok(None));
        assert_eq!(fs::read_to_string(to.join("app/objects/a.sqlite")).unwrap(), "data");
        assert!(!old.exists() && busy.join("mine.txt").exists());
        assert!(room_in(&busy, "storage").is_err());
        assert!(move_folder(&to, &busy).is_err() && busy.join("mine.txt").exists());

        copy(&to, &temp.join("copy")).unwrap();
        assert_eq!(size(&temp.join("copy")), 4);
        fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn a_file_without_a_setting_gets_the_usual_one() {
        let s: Settings = serde_json::from_str(r#"{ "place": "own" }"#).unwrap();
        assert_eq!(s, Settings { place: Place::Own, ..Settings::default() });
    }

    #[test]
    fn what_another_version_wrote_stays_in_the_file() {
        let temp = std::env::temp_dir().join(format!("wdt-others-{}", std::process::id()));
        fs::create_dir_all(&temp).unwrap();
        let file = temp.join("settings.json");
        let load = || Store::load(file.clone(), temp.join("apps"), temp.join("logs"));
        let saved = || serde_json::from_slice::<Value>(&fs::read(&file).unwrap()).unwrap();
        let later = serde_json::json!({ "place": "elsewhere", "theme": { "dark": true }, "resume": false, "sources": [{ "later": { "url": "x" } }, { "folder": "/a" }] });
        fs::write(&file, later.to_string()).unwrap();

        let store = load().unwrap();
        let now = store.get();
        assert_eq!((now.place, now.resume, now.sources.len()), (Place::Inside, false, 2));
        store.change(|s| s.log_megabytes = 20).unwrap();
        for name in ["place", "theme", "resume", "sources"] {
            assert_eq!(saved()[name], later[name], "{name}");
        }
        store.change(|s| s.place = Place::Own).unwrap();
        assert_eq!(saved()["place"], "own", "someone chose another");
        store.change(|s| s.place = Place::Inside).unwrap();
        assert_eq!(saved()["place"], "inside");

        fs::write(&file, r#"{ "storage": { "later": 1 } }"#).unwrap();
        assert!(load().is_err(), "apps without their data would be worse than no start");
        fs::write(&file, "[").unwrap();
        assert!(load().is_err());
        fs::remove_dir_all(temp).unwrap();
    }
}

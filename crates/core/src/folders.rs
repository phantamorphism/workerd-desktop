//! The folders that someone chose for apps. An app names what it wants in `app.json`, and what it got is here, in the
//! list of apps. So its own file can't say where a folder is, and it goes without one until someone chooses.

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cell_host::{App, Chosen, secrets};
use serde::{Deserialize, Serialize};

use crate::apps::{Asked, Registry};
use crate::backup::To;
use crate::settings::Store;
use crate::{Answer, Core, home};

/// What someone chose for one of an app's folders.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Picked {
    /// Where it really is, with no link on the way.
    pub folder: PathBuf,
    /// Whether the app may change and delete what's in it. What's here is what someone agreed to, so an app that asks
    /// for more than before still only reads.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub write: bool,
}

/// A folder that an app asks for, with what came of it.
#[derive(Serialize)]
pub struct Shown {
    #[serde(flatten)]
    asked: Asked,
    picked: Option<Picked>,
    /// Why the app can't use it now.
    problem: Option<String>,
    /// What runs from in there, which the app could change.
    programs: Vec<String>,
}

/// A folder that someone may choose.
#[derive(Serialize)]
pub struct Found {
    folder: PathBuf,
    programs: Vec<String>,
}

/// Looks up what was chosen, for the host.
pub(crate) struct Folders {
    pub registry: Arc<Registry>,
    pub store: Arc<Store>,
    pub data: PathBuf,
}

impl Folders {
    /// What an app has for one of its folders now.
    pub fn chosen(&self, id: &str, name: &str) -> Option<Chosen> {
        let Picked { folder, write } = self.registry.picked(id, name)?;
        // Cell's data may have moved there since.
        let refused = self.refused(&folder);
        Some(Chosen { path: folder, write, refused })
    }

    /// Why no app can have this folder, if that's so. Whoever reads Cell's own data can act as its user in Cell, or as
    /// another app, and a home folder has what starts when someone logs in.
    fn refused(&self, folder: &Path) -> Option<String> {
        let real = |p: PathBuf| p.canonicalize().unwrap_or(p);
        // On a Mac all of a user's files are in here once more.
        if folder.starts_with("/System") {
            return Some("It's a folder of the system's. Choose another one".into());
        }
        if home().is_ok_and(|home| holds(folder, &real(home))) {
            return Some("It has your whole home folder in it. Choose a folder in there instead".into());
        }
        self.place(|place| holds(folder, place) || holds(place, folder)).map(|what| format!("{what} would be in an app's reach. Choose another folder"))
    }

    /// The same for one file, which someone picked in a dialog or wants to save there.
    pub fn refuses_file(&self, file: &Path) -> Option<String> {
        let (folder, name) = (file.parent()?.canonicalize().ok()?, file.file_name()?);
        let real = file.canonicalize().unwrap_or_else(|_| folder.join(name));
        self.place(|place| *place == real || real.ancestors().skip(1).any(|a| a == place)).map(|what| format!("{} is among Cell's own files: {}. No app can have that", name.to_string_lossy(), what.to_lowercase()))
    }

    /// Which of the places that are Cell's own this is so for, in words.
    fn place(&self, is: impl Fn(&Path) -> bool) -> Option<&'static str> {
        let real = |p: PathBuf| p.canonicalize().unwrap_or(p);
        let backups = match self.store.get().backup.to {
            Some(To::Folder(dir)) => Some((dir, "Backups of all apps")),
            _ => None,
        };
        let secrets = secrets::file().map(|file| (file.to_owned(), "The apps' secrets"));
        [(self.data.clone(), "Cell's own data"), (self.store.storage(), "The data of all apps"), (self.store.logs(), "The logs of all apps")]
            .into_iter()
            .chain(backups)
            .chain(secrets)
            .map(|(place, what)| (real(place), what))
            .find(|(place, _)| is(place))
            .map(|(_, what)| what)
    }

    /// The apps that run from in there, and Cell. An app that can change those can run programs here.
    fn programs(&self, folder: &Path) -> Vec<String> {
        let cell = std::env::current_exe().and_then(|p| p.canonicalize()).is_ok_and(|p| p.starts_with(folder));
        let apps = self.registry.all().into_iter().filter(|e| e.dir.starts_with(folder) || folder.starts_with(&e.dir)).map(|e| e.name);
        cell.then(|| "Cell itself".to_owned()).into_iter().chain(apps).collect()
    }
}

/// Whether `outer` is `inner` or has it somewhere inside. A folder can be in two places, such as through a mount, so this
/// asks the disk as well.
fn holds(outer: &Path, inner: &Path) -> bool {
    let id = |p: &Path| fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
    let it = id(outer);
    inner.starts_with(outer) || (it.is_some() && inner.ancestors().any(|a| id(a) == it))
}

/// Why a folder that was chosen can't be read now.
fn problem(folder: &Path) -> Option<String> {
    match fs::symlink_metadata(folder) {
        Ok(m) if !m.is_dir() => return Some("It isn't a folder any more. Choose it again".into()),
        Err(e) if e.kind() == ErrorKind::NotFound => return Some("It isn't there now. It may be on a disk that isn't connected, or have another name".into()),
        _ => {}
    }
    match fs::read_dir(folder) {
        Err(e) if e.kind() == ErrorKind::PermissionDenied && cfg!(target_os = "macos") => Some("macOS doesn't let Cell in there. Allow it in System Settings, under Privacy & Security, Files and Folders".into()),
        Err(e) => Some(e.to_string()),
        Ok(_) => None,
    }
}

impl Core {
    fn asked(&self, id: &str, name: &str) -> Answer<Asked> {
        let app = App::load(&self.registry.find(id)?.dir)?;
        Asked::all(&app).into_iter().find(|a| a.name == name).ok_or_else(|| format!("{} doesn't ask for a folder called {name}", app.name))
    }

    /// The folders that an app asks for.
    pub(crate) fn folders_of(&self, id: &str) -> Answer<Vec<Shown>> {
        let entry = self.registry.find(id)?;
        let show = |asked: Asked| {
            let picked = entry.picked.get(&asked.name).cloned();
            let at = picked.as_ref().map(|p| p.folder.as_path());
            Shown { problem: at.and_then(|at| self.folders.refused(at).or_else(|| problem(at))), programs: at.map(|at| self.folders.programs(at)).unwrap_or_default(), asked, picked }
        };
        Ok(Asked::all(&App::load(&entry.dir)?).into_iter().map(show).collect())
    }

    /// Whether an app can have this folder, and what to know first.
    pub(crate) fn look_at_folder(&self, dir: &Path) -> Answer<Found> {
        if !dir.is_absolute() {
            return Err("give the whole path of the folder".into());
        }
        let folder = dir.canonicalize().map_err(|e| format!("{}: {e}", dir.display()))?;
        if !folder.is_dir() {
            return Err(format!("{} isn't a folder", folder.display()));
        }
        match self.folders.refused(&folder) {
            Some(why) => Err(why),
            None => Ok(Found { programs: self.folders.programs(&folder), folder }),
        }
    }

    /// Gives an app a folder, in place of the one that it had.
    pub(crate) fn pick_folder(&self, id: &str, name: &str, dir: &Path, write: bool) -> Answer<()> {
        let asked = self.asked(id, name)?;
        let picked = Picked { folder: self.look_at_folder(dir)?.folder, write: write && asked.write };
        self.registry.edit(id, |e| drop(e.picked.insert(name.to_owned(), picked.clone())))?;
        self.events.tell("apps", ());
        Ok(())
    }

    /// Takes it away again. What's in it stays as it is.
    pub(crate) fn drop_folder(&self, id: &str, name: &str) -> Answer<()> {
        self.registry.edit(id, |e| drop(e.picked.remove(name)))?;
        self.events.tell("apps", ());
        Ok(())
    }

    /// Forgets what was chosen for a name that an app no longer has, once it runs without it, and that it may write
    /// where it only reads now. If it asks again one day, someone says so again.
    pub(crate) fn tidy_folders(&self, id: &str) -> Answer<()> {
        let (entry, Some(app)) = (self.registry.find(id)?, self.host().app(id)) else { return Ok(()) };
        let fits = |name: &String, p: &Picked| app.folders.get(name).is_some_and(|f| f.write || !p.write);
        if entry.picked.iter().all(|(name, p)| fits(name, p)) {
            return Ok(());
        }
        self.registry.edit(id, |e| {
            e.picked.retain(|name, _| app.folders.contains_key(name));
            e.picked.iter_mut().for_each(|(name, p)| p.write &= app.folders[name].write);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_app_gets_what_cell_keeps_for_itself() {
        let temp = std::env::temp_dir().join(format!("wdt-picks-{}", std::process::id()));
        for dir in ["data/apps", "mine/photos", "mine/app", "disk/backups", "data-too"] {
            fs::create_dir_all(temp.join(dir)).unwrap();
        }
        let temp = temp.canonicalize().unwrap();
        fs::write(temp.join("mine/app/app.json"), r#"{"id":"a.b","name":"A","compatibilityDate":"2026-12-01","workers":{"web":{"main":"a.js"}}}"#).unwrap();
        let registry = Arc::new(Registry::load(temp.join("data/apps.json")).unwrap());
        registry.add(&temp.join("mine/app"), None).unwrap();
        let store = Arc::new(Store::load(temp.join("data/settings.json"), temp.join("data/apps"), temp.join("data/logs")).unwrap());
        store.change(|s| s.backup.to = Some(To::Folder(temp.join("disk/backups")))).unwrap();
        let folders = Folders { registry: registry.clone(), store: store.clone(), data: temp.join("data") };
        for (dir, ok) in [("data", false), ("data/apps", false), ("", false), ("disk", false), ("disk/backups", false), ("mine", true), ("mine/photos", true), ("data-too", true)] {
            assert_eq!(folders.refused(&temp.join(dir)).is_none(), ok, "{dir}");
        }
        assert!(folders.refused(Path::new("/")).is_some() && ["/System", "/System/Volumes/Data", "/System/Volumes/Data/Users"].iter().all(|p| folders.refused(Path::new(p)).is_some()) && folders.refused(&home().unwrap()).is_some());
        assert_eq!((folders.programs(&temp.join("mine")), folders.programs(&temp.join("mine/photos"))), (vec!["A".to_owned()], vec![]));

        // What was fine when it was chosen may not be later.
        registry.edit("a.b", |e| drop(e.picked.insert("photos".into(), Picked { folder: temp.join("mine/photos"), write: true }))).unwrap();
        assert_eq!(folders.chosen("a.b", "photos").unwrap().refused, None);
        store.change(|s| s.backup.to = Some(To::Folder(temp.join("mine/photos/backups")))).unwrap();
        assert!(folders.chosen("a.b", "photos").unwrap().refused.is_some());
        assert_eq!((folders.chosen("a.b", "other"), folders.chosen("a.c", "photos")), (None, None));
        // It stays with the app in the list, and goes with it.
        assert_eq!(Registry::load(temp.join("data/apps.json")).unwrap().picked("a.b", "photos").unwrap().folder, temp.join("mine/photos"));
        fs::remove_dir_all(temp).unwrap();
    }
}

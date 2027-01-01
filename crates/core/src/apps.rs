//! The apps that Cell knows, and what each one says about itself.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use cell_host::config::{Added, Extends, FILE, Gives, Network};
use cell_host::{App, Place, Status};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::{Answer, replace};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub dir: PathBuf,
    /// Kept from when app.json could last be read, so a broken one can still be stopped and fixed.
    pub id: String,
    pub name: String,
    /// Whether it was running when Cell last ended. If so, it starts again with it.
    pub on: bool,
    /// Windows that someone moved, and where to. The others go where the settings say.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", deserialize_with = "known_places")]
    pub places: BTreeMap<String, Place>,
    /// What another version of Cell says about it. That stays in the file for when that one runs again.
    #[serde(flatten)]
    pub others: Map<String, Value>,
}

fn known_places<'de, D: Deserializer<'de>>(from: D) -> Result<BTreeMap<String, Place>, D::Error> {
    let all = BTreeMap::<String, Value>::deserialize(from)?;
    Ok(all.into_iter().filter_map(|(name, place)| Some((name, serde_json::from_value(place).ok()?))).collect())
}

/// The list of apps, kept in one file.
pub struct Registry {
    file: PathBuf,
    entries: Mutex<Vec<Entry>>,
    /// Apps that only another version of Cell can read. They stay in the file, after the others.
    unread: Vec<Value>,
}

impl Registry {
    pub fn load(file: PathBuf) -> Answer<Self> {
        let all: Vec<Value> = match fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", file.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        let (mut entries, mut unread) = (Vec::new(), Vec::new());
        for one in all {
            match serde_json::from_value(one.clone()) {
                Ok(entry) => entries.push(entry),
                Err(e) => {
                    eprintln!("{}: this Cell can't read {}: {e}", file.display(), one["name"]);
                    unread.push(one);
                }
            }
        }
        Ok(Self { file, entries: Mutex::new(entries), unread })
    }

    pub fn change<T>(&self, f: impl FnOnce(&mut Vec<Entry>) -> Answer<T>) -> Answer<T> {
        let mut entries = self.entries.lock().unwrap();
        let mut next = entries.clone();
        let result = f(&mut next)?;
        let mut all = next.iter().map(serde_json::to_value).collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        all.extend(self.unread.iter().cloned());
        replace(&self.file, serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?.as_bytes())?;
        *entries = next;
        Ok(result)
    }

    pub fn all(&self) -> Vec<Entry> {
        self.entries.lock().unwrap().clone()
    }

    /// Only folders that were added can be read, written or run.
    pub fn find(&self, id: &str) -> Answer<Entry> {
        self.all().into_iter().find(|e| e.id == id).ok_or_else(|| format!("{id} isn't in the list"))
    }

    pub fn edit(&self, id: &str, f: impl Fn(&mut Entry)) -> Answer<()> {
        self.change(|all| {
            all.iter_mut().filter(|e| e.id == id).for_each(f);
            Ok(())
        })
    }

    pub fn set_on(&self, id: &str, on: bool) -> Answer<()> {
        self.edit(id, |e| e.on = on)
    }

    pub fn add(&self, dir: &Path) -> Answer<String> {
        let dir = folder(dir)?;
        let app = App::load(&dir)?;
        if self.unread.iter().any(|one| one["id"] == *app.id) {
            return Err(format!("{} is in the list already, added by another version of Cell that this one can't follow", app.name));
        }
        self.change(|all| {
            if let Some(same) = all.iter().find(|e| e.id == app.id) {
                return Err(if same.dir == dir {
                    format!("{} is in the list already", app.name)
                } else {
                    format!("{} has the same id, {}. Two apps with one id would share their data.", same.dir.display(), app.id)
                });
            }
            all.push(Entry { dir, id: app.id.clone(), name: app.name, on: false, places: BTreeMap::new(), others: Map::new() });
            Ok(app.id)
        })
    }

    /// The entry of the app in `dir`, which is added if it isn't in the list yet.
    pub fn listed(&self, dir: &Path) -> Answer<Entry> {
        let dir = folder(dir)?;
        match self.all().into_iter().find(|e| e.dir == dir) {
            Some(entry) => Ok(entry),
            None => self.find(&self.add(&dir)?),
        }
    }
}

/// Someone may give the file rather than its folder.
pub fn folder(dir: &Path) -> Answer<PathBuf> {
    let dir = if dir.file_name().is_some_and(|f| f == FILE) { dir.parent().unwrap_or(dir) } else { dir };
    dir.canonicalize().map_err(|e| format!("{}: {e}", dir.display()))
}

/// What an app is to other apps and to lists of apps, from its app.json.
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Links {
    accepts: Vec<String>,
    extends: Option<Extends>,
    /// What it calls of the app it extends.
    uses: Vec<String>,
    /// The kinds of binding that it adds to Cell.
    kinds: Vec<NewKind>,
    /// What it uses of the kinds that extensions add.
    shares: Vec<Added>,
    /// Its topics that other apps can follow, and those of others that it follows, as `<app>/<topic>`.
    topics: Vec<String>,
    follows: Vec<String>,
    /// Whether it has a picture of its own.
    icon: bool,
    /// The paths that others can reach once it's shared. Nothing when it doesn't say.
    outside: Option<Vec<String>>,
}

/// A kind of binding that an extension adds, as the list of kinds shows it.
#[derive(Serialize)]
struct NewKind {
    /// How a binding names it: the extension's id, and the kind's in it.
    from: String,
    name: String,
    about: String,
    gives: Gives,
}

impl Links {
    fn of(app: App) -> Self {
        let uses = app.uses().into_iter().map(str::to_owned).collect();
        let shares = app.added().into_iter().map(|(a, _)| a.clone()).collect();
        let kinds = app.kinds.iter().map(|(id, k)| NewKind { from: format!("{}/{id}", app.id), name: k.name.clone(), about: k.about.clone(), gives: k.gives }).collect();
        let topics = app.shares().map(str::to_owned).collect();
        let follows = app.follows().into_iter().map(|(id, topic)| format!("{id}/{topic}")).collect();
        Self { topics, follows, uses, kinds, shares, icon: app.icon.is_some(), outside: app.outside, accepts: app.accepts, extends: app.extends }
    }
}

#[derive(Serialize)]
pub struct Listed {
    #[serde(flatten)]
    entry: Entry,
    #[serde(flatten)]
    links: Links,
    status: Status,
}

impl Listed {
    pub fn of(entry: Entry, status: Status) -> Self {
        Self { status, links: App::load(&entry.dir).map(Links::of).unwrap_or_default(), entry }
    }
}

/// What a folder holds, to show before it's added.
#[derive(Serialize)]
pub struct Found {
    pub dir: PathBuf,
    pub id: String,
    name: String,
    description: Option<String>,
    version: Option<String>,
    /// Whether it opens windows, so that there's something to see.
    windows: bool,
    #[serde(flatten)]
    links: Links,
    /// The widest network access that any of its workers has.
    network: Network,
    /// Folders that answer also without being one of its windows.
    public: Vec<String>,
    services: Vec<String>,
    secrets: Vec<String>,
}

pub fn look(dir: &Path) -> Answer<Found> {
    let dir = folder(dir)?;
    let app = App::load(&dir)?;
    let has = |n| app.workers.values().any(|w| w.network == n);
    Ok(Found {
        dir,
        description: app.description.clone(),
        version: app.version.clone(),
        windows: !app.windows.is_empty(),
        id: app.id.clone(),
        name: app.name.clone(),
        network: if has(Network::All) { Network::All } else if has(Network::Public) { Network::Public } else { Network::None },
        public: app.public.clone(),
        services: app.services.values().map(|s| &s.command).chain(app.jobs.values().map(|j| &j.command)).map(|c| c.join(" ")).collect(),
        secrets: app.secrets(),
        links: Links::of(app),
    })
}

/// What's wrong with an app.json, if anything.
pub fn check(id: &str, text: &str) -> Option<String> {
    match App::parse(text) {
        Err(e) => Some(e),
        Ok(app) if app.id != id => Some(format!("{FILE}, id: it names the app's data and secrets, so it has to stay {id}")),
        Ok(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_another_version_listed_stays_in_the_list() {
        let temp = std::env::temp_dir().join(format!("wdt-apps-{}", std::process::id()));
        fs::create_dir_all(&temp).unwrap();
        let (temp, file) = (temp.canonicalize().unwrap(), temp.join("apps.json"));
        let ours = serde_json::json!({ "dir": "/a", "id": "a.one", "name": "One", "on": true, "places": { "main": "own", "side": "elsewhere" }, "version": "1.2.0" });
        let theirs = serde_json::json!({ "from": { "later": "x" }, "id": "a.two", "name": "Two", "on": true });
        fs::write(&file, serde_json::json!([theirs, ours]).to_string()).unwrap();

        let registry = Registry::load(file.clone()).unwrap();
        let all = registry.all();
        assert_eq!((all.len(), all[0].id.as_str(), all[0].places.len()), (1, "a.one", 1));
        registry.set_on("a.one", false).unwrap();
        let saved: Vec<Value> = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!((&saved[0]["version"], &saved[0]["on"], &saved[1]), (&ours["version"], &false.into(), &theirs));

        // Two apps with one id would share their data, also when this Cell can't show one of them.
        fs::write(temp.join("app.json"), r#"{"id":"a.two","name":"Two","compatibilityDate":"2026-12-01","workers":{"web":{"main":"a.js"}}}"#).unwrap();
        assert!(registry.add(&temp).unwrap_err().contains("another version of Cell"));
        fs::remove_dir_all(temp).unwrap();
    }
}

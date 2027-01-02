//! The apps that Cell knows, and what each one says about itself.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use cell_host::config::{Access, Added, Extends, FILE, Gives, Kept, Network, Source, Standing};
use cell_host::{App, Place, Status};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::clones::Origin;
use crate::needs::Waits;
use crate::display::Display;
use crate::folders::Picked;
use crate::programs::{Needed, needs};
use crate::reload::Stays;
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", deserialize_with = "known")]
    pub places: BTreeMap<String, Place>,
    /// What someone chose for the folders that it asks for, by their names in app.json.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", deserialize_with = "known")]
    pub picked: BTreeMap<String, Picked>,
    /// What someone switched off of what it asks of other apps, as in its bindings: `<app>/<offer>`.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub silent: BTreeSet<String>,
    /// What someone doesn't let it show: `notifications`, or its icon in the `tray`.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub off: BTreeSet<String>,
    /// Whether someone wants it to start again only when they say so, and not when its code is saved.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_hand: bool,
    /// Addresses in the house that someone gave it in place of those in its app.json.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub moved: BTreeMap<String, String>,
    /// The accounts linked with Cell that someone let it use, or not, by service. Nothing for one that they haven't
    /// answered yet, and then it doesn't get it either.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub connections: BTreeMap<String, bool>,
    /// Whether someone let it use the microphone. Until someone says so, it asks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub microphone: Option<bool>,
    /// How someone wants it to show here.
    #[serde(default, skip_serializing_if = "Display::is_usual", deserialize_with = "Display::known")]
    pub display: Display,
    /// Where it came from, if Cell got it from Git. Then its folder is Cell's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<Origin>,
    /// What another version of Cell says about it. That stays in the file for when that one runs again.
    #[serde(flatten)]
    pub others: Map<String, Value>,
}

/// Why an app doesn't come in beside one with its id. The one that's here is called this, and is from there.
pub fn already(name: &str, dir: &str, address: Option<&str>) -> String {
    let from = address.map_or_else(|| format!("the folder {dir}"), str::to_owned);
    plain(&format!("{name} is in Cell already, from {from}. There's nothing to install, and nothing that you have to remove."))
}

impl Entry {
    /// Whether it may use an account at this service.
    pub fn may_use(&self, service: &str) -> bool {
        self.connections.get(service) == Some(&true)
    }
}

/// Those that this version of Cell can read.
fn known<'de, D: Deserializer<'de>, T: DeserializeOwned>(from: D) -> Result<BTreeMap<String, T>, D::Error> {
    let all = BTreeMap::<String, Value>::deserialize(from)?;
    Ok(all.into_iter().filter_map(|(name, one)| Some((name, serde_json::from_value(one).ok()?))).collect())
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

    /// The same for one of its folders. It's asked at every call of an app, so this copies nothing else.
    pub fn picked(&self, id: &str, name: &str) -> Option<Picked> {
        self.entries.lock().unwrap().iter().find(|e| e.id == id)?.picked.get(name).cloned()
    }

    /// Whether someone let an app use the microphone.
    pub fn microphone(&self, id: &str) -> Option<bool> {
        self.entries.lock().unwrap().iter().find(|e| e.id == id)?.microphone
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

    /// The ids of those that only another version of Cell can read.
    pub fn unread(&self) -> Vec<String> {
        self.unread.iter().filter_map(|one| one["id"].as_str().map(str::to_owned)).collect()
    }

    /// Whether an app with this id can come into the list.
    pub fn vacant(&self, id: &str, name: &str) -> Answer<()> {
        if self.unread.iter().any(|one| one["id"] == *id) {
            return Err(format!("{name} is in the list already, added by another version of Cell that this one can't follow"));
        }
        match self.find(id) {
            Ok(same) => Err(already(&same.name, &same.dir.to_string_lossy(), same.git.as_ref().map(|g| g.address.as_str()))),
            Err(_) => Ok(()),
        }
    }

    pub fn add(&self, dir: &Path, git: Option<Origin>) -> Answer<String> {
        let dir = folder(dir)?;
        let app = App::load(&dir)?;
        if self.unread.iter().any(|one| one["id"] == *app.id) {
            self.vacant(&app.id, &app.name)?;
        }
        self.change(|all| {
            if let Some(same) = all.iter().find(|e| e.id == app.id) {
                return Err(if same.dir == dir {
                    format!("{} is in the list already", app.name)
                } else {
                    format!("{} has the same id, {}. Two apps with one id would share their data.", same.dir.display(), app.id)
                });
            }
            all.push(Entry { dir, id: app.id.clone(), name: app.name, on: false, places: BTreeMap::new(), picked: BTreeMap::new(), silent: BTreeSet::new(), off: BTreeSet::new(), by_hand: false, moved: BTreeMap::new(), connections: BTreeMap::new(), microphone: None, display: Display::default(), git, others: Map::new() });
            Ok(app.id)
        })
    }

    /// The entry of the app in `dir`, which is added if it isn't in the list yet.
    pub fn listed(&self, dir: &Path) -> Answer<Entry> {
        let dir = folder(dir)?;
        match self.all().into_iter().find(|e| e.dir == dir) {
            Some(entry) => Ok(entry),
            None => self.find(&self.add(&dir, None)?),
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
    folders: Vec<Asked>,
    /// What it uses of the desktop: notifications, dialogs for files, menus, and an icon in the menu bar or tray.
    notifies: bool,
    dialogs: bool,
    menus: bool,
    tray: bool,
    /// What it offers to other apps, and what it asks of them, as `<app>/<offer>`.
    open_offers: Vec<String>,
    asks: Vec<String>,
    /// The services at which it wants to use someone's account.
    connects: Vec<String>,
    /// The widest reach that any of its workers or its own containers has.
    network: Network,
    /// Single addresses in the house that it can reach, as in app.json.
    addresses: Vec<String>,
    /// Other sites whose frames its windows can show.
    frames: Vec<String>,
    /// Whether it runs containers, and whether any of its Durable Objects has one.
    containers: bool,
    classes: bool,
    /// Whether it has a picture of its own.
    icon: bool,
    /// The paths that others can reach once it's shared. Nothing when it doesn't say.
    outside: Option<Vec<String>>,
}

/// A folder that an app asks for. Someone chooses which one it gets.
#[derive(Debug, Clone, Serialize)]
pub struct Asked {
    pub name: String,
    pub about: String,
    /// Whether it also wants to change and delete what's in it.
    pub write: bool,
}

impl Asked {
    pub fn all(app: &App) -> Vec<Self> {
        app.folders.iter().map(|(name, f)| Self { name: name.clone(), about: plain(f.about.trim()), write: f.write }).collect()
    }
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
        let folders = Asked::all(&app);
        let asks = app.asks().into_iter().map(|(id, what)| format!("{id}/{what}")).collect();
        let connects = app.connections().into_iter().map(str::to_owned).collect();
        let open_offers = app.open_offers().map(str::to_owned).collect();
        let addresses = app.addresses().into_iter().map(str::to_owned).collect();
        let network = Network::widest(app.workers.values().map(|w| &w.network).chain(app.standing().into_iter().map(|(_, s)| &s.network)));
        Self { notifies: app.notifies(), dialogs: app.asks_for_files(), menus: app.changes_menus() || !app.menu.is_empty(), tray: app.tray.is_some(), containers: app.has_containers(), classes: !app.containers().is_empty(), network, asks, connects, open_offers, addresses, topics, follows, folders, uses, kinds, shares, icon: app.icon.is_some(), frames: app.frames, outside: app.outside, accepts: app.accepts, extends: app.extends }
    }
}

#[derive(Serialize)]
pub struct Listed {
    #[serde(flatten)]
    entry: Entry,
    #[serde(flatten)]
    links: Links,
    status: Status,
    /// For one from Git: its version, and a newer one if there is one.
    at: Option<String>,
    newer: Option<String>,
    /// Which one is out that only a newer Cell can run, in words.
    waits: Option<String>,
    /// Whether its maker says that the newer one may ask something of whoever updates.
    large: bool,
    /// Why it goes on with the code that it had, when someone saved newer.
    stays: Option<Stays>,
    /// The packages and programs that it can't start without and that aren't here.
    needs: Vec<Needed>,
    /// What commands installed for it, by program. That stays when it goes.
    installed: BTreeMap<String, String>,
}

impl Listed {
    pub fn of(mut entry: Entry, status: Status, stays: Option<Stays>) -> Self {
        let app = entry.app().ok();
        // Someone may have edited the file since it was added.
        if let Some(app) = &app {
            entry.name.clone_from(&app.name);
        }
        let (at, newer) = entry.git.as_ref().map_or((None, None), |g| (Some(g.at.label()), g.newer.as_ref().map(crate::git::At::label)));
        let large = entry.git.as_ref().is_some_and(|g| g.newer.as_ref().and_then(crate::git::At::version).zip(g.at.version()).is_some_and(|(to, from)| to.is_large(&from)));
        let waits = entry.git.as_ref().and_then(|g| g.waits.as_ref()).filter(|w| w.still()).map(Waits::say);
        // What an app says nothing about may not be needed at once.
        let needs = app.as_ref().map(|a| needs(a, &entry.dir).into_iter().filter(|n| n.sure).collect()).unwrap_or_default();
        Self { status, stays, at, newer, waits, large, needs, installed: cell_host::programs::installed(&entry.id), links: app.map(Links::of).unwrap_or_default(), entry }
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
    /// Folders that answer also without being one of its windows.
    public: Vec<String>,
    services: Vec<String>,
    /// The programs that it needs and that aren't on this computer yet.
    pub needs: Vec<Needed>,
    /// Its own containers, each with what it gets, in words.
    beside: Vec<String>,
    /// Whether it can run code that isn't in its folder.
    loads: bool,
    /// Whether its containers can mount folders, which makes their walls weaker.
    fuse: bool,
    /// Whether anything on this computer can call it.
    open: bool,
    secrets: Vec<String>,
    /// Those that only some sites get.
    keys: Vec<Kept>,
    /// Those that a worker sees and could hand on to a part of the app that reaches more.
    loose: Vec<String>,
    /// The extensions that come with it.
    pub brings: Vec<Brought>,
    /// Those of them that can't be used, and why.
    brings_broken: Vec<String>,
}

/// An extension that comes with an app.
#[derive(Serialize)]
pub struct Brought {
    /// Where in the app's folder it is.
    pub folder: String,
    #[serde(flatten)]
    pub found: Found,
}

/// The folder of an extension that comes with the app in `dir`. A link may not lead out of the app's folder.
fn brought(app: &App, dir: &Path, folder: &str) -> Answer<PathBuf> {
    let at = dir.join(folder).canonicalize().map_err(|e| format!("{folder}: {e}"))?;
    if !at.starts_with(dir) || at == dir {
        return Err(format!("{folder} isn't a folder inside the app's"));
    }
    let own = App::load(&at).map_err(|e| format!("{folder}: {e}"))?;
    let extends = own.extends.as_ref().is_some_and(|e| e.app == app.id);
    if extends || (own.extends.is_none() && !own.kinds.is_empty()) { Ok(at) } else { Err(format!("{folder}: {} isn't an extension of {}", own.name, app.name)) }
}

/// The ids of the extensions that come with an app, without those that can't be used.
pub fn brings(app: &App, dir: &Path) -> Vec<String> {
    app.brings.iter().filter_map(|folder| App::load(&brought(app, dir, folder).ok()?).ok()).map(|own| own.id).collect()
}

/// Text from someone else's app.json, with nothing in it that could hide or turn round what's beside it.
pub fn plain(text: &str) -> String {
    let hides = |c: char| c.is_control() || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}' | '\u{2060}'..='\u{2064}' | '\u{feff}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    text.chars().map(|c| if hides(c) { c.escape_default().to_string() } else { c.to_string() }).collect()
}

pub fn look(dir: &Path) -> Answer<Found> {
    let dir = folder(dir)?;
    let app = App::load(&dir)?;
    let (mut with, mut broken) = (Vec::new(), Vec::new());
    for folder in &app.brings {
        // What comes with an extension of its own isn't looked at, so this ends.
        match brought(&app, &dir, folder).and_then(|at| Ok(found(at.clone(), App::load(&at)?))) {
            Ok(found) => with.push(Brought { folder: folder.clone(), found }),
            Err(e) => broken.push(plain(&e)),
        }
    }
    Ok(Found { brings: with, brings_broken: broken, ..found(dir, app) })
}

fn found(dir: PathBuf, app: App) -> Found {
    let mut keys: Vec<Kept> = Vec::new();
    for (_, k) in app.kept() {
        // Two workers can have the same one for other sites.
        match keys.iter_mut().find(|other| other.name == k.name) {
            Some(other) => {
                other.seen |= k.seen;
                other.sites.extend(k.sites.iter().filter(|s| !other.sites.contains(s)).cloned().collect::<Vec<_>>());
            }
            None => keys.push(k.clone()),
        }
    }
    Found {
        brings: Vec::new(),
        brings_broken: Vec::new(),
        description: app.description.clone(),
        version: app.version.clone(),
        windows: !app.windows.is_empty(),
        id: app.id.clone(),
        name: app.name.clone(),
        loose: app.loose().into_iter().map(str::to_owned).collect(),
        keys,
        public: app.public.clone(),
        services: app.commands().into_iter().map(|c| plain(&c.join(" "))).collect(),
        needs: needs(&app, &dir),
        beside: app.standing().into_iter().map(|(name, s)| plain(&gets(name, s))).collect(),
        loads: app.loads_code(),
        fuse: app.containers().iter().any(|(_, _, c)| c.fuse),
        open: app.access == Access::Local,
        secrets: app.secrets(),
        links: Links::of(app),
        dir,
    }
}

/// What a container of an app's own gets, for someone who decides whether that's fine.
pub fn gets(name: &str, s: &Standing) -> String {
    let list = |all: Vec<String>| all.join(" and ");
    let mut all = vec![match &s.image {
        Source::Name(image) => format!("{name} from the image {image}"),
        Source::Build(i) => format!("{name}, built from {}", i.dockerfile),
    }];
    all.push(match s.network {
        Network::All => "it reaches the internet and your local network",
        Network::Public => "it reaches the internet",
        // A list isn't held for a container, so app.json can't give it one.
        Network::None | Network::Sites(_) => "it reaches nothing outside of the app",
    }.into());
    if !s.volumes.is_empty() {
        all.push(format!("it keeps {} with the app's data", list(s.volumes.keys().cloned().collect())));
    }
    if !s.ports.is_empty() {
        all.push(format!("other programs on this computer can use its port {}", list(s.ports.keys().map(u16::to_string).collect())));
    }
    if s.keep {
        all.push("it stays up when the app stops and Cell quits".into());
    }
    all.join(", ")
}

/// Whether one gets something that it didn't get before. A newer version of the same image is no more than that.
pub fn gets_more(old: &Standing, new: &Standing) -> bool {
    let image = |s: &Standing| match &s.image {
        Source::Name(name) => { let name = name.split('@').next().unwrap_or_default(); name.rsplit_once(':').filter(|(_, tag)| !tag.contains('/')).map_or(name, |(name, _)| name).to_owned() }
        Source::Build(_) => String::new(),
    };
    image(old) != image(new) || new.network.beyond(&old.network).is_some() || (new.keep && !old.keep)
        || new.volumes.keys().any(|v| !old.volumes.contains_key(v)) || new.ports.keys().any(|p| !old.ports.contains_key(p))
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
        assert!(registry.add(&temp, None).unwrap_err().contains("another version of Cell"));
        fs::remove_dir_all(temp).unwrap();
    }
}

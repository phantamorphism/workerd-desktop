//! Which data belongs to which Durable Object class, also after a new version of an app changed its classes.
//!
//! workerd files a class's objects under a key, and their ids are made from that key too. So a class that gets another name
//! keeps the key that it had, and a file in the app's data says who has which. What becomes of a class is said in app.json, as
//! on Cloudflare. Nothing here deletes an object, apart from `delete`, which someone asked for.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{App, FILE, State};

/// In the app's own folder of data, so it's in backups, and in the copy that an update makes.
const KEPT: &str = "classes.json";
const OBJECTS: &str = "objects";
/// What's on its way out. workerd never makes a folder with a dot at its start.
const GONE: &str = ".gone-";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Kept {
    /// What its data is filed under.
    key: String,
    /// What the class was called before. Whoever goes back to an older version of the app has it under that name again.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    was: BTreeSet<String>,
}

/// By `<worker>.<Class>`. Those that app.json doesn't name any more stay in it, for as long as their data does.
type All = BTreeMap<String, Kept>;

/// What a class has on disk.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Class {
    /// `<worker>.<Class>`, or something like it for data that no class was ever found for.
    pub name: String,
    pub folder: PathBuf,
    pub objects: usize,
    pub bytes: u64,
    pub now: Now,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Now {
    /// The app has the class.
    Used,
    /// It hasn't, and app.json doesn't say what became of it.
    Left,
    /// app.json says that it's deleted. Nobody said yes to that yet.
    Deleted,
    /// Two classes have data that app.json gives to one, so the app can't start.
    Clashes,
}

/// What came of `settle`.
#[derive(Debug, Default)]
pub(crate) struct Settled {
    /// What there is to say about it, for the app's log.
    pub said: Vec<String>,
    /// The keys that aren't the ones that app.json alone would give, for a config that was made before.
    pub moved: BTreeMap<String, String>,
    all: All,
}

impl Settled {
    /// Notes who has which data from now on. Before that, nothing has changed.
    pub fn note(&self, data: &Path) -> Result<(), String> {
        if self.all.is_empty() && !data.join(KEPT).exists() { Ok(()) } else { note(data, &self.all) }
    }
}

fn many(n: usize) -> String {
    if n == 1 { "1 object".into() } else { format!("{n} objects") }
}

/// How many objects are in a class's folder, and how much room it takes.
fn weigh(folder: &Path) -> (usize, u64) {
    let (mut count, mut bytes) = (0, 0);
    for file in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        bytes += file.metadata().map_or(0, |m| m.len());
        // What loaded code keeps in an object is in files beside it, with a number: `<object>.1.sqlite`. And workerd has a
        // file of its own there, for alarms.
        count += usize::from(name.strip_suffix(".sqlite").is_some_and(|object| object != "metadata" && !object.contains('.')));
    }
    (count, bytes)
}

/// Every class of an app with its name here, and whether the app still has it.
fn named(app: &App) -> Vec<(String, &str, &str, bool)> {
    let all = app.workers.iter().flat_map(|(worker, w)| w.objects.iter().map(move |(class, o)| (format!("{worker}.{class}"), worker.as_str(), class.as_str(), o.state == State::Created)));
    all.collect()
}

/// What's known of an app's classes before a version of it starts: what was noted, and what's on the disk.
fn known(app: &App, data: &Path) -> Result<All, String> {
    let file = data.join(KEPT);
    let mut all: All = match fs::read(&file) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", file.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => All::new(),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    let free = |all: &All, key: &str| !all.values().any(|k| k.key == key);
    // Cell didn't always note it, and a version from before that may have run since.
    for (name, worker, class, _) in named(app) {
        if let Some(key) = &app.workers[worker].objects[class].storage_key
            && free(&all, key) && !all.contains_key(&name) && data.join(OBJECTS).join(key).is_dir()
        {
            all.insert(name.clone(), Kept { key: key.clone(), was: BTreeSet::new() });
        }
    }
    let mut folders: Vec<_> = fs::read_dir(data.join(OBJECTS)).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    folders.sort();
    for key in folders.into_iter().filter(|f| !f.starts_with('.')) {
        if free(&all, &key) {
            put(&mut all, &key.clone(), Kept { key, was: BTreeSet::new() });
        }
    }
    Ok(all)
}

/// Files something under this name, or under one like it if that's taken.
fn put(all: &mut All, name: &str, kept: Kept) {
    let free = (2..).map(|n| format!("{name} ({n})"));
    let name = [name.to_owned()].into_iter().chain(free).find(|n| !all.contains_key(n)).expect("some number is free");
    all.insert(name, kept);
}

/// Who has which data with this app.json.
fn work_out(app: &App, data: &Path, mut all: All) -> Result<(All, Settled), String> {
    let names = named(app);
    let live: BTreeSet<&str> = names.iter().filter(|(.., live)| *live).map(|(name, ..)| name.as_str()).collect();
    let mut said = Vec::new();
    let has = |kept: &Kept| weigh(&data.join(OBJECTS).join(&kept.key)).0;
    let take = |all: &mut All, from: &str, to: &str| {
        let mut kept = all.remove(from).expect("it's there");
        // It had this name before if someone goes back to an older version.
        kept.was.remove(to);
        kept.was.insert(from.to_owned());
        all.insert(to.to_owned(), kept);
    };

    // Those that say themselves where their data is.
    for (name, worker, class, _) in names.iter().filter(|(.., live)| *live) {
        let Some(key) = &app.workers[*worker].objects[*class].storage_key else { continue };
        if all.get(name).is_some_and(|k| k.key == *key) {
            continue;
        }
        if let Some(own) = all.remove(name) {
            put(&mut all, &format!("{name} (before storageKey)"), own);
        }
        match all.iter().find(|(_, k)| k.key == *key).map(|(other, _)| other.clone()) {
            Some(other) if live.contains(other.as_str()) => return Err(format!("{FILE}, workers.{worker}.objects.{class}.storageKey: {other} has the data that's filed under {key}")),
            Some(other) => take(&mut all, &other, name),
            None => drop(all.insert(name.clone(), Kept { key: key.clone(), was: BTreeSet::new() })),
        }
    }
    // Those that moved to another worker, perhaps more than once, and then those that were renamed.
    let gone = |state: State| names.iter().filter(move |(_, worker, class, _)| app.workers[*worker].objects[*class].state == state);
    let moves = app.workers.keys().flat_map(|_| gone(State::Transferred)).chain(gone(State::Renamed));
    for (from, worker, class, _) in moves {
        let o = &app.workers[*worker].objects[*class];
        let to = match (&o.renamed_to, &o.transferred_to) {
            (Some(name), _) => format!("{worker}.{name}"),
            (_, Some(to)) => format!("{to}.{class}"),
            _ => continue,
        };
        // With its worker renamed as well, it's known by what its data is filed under.
        let by_key = |key: &String| all.iter().find(|(name, k)| k.key == *key && !live.contains(name.as_str())).map(|(name, _)| name.clone());
        let Some(from) = &(if all.contains_key(from) { Some(from.clone()) } else { o.storage_key.as_ref().and_then(by_key) }) else { continue };
        if *from == to {
            continue;
        }
        let had = &all[from];
        if let Some(own) = all.get(&to) {
            match (has(had), has(own)) {
                // Nothing that could get lost.
                (_, 0) => drop(all.remove(&to)),
                (0, _) => continue,
                (a, b) => return Err(format!("{FILE}, workers.{worker}.objects.{class}: {from} is {to} now, and both have data: {} and {}. Nothing has happened to either. Delete what one of them has, in the app's settings at Storage or with `cell data {} <{from} or {to}> --delete`, and start the app again", many(a), many(b), app.id)),
            }
        }
        take(&mut all, from, &to);
        said.push(format!("{from} is {to} now, and has its data as before"));
    }
    // And those that are new, or are back.
    for name in names.iter().filter(|(.., live)| *live).map(|(name, ..)| name) {
        if all.contains_key(name) {
            continue;
        }
        let before = all.iter().find(|(other, k)| !live.contains(other.as_str()) && (k.was.contains(name) || k.key == *name)).map(|(other, _)| other.clone());
        if let Some(other) = before {
            take(&mut all, &other, name);
            said.push(format!("{name} has the data that {other} had, which was called {name} before"));
            continue;
        }
        // Another class can have the data of one that had this name.
        let free = |key: &String| !all.values().any(|k| k.key == *key);
        let key = [name.clone()].into_iter().chain((2..).map(|n| format!("{name}.{n}"))).find(free).expect("some number is free");
        all.insert(name.clone(), Kept { key, was: BTreeSet::new() });
    }
    // One that never had anything needs no note.
    let data_of = |kept: &Kept| data.join(OBJECTS).join(&kept.key);
    all.retain(|name, kept| live.contains(name.as_str()) || data_of(kept).is_dir());

    let moved = names.iter().filter(|(.., live)| *live).map(|(name, worker, class, _)| (app.storage_key(worker, class), all[name].key.clone())).filter(|(plain, key)| plain != key).collect();
    Ok((all, Settled { said, moved, all: All::new() }))
}

/// Works out which data is whose. `app` has each class's key in it afterwards.
pub(crate) fn settle(app: &mut App, data: &Path) -> Result<Settled, String> {
    for old in fs::read_dir(data.join(OBJECTS)).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(GONE)) {
        let _ = fs::remove_dir_all(old.path());
    }
    if app.workers.values().all(|w| w.objects.is_empty()) && !data.join(OBJECTS).exists() {
        return Ok(Settled::default());
    }
    let (all, mut settled) = work_out(app, data, known(app, data)?)?;
    for left in show_all(app, data, &all).into_iter().filter(|c| c.now != Now::Used && c.objects > 0) {
        settled.said.push(match left.now {
            Now::Deleted => format!("{FILE} says that {} is deleted. What it stored ({}) is still here, until you delete it in the app's settings at Storage", left.name, many(left.objects)),
            _ => format!("{} isn't in {FILE} any more, and what it stored ({}) stays. If it has another name now, say so with \"state\": \"renamed\"", left.name, many(left.objects)),
        });
    }
    for (worker, w) in &mut app.workers {
        for (class, o) in w.objects.iter_mut().filter(|(_, o)| o.state == State::Created) {
            o.storage_key = Some(all[&format!("{worker}.{class}")].key.clone());
        }
    }
    settled.all = all;
    Ok(settled)
}

/// Writes it in one step, and only if something changed.
fn note(data: &Path, all: &All) -> Result<(), String> {
    let (file, temp) = (data.join(KEPT), data.join(format!("{KEPT}.new")));
    let text = serde_json::to_string_pretty(all).map_err(|e| e.to_string())?;
    if fs::read_to_string(&file).is_ok_and(|had| had == text) {
        return Ok(());
    }
    let write = || {
        fs::create_dir_all(data)?;
        let mut to = File::create(&temp)?;
        to.write_all(text.as_bytes())?;
        to.sync_all()?;
        fs::rename(&temp, &file)
    };
    write().map_err(|e| format!("{}: {e}", file.display()))
}

fn show_all(app: &App, data: &Path, all: &All) -> Vec<Class> {
    let names = named(app);
    let of = |name: &str| names.iter().find(|(n, ..)| n == name);
    all.iter().map(|(name, kept)| {
        let folder = data.join(OBJECTS).join(&kept.key);
        let (objects, bytes) = weigh(&folder);
        let now = match of(name) {
            Some((.., true)) => Now::Used,
            Some((_, worker, class, _)) if app.workers[*worker].objects[*class].state == State::Deleted => Now::Deleted,
            _ => Now::Left,
        };
        Class { name: name.clone(), folder, objects, bytes, now }
    }).collect()
}

/// What each class has now: those that this app.json names, and what's left of others. Changes nothing.
pub(crate) fn show(app: &App, data: &Path) -> Result<Vec<Class>, String> {
    let all = known(app, data)?;
    match work_out(app, data, all.clone()) {
        Ok((all, _)) => Ok(show_all(app, data, &all)),
        Err(_) => {
            let clash = |name: &str| named(app).iter().any(|(from, worker, class, _)| {
                let o = &app.workers[*worker].objects[*class];
                let to = o.renamed_to.as_ref().map(|to| format!("{worker}.{to}")).or(o.transferred_to.as_ref().map(|to| format!("{to}.{class}")));
                to.is_some_and(|to| (*from == name || to == name) && all.contains_key(from) && all.contains_key(&to))
            });
            Ok(show_all(app, data, &all).into_iter().map(|c| if clash(&c.name) { Class { now: Now::Clashes, ..c } } else { c }).collect())
        }
    }
}

/// Whether this version of the app gives any data to another class than had it, or can't say which.
pub(crate) fn moves(app: &App, data: &Path) -> bool {
    known(app, data).and_then(|all| work_out(app, data, all)).map_or(true, |(_, settled)| !settled.said.is_empty())
}

/// Why this version of the app couldn't start with the data, if its classes don't fit it.
pub(crate) fn check(app: &App, data: &Path) -> Result<(), String> {
    known(app, data).and_then(|all| work_out(app, data, all)).map(drop)
}

/// Deletes what a class stored, for good. Nobody may have it open.
pub(crate) fn delete(app: &App, data: &Path, name: &str) -> Result<(), String> {
    let class = show(app, data)?.into_iter().find(|c| c.name == name).ok_or_else(|| format!("there is no data of {name}"))?;
    let at = |e: std::io::Error| format!("{}: {e}", class.folder.display());
    if class.folder.is_dir() {
        let key = class.folder.file_name().expect("it has a name").to_string_lossy();
        let gone = class.folder.with_file_name(format!("{GONE}{key}"));
        let _ = fs::remove_dir_all(&gone);
        // In one step, so that half of it is never taken for all of it.
        fs::rename(&class.folder, &gone).map_err(at)?;
        fs::remove_dir_all(&gone).map_err(at)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn temp(name: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("wdt-classes-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }

    fn app(web: &str, api: &str) -> App {
        App::parse(&format!(r#"{{"id":"a.b","name":"A","entry":"web","compatibilityDate":"2026-12-01","workers":{{"web":{{"main":"a.js","objects":{{{web}}}}},"api":{{"main":"b.js","objects":{{{api}}}}}}}}}"#)).unwrap()
    }

    /// Starts a version, and gives back the key of each class that it has.
    fn start(data: &Path, web: &str, api: &str) -> Result<String, String> {
        let mut app = app(web, api);
        settle(&mut app, data)?.note(data)?;
        let keys: Vec<_> = app.workers.iter().flat_map(|(worker, w)| w.classes().map(move |(class, o)| format!("{worker}.{class}={}", o.storage_key.as_ref().unwrap()))).collect();
        Ok(keys.join(" "))
    }

    fn store(data: &Path, key: &str, object: &str) {
        fs::create_dir_all(data.join(OBJECTS).join(key)).unwrap();
        fs::write(data.join(OBJECTS).join(key).join(format!("{object}.sqlite")), "x").unwrap();
    }

    #[test]
    fn a_worker_with_another_name_and_a_class_that_moved_on() {
        let t = temp("worker");
        store(&t.0, "web.Room", "a");
        store(&t.0, "web.Log", "a");
        let log = r#""Log":{"state":"transferred","transferredTo":"api"}"#;
        assert_eq!(start(&t.0, &format!("{SPACE},{log}"), r#""Log":{}"#), Ok("api.Log=web.Log web.Space=web.Room".into()));
        assert_eq!(start(&t.0, &format!("{SPACE},{log}"), r#""Diary":{},"Log":{"state":"renamed","renamedTo":"Diary"}"#), Ok("api.Diary=web.Log web.Space=web.Room".into()));
        // `web` is called `site` from here on, and that says where its data is.
        let site = r#"{"id":"a.b","name":"A","entry":"site","compatibilityDate":"2026-12-01","workers":{"site":{"main":"a.js","objects":{"Space":{},"Room":{"state":"renamed","renamedTo":"Space","storageKey":"web.Room"}}}}}"#;
        let mut app = App::parse(site).unwrap();
        settle(&mut app, &t.0).unwrap().note(&t.0).unwrap();
        assert_eq!(app.workers["site"].objects["Space"].storage_key.as_deref(), Some("web.Room"));
    }

    const ROOM: &str = r#""Room":{}"#;
    const SPACE: &str = r#""Space":{},"Room":{"state":"renamed","renamedTo":"Space"}"#;

    #[test]
    fn a_renamed_class_keeps_its_data_and_going_back_does_too() {
        for noted in [true, false] {
            let t = temp(&format!("rename-{noted}"));
            if noted {
                assert_eq!(start(&t.0, ROOM, ""), Ok("web.Room=web.Room".into()));
            }
            store(&t.0, "web.Room", "a");
            for _ in 0..2 {
                assert_eq!(start(&t.0, SPACE, ""), Ok("web.Space=web.Room".into()), "{noted}");
            }
            // The entry for the old name isn't needed any more here.
            assert_eq!(start(&t.0, r#""Space":{}"#, ""), Ok("web.Space=web.Room".into()));
            // A new class with the old name is another one.
            assert_eq!(start(&t.0, r#""Room":{},"Space":{}"#, ""), Ok("web.Room=web.Room.2 web.Space=web.Room".into()));
            fs::remove_file(t.0.join(KEPT)).ok();
            assert_eq!(start(&t.0, ROOM, ""), Ok("web.Room=web.Room".into()));
            assert_eq!(start(&t.0, SPACE, ""), Ok("web.Space=web.Room".into()));
        }
    }

    #[test]
    fn several_renames_and_back() {
        let t = temp("several");
        store(&t.0, "web.A", "a");
        let two = r#""B":{},"A":{"state":"renamed","renamedTo":"B"}"#;
        let three = r#""C":{},"A":{"state":"renamed","renamedTo":"C"},"B":{"state":"renamed","renamedTo":"C"}"#;
        for (classes, keys) in [(two, "web.B=web.A"), (three, "web.C=web.A"), (two, "web.B=web.A"), (r#""A":{}"#, "web.A=web.A"), (three, "web.C=web.A"), (r#""B":{}"#, "web.B=web.A")] {
            assert_eq!(start(&t.0, classes, ""), Ok(keys.into()));
        }
    }

    #[test]
    fn a_class_moves_to_another_worker() {
        let t = temp("transfer");
        store(&t.0, "web.Log", "a");
        assert_eq!(start(&t.0, r#""Log":{"state":"transferred","transferredTo":"api"}"#, r#""Log":{}"#), Ok("api.Log=web.Log".into()));
        // As `storageKey` always did, and with what was noted it goes on.
        assert_eq!(start(&t.0, r#""Diary":{"storageKey":"web.Log"}"#, ""), Ok("web.Diary=web.Log".into()));
        assert_eq!(start(&t.0, r#""Diary":{}"#, ""), Ok("web.Diary=web.Log".into()));
    }

    #[test]
    fn nothing_goes_when_both_have_data() {
        let t = temp("both");
        store(&t.0, "web.Room", "a");
        start(&t.0, ROOM, "").unwrap();
        // Somebody renamed it without saying so, and the app ran.
        start(&t.0, r#""Space":{}"#, "").unwrap();
        // That took the data along only when it's said. This is the new one's own.
        store(&t.0, "web.Space", "b");
        let why = start(&t.0, SPACE, "").unwrap_err();
        assert!(why.contains("web.Room is web.Space now, and both have data: 1 object and 1 object"), "{why}");
        let now = |name: &str| show(&app(SPACE, ""), &t.0).unwrap().into_iter().find(|c| c.name == name).map(|c| (c.now, c.objects));
        assert_eq!((now("web.Room"), now("web.Space")), (Some((Now::Clashes, 1)), Some((Now::Clashes, 1))));
        delete(&app(SPACE, ""), &t.0, "web.Space").unwrap();
        assert_eq!(start(&t.0, SPACE, ""), Ok("web.Space=web.Room".into()));
        assert!(t.0.join("objects/web.Room/a.sqlite").exists() && !t.0.join("objects/web.Space").exists());
    }

    #[test]
    fn what_is_gone_stays_until_someone_deletes_it() {
        let t = temp("gone");
        store(&t.0, "web.Room", "a");
        let gone = app(r#""Other":{},"Room":{"state":"deleted"}"#, "");
        let said = settle(&mut gone.clone(), &t.0).unwrap().said;
        assert!(said.len() == 1 && said[0].contains("web.Room is deleted. What it stored (1 object) is still here"), "{said:?}");
        assert!(settle(&mut app(r#""Other":{}"#, ""), &t.0).unwrap().said[0].contains("isn't in app.json any more"));
        // Back again, it has what it had.
        assert_eq!(start(&t.0, ROOM, ""), Ok("web.Room=web.Room".into()));
        delete(&gone, &t.0, "web.Room").unwrap();
        assert!(show(&gone, &t.0).unwrap().iter().all(|c| c.name != "web.Room") && delete(&gone, &t.0, "web.Room").is_err());
        assert!(settle(&mut gone.clone(), &t.0).unwrap().said.is_empty());
    }

    #[test]
    fn a_published_config_gets_the_keys_that_changed() {
        let t = temp("moved");
        store(&t.0, "web.Room", "a");
        let moved = settle(&mut app(SPACE, r#""Log":{}"#), &t.0).unwrap().moved;
        assert_eq!(moved, BTreeMap::from([("web.Space".to_owned(), "web.Room".to_owned())]));
    }
}

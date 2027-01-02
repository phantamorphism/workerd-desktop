//! Reads an app's data while the app uses it.
//!
//! Most of it is read before anyone is held up, and read again only if it changed since. What's left is read while
//! the app is held still. Then everything is as it would be if the app had been killed at that moment: what SQLite
//! has answered for is there, and what was half written is undone when the database is opened.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::copies::{Item, What};
use crate::database::{self, LOG};
use crate::{Answer, Work, at};

/// What's in an app's folder and isn't its data: what Cell makes anew at each start, and what belongs to this computer.
const LEFT_OUT: [&str; 6] = ["build", "lock", "port", "access.json", "webview", "settings.json"];
/// Two writes this close together can leave a file with the same time.
const TICK: Duration = Duration::from_millis(100);
/// The same where a disk keeps only whole seconds.
const SECONDS: Duration = Duration::from_secs(2);
/// How much may be left to read while the app is held still, before it's worth it to go over everything once more.
const LITTLE: u64 = 64 * 1024 * 1024;
const ROUNDS: usize = 3;

/// Tells whether a file is still the same as when it was last looked at.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Mark {
    size: u64,
    /// In nanoseconds since 1970.
    changed: i128,
    file: u64,
}

impl Mark {
    fn of(path: &str, about: &fs::Metadata) -> Self {
        let time = |seconds, rest| i128::from(seconds) * 1_000_000_000 + i128::from(rest);
        let written = time(about.mtime(), about.mtime_nsec());
        // A program can set that back, but not this. A second name changes this too, and only these get one.
        let changed = if never_changes(path) { written } else { written.max(time(about.ctime(), about.ctime_nsec())) };
        Self { size: about.len(), changed, file: about.ino() }
    }

    /// Whether any write after `now` has to show. Just after a write, another one might not.
    fn settled(&self, now: SystemTime) -> bool {
        let margin = if self.changed % 1_000_000_000 == 0 { SECONDS } else { TICK };
        now.duration_since(UNIX_EPOCH).is_ok_and(|now| self.changed + (margin.as_nanos() as i128) < now.as_nanos() as i128)
    }
}

/// What the files were like that went into the last copy, so that those that are still the same needn't be read.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Seen(HashMap<String, (Vec<Mark>, Item)>);

impl Seen {
    /// Only those whose pieces are all still where the copies are.
    pub fn retain(&mut self, there: impl Fn(&Item) -> bool) {
        self.0.retain(|_, (_, item)| there(item));
    }

    fn same(&self, path: &str, found: &Found) -> Option<&Item> {
        let (marks, item) = self.0.get(path)?;
        let same = match (&found.kind, &item.what) {
            (Kind::File | Kind::Database, What::File { .. }) => *marks == found.marks,
            (Kind::Folder, What::Folder) => true,
            (Kind::Link(now), What::Link { to }) => now == to,
            _ => false,
        };
        same.then_some(item)
    }
}

#[derive(Debug)]
enum Kind {
    Folder,
    Link(String),
    File,
    /// A database, and its log if there is one.
    Database,
}

#[derive(Debug)]
struct Found {
    kind: Kind,
    /// Of the file, and of the log that goes with it.
    marks: Vec<Mark>,
    mode: Option<u32>,
}

impl Found {
    /// Its files, and what each is like.
    fn files<'a>(&'a self, path: &'a str) -> impl Iterator<Item = (String, Mark)> + 'a {
        self.marks.iter().enumerate().map(move |(i, mark)| (if i == 0 { path.to_owned() } else { format!("{path}{LOG}") }, *mark))
    }
}

/// The name of a file as text. One that isn't any gets a zero in front, which no real name has, and then its bytes.
fn text(name: &OsStr) -> String {
    match name.to_str() {
        Some(name) => name.to_owned(),
        None => name.as_bytes().iter().fold("\0".into(), |all, b| format!("{all}{b:02x}")),
    }
}

/// Where a path of these leads, in parts.
pub(crate) fn real(path: &str) -> Option<PathBuf> {
    let part = |part: &str| match part.strip_prefix('\0') {
        None => Some(part.into()),
        Some(hex) => {
            let bytes: Option<Vec<u8>> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()).collect();
            Some(OsStr::from_bytes(&bytes?).to_owned())
        }
    };
    path.split('/').map(part).collect()
}

/// Whether Cell would put this path in a copy.
pub(crate) fn belongs(path: &str) -> bool {
    !LEFT_OUT.contains(&path.split('/').next().unwrap_or_default())
}

/// An app's data as it was at one moment.
pub struct Taken {
    /// What's the same as in the last copy.
    pub(crate) same: Vec<Item>,
    /// What's new, without its pieces yet, and where to read it.
    pub(crate) fresh: Vec<(Item, PathBuf)>,
    marks: HashMap<String, Vec<Mark>>,
    /// How long the app was held still. Nothing if it didn't have to be.
    pub held: Option<Duration>,
    /// What isn't in the copy, and why.
    pub left_out: Vec<String>,
    stage: PathBuf,
}

impl Drop for Taken {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.stage);
    }
}

impl Taken {
    /// What to remember about these files for the next time, given what became of each.
    pub(crate) fn seen(&self, items: &[Item]) -> Seen {
        Seen(items.iter().filter(|i| i.damaged.is_none()).filter_map(|i| Some((i.path.clone(), (self.marks.get(&i.path)?.clone(), i.clone())))).collect())
    }
}

/// Everything in an app's folder that's data.
fn look(data: &Path, left_out: &mut Vec<String>) -> Answer<BTreeMap<String, Found>> {
    let mut all = BTreeMap::new();
    walk(data, "", &mut all, left_out)?;
    // A database's log isn't a file of its own.
    let logs: Vec<_> = all.keys().filter(|p| is_database(p)).map(|p| format!("{p}{LOG}")).collect();
    for path in logs {
        if let Some(log) = all.remove(&path) {
            let file = path.strip_suffix(LOG).expect("added above");
            all.get_mut(file).expect("it's where the name is from").marks.extend(log.marks);
        }
    }
    Ok(all)
}

/// Only those that workerd keeps. What a job leaves is its own business, and stays as it is.
fn is_database(path: &str) -> bool {
    (path.starts_with("objects/") || path.starts_with("queues/")) && path.ends_with(".sqlite")
}

fn walk(folder: &Path, under: &str, all: &mut BTreeMap<String, Found>, left_out: &mut Vec<String>) -> Answer<()> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) if e.kind() == ErrorKind::PermissionDenied && is_container_s(under) => {
            left_out.push(format!("{}: {ANOTHER_S}", under.trim_end_matches('/')));
            return Ok(());
        }
        Err(e) => return Err(at(folder)(e)),
    };
    let before = all.len();
    for entry in entries {
        let entry = entry.map_err(at(folder))?;
        let name = text(&entry.file_name());
        let path = format!("{under}{name}");
        let about = match entry.metadata() {
            Ok(about) => about,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(at(&entry.path())(e)),
        };
        if (under.is_empty() && LEFT_OUT.contains(&name.as_str())) || is_passing(&path) {
            continue;
        }
        if about.is_dir() {
            walk(&entry.path(), &format!("{path}/"), all, left_out)?;
        } else if about.is_symlink() {
            match fs::read_link(entry.path()) {
                Ok(to) => drop(all.insert(path, Found { kind: Kind::Link(text(to.as_os_str())), marks: Vec::new(), mode: None })),
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(at(&entry.path())(e)),
            }
        } else if about.is_file() && is_container_s(&path) && fs::File::open(entry.path()).is_err_and(|e| e.kind() == ErrorKind::PermissionDenied) {
            left_out.push(format!("{path}: {ANOTHER_S}"));
        } else if about.is_file() {
            let kind = if is_database(&path) { Kind::Database } else { Kind::File };
            let (mode, mark) = (about.permissions().mode() & 0o777, Mark::of(&path, &about));
            all.insert(path, Found { kind, marks: vec![mark], mode: (mode & 0o111 != 0).then_some(mode) });
        } else {
            left_out.push(format!("{path}: it's neither a file nor a folder"));
        }
    }
    if all.len() == before && !under.is_empty() {
        all.insert(under.trim_end_matches('/').to_owned(), Found { kind: Kind::Folder, marks: Vec::new(), mode: None });
    }
    Ok(())
}

/// A folder that a container has. On Linux what's in there can belong to another user.
fn is_container_s(path: &str) -> bool {
    path.starts_with("services/")
}

const ANOTHER_S: &str = "its container made it for another user of this computer, so Cell can't read it";

/// What's only there for a moment, or only for whoever has the files open now.
fn is_passing(path: &str) -> bool {
    let parts: Vec<_> = path.split('/').collect();
    match parts[..] {
        ["objects" | "queues", .., file] => file.ends_with(".sqlite-shm"),
        ["buckets", _, "tmp" | "lock"] => true,
        [file] => file.ends_with(".tmp"),
        ["jobs", _, _, file] => file.ends_with(".tmp"),
        _ => false,
    }
}

/// workerd writes a bucket's files elsewhere and moves them here, and never changes one after that.
fn never_changes(path: &str) -> bool {
    matches!(path.split('/').collect::<Vec<_>>()[..], ["buckets", _, "blobs" | "objects", _])
}

/// Reads one file into `stage`, where it has the same path.
fn read(data: &Path, stage: &Path, path: &str) -> std::io::Result<()> {
    let name = real(path).ok_or(ErrorKind::InvalidInput)?;
    let to = stage.join(&name);
    fs::create_dir_all(to.parent().expect("inside the stage"))?;
    let _ = fs::remove_file(&to);
    // A second name for the same bytes costs nothing, and holds on to them if the app deletes its own.
    if never_changes(path) && fs::hard_link(data.join(&name), &to).is_ok() {
        return Ok(());
    }
    // Where the disk can, this shares the bytes too, until one of the two changes.
    fs::copy(data.join(&name), &to).map(drop)
}

/// A job's own files. Programs write to them that aren't held still with the app.
fn is_job_s(path: &str) -> bool {
    path.starts_with("jobs/")
}

/// What Cell says about a run of a job.
fn is_about_a_run(path: &str) -> bool {
    matches!(path.split('/').collect::<Vec<_>>()[..], ["jobs", _, _, "run.json"])
}

/// What's on the stage, and what each file was like when it was read.
struct Stage<'a> {
    data: &'a Path,
    folder: &'a Path,
    has: HashMap<String, Mark>,
}

impl Stage<'_> {
    /// The files of these that aren't there as they are now.
    fn lacks(&self, found: &BTreeMap<String, Found>, last: &Seen) -> Vec<(String, Mark)> {
        let changed = found.iter().filter(|(path, f)| last.same(path, f).is_none());
        changed.flat_map(|(path, f)| f.files(path)).filter(|(path, mark)| self.has.get(path) != Some(mark)).collect()
    }

    /// Reads a file that was like this at `now`. Gives back whether it was still there.
    fn read(&mut self, path: &str, mark: Mark, now: SystemTime) -> Answer<bool> {
        self.has.remove(path);
        match read(self.data, self.folder, path) {
            // A file that was written to just now may be again without that showing, so it's read once more.
            Ok(()) if mark.settled(now) => drop(self.has.insert(path.to_owned(), mark)),
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(format!("{path}: {e}")),
        }
        Ok(true)
    }
}

/// Takes an app's data as it is now. `stage` is a folder for passing use on the same disk, and it's gone when what
/// this gives back is. `hold` keeps the app still for as long as what it gives back lives, and `release` ends
/// that and says whether it was still all along. Gives back nothing when nothing changed since the last copy.
pub fn take<H>(data: &Path, stage: &Path, last: &Seen, work: &Work, hold: impl FnOnce() -> Answer<H>, release: impl FnOnce(H) -> Answer<()>) -> Answer<Option<Taken>> {
    match fs::remove_dir_all(stage) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(at(stage)(e)),
        _ => {}
    }
    let mut taken = Taken { same: Vec::new(), fresh: Vec::new(), marks: HashMap::new(), held: None, left_out: Vec::new(), stage: stage.to_owned() };
    let mut on = Stage { data, folder: stage, has: HashMap::new() };

    for round in 0..ROUNDS {
        let now = SystemTime::now();
        let found = look(data, &mut Vec::new())?;
        if round == 0 && found.len() == last.0.len() && found.iter().all(|(path, f)| last.same(path, f).is_some()) {
            return Ok(None);
        }
        let todo = on.lacks(&found, last);
        if todo.is_empty() || (round > 0 && todo.iter().map(|(_, m)| m.size).sum::<u64>() < LITTLE) {
            break;
        }
        for (path, mark) in todo {
            work.go_on()?;
            on.read(&path, mark, now)?;
        }
    }

    let held = hold()?;
    let (start, now) = (Instant::now(), SystemTime::now());
    // Programs of jobs go on. What Cell says about each run comes first, so that no run is said to be over whose files
    // were read before it was.
    let mut runs = BTreeMap::new();
    walk(&data.join("jobs"), "jobs/", &mut runs, &mut Vec::new())?;
    runs.retain(|path, _| is_about_a_run(path));
    for (path, mark) in on.lacks(&runs, last) {
        if !on.read(&path, mark, now)? {
            runs.remove(&path);
        }
    }
    let mut found = look(data, &mut taken.left_out)?;
    let early: HashSet<_> = runs.keys().cloned().collect();
    runs.retain(|path, _| found.contains_key(path));
    found.extend(runs);
    let mut gone = Vec::new();
    for (path, mark) in on.lacks(&found, last).into_iter().filter(|(path, _)| !early.contains(path)) {
        work.go_on()?;
        if !on.read(&path, mark, now)? {
            if !is_job_s(&path) {
                return Err(format!("{path}: it went away while the app was held still"));
            }
            gone.push(path);
        }
    }
    release(held)?;
    taken.held = Some(start.elapsed());
    found.retain(|path, _| !gone.contains(path));

    for (path, found) in found {
        work.go_on()?;
        if let Some(item) = last.same(&path, &found) {
            taken.marks.insert(path, found.marks);
            taken.same.push(item.clone());
            continue;
        }
        if found.marks.iter().all(|m| m.settled(now)) {
            taken.marks.insert(path.clone(), found.marks.clone());
        }
        let what = match &found.kind {
            Kind::Folder => What::Folder,
            Kind::Link(to) => What::Link { to: to.clone() },
            Kind::File | Kind::Database => What::File { size: 0, pieces: Vec::new(), mode: found.mode },
        };
        let mut item = Item { path: path.clone(), what, damaged: None };
        let file = stage.join(real(&path).ok_or_else(|| format!("{path:?}: a name that can't be"))?);
        if matches!(found.kind, Kind::Database) {
            let log = stage.join(format!("{path}{LOG}"));
            match (found.marks.len() > 1, log.exists()) {
                (true, false) => return Err(format!("{path}: what was written last got lost on the way")),
                // From an earlier round. The app has added it to the database since.
                (false, true) => fs::remove_file(&log).map_err(at(&log))?,
                _ => {}
            }
            if let Err(why) = database::tidy(&file) {
                // Better a damaged one than none. What's left of its log goes along.
                item.damaged = Some(why);
                if log.exists() {
                    let item = Item { path: format!("{path}{LOG}"), what: What::File { size: 0, pieces: Vec::new(), mode: None }, damaged: None };
                    taken.fresh.push((item, log));
                }
            }
        }
        // Looking a database over uses this one up, if there is one.
        if path.ends_with(".sqlite-journal") && !file.exists() {
            continue;
        }
        taken.fresh.push((item, file));
    }
    Ok(Some(taken))
}

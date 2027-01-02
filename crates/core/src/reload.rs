//! Starts an app from a folder again when someone saves its code. It asks the files for their times, since that works
//! the same on every system and in a folder that a container has from outside.
//!
//! Many of these folders are clones that someone brings up to date: a `git pull`, then perhaps `npm ci` and a build,
//! one after the other and with pauses. That counts as one save, so the app starts again once, when all of it is there.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use cell_host::config::FILE;
use cell_host::programs::{Found, Step};
use cell_host::{App, JobState, KEPT, Sources, Status, StopsFor, packages};
use serde::Serialize;

use crate::apps::{Entry, plain};
use crate::clones::grown;
use crate::folders::Where;
use crate::{Answer, Core, git};

/// How often to look.
const LOOK: Duration = Duration::from_millis(500);
/// How long nothing has to change before that counts as saved. Some editors write several files, one after the other.
const QUIET: Duration = Duration::from_millis(400);
/// The same when npm or a build wrote it, and when Git did.
const QUIET_MADE: Duration = Duration::from_millis(1500);
const QUIET_PULLED: Duration = Duration::from_secs(5);
/// How long to wait for the rest of an update, after the last change. It may never come.
const REST: Duration = Duration::from_secs(180);
/// An app that changes its own code does that as long after each start, give or take this.
const SAME: f64 = 1.5;
/// How often in a row it may start again for that, and for the same files at any pace.
const OWN: usize = 3;
const IN_A_ROW: usize = 10;

/// Why an app goes on with the code that it had.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Why {
    /// The new code can't be built.
    Build,
    /// It wants packages that aren't there.
    Packages,
    /// Git brought it, and the rest of that update isn't here yet.
    Update,
    /// It can do more than before.
    More,
    /// A native program of it is in the middle of something.
    Job,
    /// Someone chose that it goes on.
    Kept,
    /// It changes its own code whenever it starts.
    Own,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stays {
    why: Why,
    text: String,
}

/// What a file was like: when it changed, and its size. Nothing if it isn't there.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(file: &Path) -> Stamp {
    fs::metadata(file).and_then(|m| Ok((m.modified()?, m.len()))).ok()
}

/// What changed, until the app has started again with it.
#[derive(Debug, Clone)]
struct Change {
    files: BTreeSet<PathBuf>,
    /// When the last of it changed.
    at: Instant,
    /// Whether Git brought any of it, and not someone who saved a file.
    pulled: Option<SystemTime>,
}

/// An app that runs.
struct Seen {
    pid: u32,
    files: BTreeMap<PathBuf, Stamp>,
    /// Those of its files that a build makes, as Git ignores them.
    made: BTreeSet<PathBuf>,
    /// The folder with its packages, if npm was done there when the app started.
    noted: Option<PathBuf>,
    /// Where Git keeps what it does in this folder.
    git: Option<PathBuf>,
    head: Stamp,
    /// What nobody has looked into yet.
    change: Option<Change>,
    /// When Git brought what still waits for packages.
    pulled: Option<SystemTime>,
    /// Whether someone is at it.
    busy: bool,
    stays: Option<Stays>,
    again: Again,
}

/// The last times in a row that an app started again for the same files.
#[derive(Debug, Clone, Default, PartialEq)]
struct Again {
    files: BTreeSet<PathBuf>,
    /// How many seconds after a start they had changed.
    after: Vec<f64>,
    /// What the app was found to do itself.
    own: Option<(BTreeSet<PathBuf>, f64)>,
}

impl Again {
    /// Adds one more, and tells whether the app is doing that itself.
    fn add(&mut self, files: &BTreeSet<PathBuf>, after: f64) -> bool {
        if self.own.as_ref().is_some_and(|(own, at)| files.is_subset(own) && (at - after).abs() <= SAME) {
            return true;
        }
        let same: BTreeSet<_> = self.files.intersection(files).cloned().collect();
        if same.is_empty() {
            (self.files, self.after) = (files.clone(), Vec::new());
        } else {
            self.files = same;
        }
        self.after.push(after);
        let last = |n: usize, is: &dyn Fn(f64) -> bool| self.after.len() > n && self.after.iter().rev().take(n + 1).all(|a| is(*a));
        let own = last(OWN, &|a| (a - after).abs() <= SAME) || last(IN_A_ROW, &|a| a < 60.0);
        if own {
            self.own = Some((std::mem::take(&mut self.files), after));
            self.after.clear();
        }
        own
    }
}

#[derive(Default)]
pub struct Saves(Mutex<HashMap<String, Seen>>);

impl Saves {
    /// Why an app goes on with the code that it had, if there's newer. Once it started again, that's over.
    pub fn stays(&self, id: &str, status: &Status) -> Option<Stays> {
        let Status::Running { pid, .. } = status else { return None };
        self.0.lock().unwrap().get(id).filter(|seen| seen.pid == *pid)?.stays.clone()
    }
}

/// The files that count for an app. While something is wrong with the new code, so do the folders that they're in: a
/// file that's missing may come.
fn files(sources: &Sources, dir: &Path, wrong: bool) -> BTreeSet<PathBuf> {
    let mut all: BTreeSet<_> = sources.files.iter().cloned().collect();
    all.insert(dir.join(FILE));
    if let Some(home) = packages::home(&sources.app, dir) {
        all.extend(packages::lists(&home));
    }
    if wrong {
        let folders: Vec<_> = all.iter().filter_map(|f| f.parent()).map(Path::to_owned).collect();
        all.extend(folders);
    }
    all
}

/// The repository that a folder is in, and where Git keeps its own files for that. They differ in a worktree.
fn repository(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let root = dir.ancestors().find(|d| d.join(".git").exists())?;
    let at = root.join(".git");
    let at = match fs::read_to_string(&at) {
        Ok(text) => root.join(text.trim().strip_prefix("gitdir:")?.trim()),
        Err(_) => at,
    };
    Some((root.to_owned(), at))
}

/// When Git last brought other files here. A commit brings none, so it doesn't count.
fn pulled(git: &Path) -> Stamp {
    let file = git.join("logs/HEAD");
    let last = || -> std::io::Result<String> {
        let mut file = fs::File::open(&file)?;
        let size = file.seek(SeekFrom::End(0))?;
        file.seek(SeekFrom::Start(size.saturating_sub(4096)))?;
        let mut text = Vec::new();
        file.read_to_end(&mut text)?;
        Ok(String::from_utf8_lossy(&text).lines().last().unwrap_or_default().to_owned())
    };
    last().ok().filter(|line| !line.split_once('\t').is_some_and(|(_, what)| what.starts_with("commit")))?;
    stamp(&file)
}

impl Seen {
    fn new(sources: &Sources, entry: &Entry, before: Option<Seen>) -> Self {
        let dir = entry.dir.canonicalize().unwrap_or_else(|_| entry.dir.clone());
        let repo = repository(&dir);
        let made = repo.as_ref().map(|(root, _)| git::ignored(root, &sources.files)).unwrap_or_default();
        let files: BTreeMap<_, _> = files(sources, &entry.dir, false).into_iter().map(|f| { let now = stamp(&f); (f, now) }).collect();
        let git = repo.map(|(_, git)| git);
        let head = git.as_deref().and_then(pulled);
        // What was saved while it was being made may not be in it.
        let late: BTreeSet<_> = files.iter().filter(|(_, s)| s.is_some_and(|(at, _)| at > sources.began)).map(|(f, _)| f.clone()).collect();
        let change = (!late.is_empty()).then(|| Change { files: late, at: Instant::now(), pulled: head.map(|(at, _)| at).filter(|at| *at > sources.began) });
        let noted = packages::home(&sources.app, &entry.dir).filter(|home| packages::lists(home)[1..].iter().all(|f| f.is_file()));
        Self { pid: sources.pid, files, made, noted, git, head, change, pulled: None, busy: false, stays: None, again: before.map(|b| b.again).unwrap_or_default() }
    }

    /// Looks at the files once more.
    fn look(&mut self, sources: &Sources, dir: &Path) {
        let mut changed = BTreeSet::new();
        let mut now = BTreeMap::new();
        for file in files(sources, dir, self.stays.is_some()) {
            let is = stamp(&file);
            // One that only counts from here on hasn't changed.
            if self.files.get(&file).is_some_and(|was| *was != is) {
                changed.insert(file.clone());
            }
            now.insert(file, is);
        }
        self.files = now;
        let head = self.git.as_deref().and_then(pulled);
        let moved = head.filter(|_| head != self.head).map(|(at, _)| at);
        if moved.is_some() {
            self.head = head;
        }
        if changed.is_empty() && (moved.is_none() || self.change.is_none()) {
            return;
        }
        let change = self.change.get_or_insert_with(|| Change { files: BTreeSet::new(), at: Instant::now(), pulled: None });
        change.files.extend(changed);
        change.at = Instant::now();
        change.pulled = moved.or(change.pulled).or(self.pulled);
    }

    /// What someone is still doing in the folder, as far as its files tell.
    fn goes_on(&self) -> bool {
        self.git.as_ref().is_some_and(|git| git.join("index.lock").exists())
            || self.noted.as_ref().is_some_and(|home| !packages::is_noted(home))
            || self.made.iter().any(|f| !f.exists())
    }

    /// What's still to come after Git brought something, in words.
    fn lacks(&self, pulled: SystemTime) -> Option<String> {
        if self.noted.as_ref().is_some_and(|home| packages::is_behind(home)) {
            return Some("its packages".into());
        }
        let older = !self.made.is_empty() && !self.made.iter().any(|f| stamp(f).is_some_and(|(at, _)| at > pulled));
        older.then(|| "what's built from it".into())
    }

    /// Whether it's time to look into what changed. If not, this may say why.
    fn due(&self, name: &str) -> Result<Option<Change>, Stays> {
        let Some(change) = &self.change else { return Ok(None) };
        let npm = self.noted.as_ref().is_some_and(|home| packages::lists(home).iter().any(|f| change.files.contains(f)));
        let quiet = if change.pulled.is_some() {
            QUIET_PULLED
        } else if npm || !self.made.is_disjoint(&change.files) {
            QUIET_MADE
        } else {
            QUIET
        };
        let since = change.at.elapsed();
        if since < quiet {
            return Ok(None);
        }
        if since < REST {
            if self.goes_on() {
                return Ok(None);
            }
            if let Some(what) = change.pulled.and_then(|at| self.lacks(at)) {
                return Err(Stays { why: Why::Update, text: format!("Git brought new code for {name}. It starts again once {what} is here too, or after three minutes.") });
            }
        }
        Ok(Some(change.clone()))
    }
}

impl Core {
    /// Looks for code that was saved, for as long as this core runs.
    pub(crate) fn watch_saves(self: &Arc<Self>) {
        while !self.closed.load(Ordering::SeqCst) {
            thread::sleep(LOOK);
            let host = self.host();
            let mut gone: Vec<String> = self.saves.0.lock().unwrap().keys().cloned().collect();
            for entry in self.registry.all().into_iter().filter(|e| e.git.is_none() && !e.by_hand) {
                let Some(sources) = host.sources(&entry.id) else { continue };
                gone.retain(|id| *id != entry.id);
                if let Some(change) = self.was_saved(&entry, &sources) {
                    let core = self.clone();
                    thread::spawn(move || {
                        let stays = core.take_up(&entry, &sources, &change);
                        core.say_why(&entry.id, sources.pid, change.pulled, stays);
                    });
                }
            }
            // One that stopped has nothing to wait for. Whoever is at it still says how that went.
            self.saves.0.lock().unwrap().retain(|id, seen| seen.busy || !gone.contains(id));
        }
    }

    /// What changed in an app's files, once that's all.
    fn was_saved(&self, entry: &Entry, sources: &Sources) -> Option<Change> {
        let known = self.saves.0.lock().unwrap().get(&entry.id).map(|seen| (seen.pid == sources.pid, seen.busy));
        match known {
            Some((_, true)) => return None,
            Some((true, false)) => {}
            _ => {
                let before = self.saves.0.lock().unwrap().remove(&entry.id);
                let seen = Seen::new(sources, entry, before);
                self.saves.0.lock().unwrap().insert(entry.id.clone(), seen);
                return None;
            }
        }
        // Whether npm could get what's missing, so that someone gets to see that.
        let can_get = || App::load(&entry.dir).is_ok_and(|app| packages::look(&app, &entry.dir).is_some());
        let waits = {
            let mut all = self.saves.0.lock().unwrap();
            let seen = all.get_mut(&entry.id)?;
            seen.look(sources, &entry.dir);
            if seen.change.is_none() && seen.stays.as_ref().is_some_and(|s| s.why == Why::Job) && !self.has_runs(&sources.app) {
                seen.change = Some(Change { files: BTreeSet::new(), at: Instant::now(), pulled: None });
            }
            match seen.due(&entry.name) {
                Ok(None) => return None,
                Ok(Some(change)) => {
                    (seen.busy, seen.change) = (true, None);
                    return Some(change);
                }
                Err(stays) if seen.stays.as_ref() == Some(&stays) => return None,
                Err(stays) => stays,
            }
        };
        let get = can_get();
        {
            let mut all = self.saves.0.lock().unwrap();
            let seen = all.get_mut(&entry.id)?;
            if get {
                seen.busy = true;
                return seen.change.take();
            }
            seen.stays = Some(waits.clone());
        }
        self.host().note(&entry.id, &waits.text);
        self.events.tell("apps", ());
        None
    }

    fn has_runs(&self, app: &App) -> bool {
        !app.jobs.is_empty() && self.host().jobs(app).iter().flat_map(|j| &j.runs).any(|r| matches!(r.status, JobState::Preparing | JobState::Queued | JobState::Running))
    }

    /// Notes how it went, and tells whoever watches if that's news.
    fn say_why(&self, id: &str, pid: u32, pulled: Option<SystemTime>, stays: Option<Stays>) {
        let news = {
            let mut all = self.saves.0.lock().unwrap();
            let Some(seen) = all.get_mut(id) else { return };
            seen.busy = false;
            seen.pulled = pulled.filter(|_| stays.as_ref().is_some_and(|s| s.why == Why::Packages));
            let news = seen.stays != stays;
            // What was saved meanwhile is still to be looked into. From here on other files may count.
            if let Some(sources) = self.host().sources(id).filter(|s| s.pid == pid)
                && let Ok(entry) = self.registry.find(id)
            {
                seen.look(&sources, &entry.dir);
                seen.stays.clone_from(&stays);
                seen.files.extend(files(&sources, &entry.dir, stays.is_some()).into_iter().filter(|f| !seen.files.contains_key(f)).map(|f| { let now = stamp(&f); (f, now) }).collect::<Vec<_>>());
            }
            seen.stays.clone_from(&stays);
            news
        };
        if let Some(stays) = stays.as_ref().filter(|_| news) {
            self.host().note(id, &stays.text);
        }
        if news {
            self.events.tell("apps", ());
        }
    }

    /// Whether an app can write into its own folder: with a program of its own, or as someone chose that folder for it.
    fn writes(&self, entry: &Entry, app: &App) -> bool {
        let within = |at: &Where| matches!(at, Where::Here { .. }) && (entry.dir.starts_with(at.path()) || at.path().starts_with(&entry.dir));
        !app.services.is_empty() || !app.jobs.is_empty() || entry.picked.values().any(|p| p.write && within(&p.place))
    }

    /// Notes that an app is about to start again for a change. If that's the app's own doing each time, this says so.
    fn its_own(&self, entry: &Entry, sources: &Sources, change: &Change) -> Option<Stays> {
        if change.files.is_empty() || !self.writes(entry, &sources.app) {
            return None;
        }
        let last = change.files.iter().filter_map(|f| stamp(f)).map(|(at, _)| at).max().unwrap_or_else(SystemTime::now);
        let mut all = self.saves.0.lock().unwrap();
        let again = &mut all.get_mut(&entry.id)?.again;
        if !again.add(&change.files, last.duration_since(sources.began).unwrap_or_default().as_secs_f64()) {
            return None;
        }
        let names: Vec<_> = again.own.iter().flat_map(|(files, _)| files).map(|f| f.strip_prefix(&entry.dir).unwrap_or(f).display().to_string()).collect();
        Some(Stays { why: Why::Own, text: format!("{} changes {} itself after each start, so Cell doesn't start it again for that.", entry.name, names.join(", ")) })
    }

    /// Starts an app that was in the middle of an update when it was to start again, once that's over.
    fn once_more(&self, entry: &Entry) {
        let since = Instant::now();
        while since.elapsed() < REST && !self.closed.load(Ordering::SeqCst) {
            thread::sleep(LOOK * 2);
            if self.is_up(&entry.id) || self.registry.find(&entry.id).is_ok_and(|e| !e.on || e.by_hand) {
                return;
            }
            let goes_on = self.saves.0.lock().unwrap().get(&entry.id).is_some_and(Seen::goes_on);
            if !goes_on && App::load(&entry.dir).is_ok_and(|app| packages::look(&app, &entry.dir).is_none()) && self.host().try_build(&entry.dir, None).is_ok() {
                let _ = self.run(entry);
                return;
            }
        }
    }

    /// Starts an app with the code that was saved, if that's another app. If it can't, this gives back why.
    fn take_up(&self, entry: &Entry, sources: &Sources, change: &Change) -> Option<Stays> {
        let (host, id, late) = (self.host(), &entry.id, change.at.elapsed() >= REST);
        let stays = |why, text: String| Some(Stays { why, text });
        let builds = || -> Answer<bool> { host.is_new(id, &self.start_of(entry)) };
        let goes_on = |e: String| stays(Why::Build, format!("What was saved last can't be built, so {} goes on as it was.\n\n{e}", entry.name));
        let app = match App::load(&entry.dir) {
            Ok(app) => app,
            Err(e) => return goes_on(e),
        };
        if let Err(e) = host.check_classes(&app) {
            return stays(Why::Build, format!("What was saved last doesn't fit what {} stored, so it goes on as it was. {e}", entry.name));
        }
        if let Some(need) = packages::look(&app, &entry.dir) {
            return match need.found {
                Found::Get(Step::Packages { names, .. }) => stays(Why::Packages, format!("What was saved last needs other npm packages than are here: {}. {} goes on as it was.", names.join(", "), entry.name)),
                Found::No(why) => stays(Why::Packages, format!("What was saved last needs npm packages that aren't here. {}. {} goes on as it was.", plain(&why), entry.name)),
                _ => None,
            };
        }
        match builds() {
            Ok(true) => {}
            Ok(false) => return None,
            Err(e) => return goes_on(e),
        }
        // Nobody agreed to this yet. Restart, as someone's own click, is a yes.
        let more = grown(Some((&sources.app, &entry.dir)), (&app, &entry.dir));
        if !more.is_empty() {
            return stays(Why::More, format!("What was saved last can do more than before, so it waits until you restart {}. {}.", entry.name, more.join(". ")));
        }
        if self.has_runs(&sources.app) {
            return stays(Why::Job, format!("{} has new code, and starts again with it once its job is done.", entry.name));
        }
        let own = self.its_own(entry, sources, change);
        if own.is_some() {
            return own;
        }
        // Someone else is about to stop it.
        if host.waiting().iter().any(|w| w.id == *id) {
            return None;
        }
        let _ready = match host.settle(std::slice::from_ref(id), StopsFor::Restart) {
            Ok(ready) => ready,
            Err(e) if e == KEPT => return stays(Why::Kept, format!("{} has new code, and goes on without it as someone chose that.", entry.name)),
            Err(e) => return goes_on(e),
        };
        // That can take a while, and a lot can happen meanwhile, such as a restart by hand.
        let alone = self.restarts.lock().unwrap();
        if host.sources(id).is_none_or(|now| now.pid != sources.pid) || self.registry.find(id).is_ok_and(|e| !e.on || e.by_hand) {
            return None;
        }
        // If someone is at it again, this waits for that too.
        if let Some(seen) = self.saves.0.lock().unwrap().get_mut(id).filter(|seen| !late && seen.goes_on()) {
            seen.change = Some(change.clone());
            return None;
        }
        match builds() {
            Ok(true) => {}
            Ok(false) => return None,
            Err(e) => return goes_on(e),
        }
        host.note(id, "its code was saved, so it starts again with that");
        host.stop(id);
        // Someone may have stopped it just then.
        if self.registry.find(id).is_ok_and(|e| !e.on) {
            return None;
        }
        // If it can't start, it says so itself.
        let started = self.run(entry);
        drop(alone);
        if started.is_err() {
            self.once_more(entry);
        }
        None
    }

    /// Whether an app starts again by itself when its code is saved.
    pub(crate) fn reload_on_save(&self, id: &str, on: bool) -> Answer<()> {
        self.registry.edit(id, |e| e.by_hand = !on)?;
        self.saves.0.lock().unwrap().retain(|other, seen| other != id || seen.busy);
        self.events.tell("apps", ());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(all: &[&str]) -> BTreeSet<PathBuf> {
        all.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn an_app_that_changes_its_own_code_is_found_out() {
        let mut again = Again::default();
        let own = set(&["made.js"]);
        assert_eq!([2.0, 2.3, 1.8, 2.1].map(|after| again.add(&own, after)), [false, false, false, true]);
        // Someone saves something else, and the app does it again.
        assert!(!again.add(&set(&["web.js"]), 2.0));
        assert!(again.add(&own, 2.2));
        // That file at another time is someone's own doing.
        assert!(!again.add(&own, 40.0));
    }

    #[test]
    fn someone_who_saves_often_is_not() {
        let mut again = Again::default();
        let web = set(&["web.js"]);
        assert!([3.0, 9.0, 21.0, 4.0, 70.0, 12.0, 30.0, 8.0].iter().all(|after| !again.add(&web, *after)));
        assert!((0..40).all(|i| !again.add(&set(&[["a.js", "b.js"][i % 2]]), 2.0)));
    }

    #[test]
    fn only_what_git_brought_counts_as_that() {
        let dir = std::env::temp_dir().join(format!("cell-reload-{}", std::process::id()));
        fs::create_dir_all(dir.join("logs")).unwrap();
        let says = |what: &str| fs::write(dir.join("logs/HEAD"), format!("0 1 A <a@b> 1 +0000\tclone: from x\n1 2 A <a@b> 2 +0000\t{what}\n")).unwrap();
        for (what, is) in [("pull: Fast-forward", true), ("checkout: moving from a to b", true), ("commit: x", false), ("commit (amend): x", false)] {
            says(what);
            assert_eq!(pulled(&dir).is_some(), is, "{what}");
        }
        fs::remove_dir_all(&dir).unwrap();
        assert!(pulled(&dir).is_none());
    }
}

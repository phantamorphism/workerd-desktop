//! Starts an app from a folder again when someone saves its code. It asks the files for their times, since that works
//! the same on every system and in a folder that a container has from outside.

use std::collections::HashMap;
use std::fs;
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
use crate::{Answer, Core};

/// How often to look, and how long nothing has to change before that counts as saved. Git and some editors write several
/// files, one after the other.
const LOOK: Duration = Duration::from_millis(500);
const QUIET: Duration = Duration::from_millis(400);

/// Why an app goes on with the code that it had.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Why {
    /// The new code can't be built.
    Build,
    /// It wants packages that aren't there.
    Packages,
    /// It can do more than before.
    More,
    /// A native program of it is in the middle of something.
    Job,
    /// Someone chose that it goes on.
    Kept,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stays {
    why: Why,
    text: String,
}

/// What a file was like: when it changed, and its size.
type Stamp = Vec<Option<(SystemTime, u64)>>;

/// An app that runs.
struct Seen {
    pid: u32,
    stamp: Stamp,
    /// When something changed that nobody has looked into yet.
    since: Option<Instant>,
    /// Whether someone is at it.
    busy: bool,
    stays: Option<Stays>,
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
fn files(sources: &Sources, dir: &Path, wrong: bool) -> Vec<PathBuf> {
    let mut all = sources.files.clone();
    all.push(dir.join(FILE));
    if let Some(home) = packages::home(&sources.app, dir) {
        all.extend(["package.json", "package-lock.json", "node_modules/.package-lock.json"].map(|f| home.join(f)));
    }
    if wrong {
        let mut folders: Vec<_> = all.iter().filter_map(|f| f.parent()).map(Path::to_owned).collect();
        folders.sort();
        folders.dedup();
        all.extend(folders);
    }
    all
}

fn stamp(files: &[PathBuf]) -> Stamp {
    files.iter().map(|f| fs::metadata(f).and_then(|m| Ok((m.modified()?, m.len()))).ok()).collect()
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
                if self.was_saved(&entry, &sources) {
                    let core = self.clone();
                    thread::spawn(move || {
                        let stays = core.take_up(&entry, &sources);
                        core.say_why(&entry.id, sources.pid, stays);
                    });
                }
            }
            // One that stopped has nothing to wait for. Whoever is at it still says how that went.
            self.saves.0.lock().unwrap().retain(|id, seen| seen.busy || !gone.contains(id));
        }
    }

    /// Whether an app's files changed, and then went quiet.
    fn was_saved(&self, entry: &Entry, sources: &Sources) -> bool {
        let mut all = self.saves.0.lock().unwrap();
        let known = all.get(&entry.id).filter(|seen| seen.pid == sources.pid);
        let wrong = known.is_some_and(|seen| seen.stays.is_some());
        let now = stamp(&files(sources, &entry.dir, wrong));
        if known.is_none() {
            if all.get(&entry.id).is_some_and(|seen| seen.busy) {
                return false;
            }
            // What was saved while it was being made may not be in it.
            let late = now.iter().flatten().any(|(at, _)| *at > sources.began);
            all.insert(entry.id.clone(), Seen { pid: sources.pid, stamp: now, since: late.then(Instant::now), busy: false, stays: None });
            return false;
        }
        let seen = all.get_mut(&entry.id).expect("it's known");
        if seen.busy {
            return false;
        }
        if seen.stamp != now {
            (seen.stamp, seen.since) = (now, Some(Instant::now()));
        }
        let waits = seen.stays.as_ref().is_some_and(|s| s.why == Why::Job) && seen.since.is_none() && !self.has_runs(&sources.app);
        let saved = waits || seen.since.is_some_and(|at| at.elapsed() >= QUIET);
        if saved {
            (seen.busy, seen.since) = (true, None);
        }
        saved
    }

    fn has_runs(&self, app: &App) -> bool {
        !app.jobs.is_empty() && self.host().jobs(app).iter().flat_map(|j| &j.runs).any(|r| matches!(r.status, JobState::Preparing | JobState::Queued | JobState::Running))
    }

    /// Notes how it went, and tells whoever watches if that's news.
    fn say_why(&self, id: &str, pid: u32, stays: Option<Stays>) {
        let news = {
            let mut all = self.saves.0.lock().unwrap();
            let Some(seen) = all.get_mut(id) else { return };
            seen.busy = false;
            let news = seen.stays != stays;
            // From here on other files count, and what was saved meanwhile is still to be looked into.
            if let Some(sources) = self.host().sources(id).filter(|s| s.pid == pid)
                && let Ok(entry) = self.registry.find(id)
            {
                let (had, now) = (files(&sources, &entry.dir, seen.stays.is_some()), files(&sources, &entry.dir, stays.is_some()));
                let same = stamp(&had) == seen.stamp;
                seen.stamp = stamp(&now);
                seen.since = (!same).then(Instant::now);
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

    /// Starts an app with the code that was saved, if that's another app. If it can't, this gives back why.
    fn take_up(&self, entry: &Entry, sources: &Sources) -> Option<Stays> {
        let (host, id) = (self.host(), &entry.id);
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
        // Someone else is about to stop it.
        if host.waiting().iter().any(|w| w.id == *id) {
            return None;
        }
        let _ready = match host.settle(std::slice::from_ref(id), StopsFor::Restart) {
            Ok(ready) => ready,
            Err(e) if e == KEPT => return stays(Why::Kept, format!("{} has new code, and goes on without it as someone chose that.", entry.name)),
            Err(e) => return goes_on(e),
        };
        // That can take a while, and a lot can happen meanwhile.
        if host.sources(id).is_none_or(|now| now.pid != sources.pid) || self.registry.find(id).is_ok_and(|e| !e.on || e.by_hand) {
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
        let _ = self.run(entry);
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

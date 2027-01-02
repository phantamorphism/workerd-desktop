//! Apps that come from Git: getting one, what it needs a yes for, and new versions of it.
//!
//! Each app has a clone of its own in `git/<id>/<commit>`. What someone only looks at is in `git/.new`. Nothing
//! that's in a repository runs until they said yes to it, and a new version is made ready beside the one that runs.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cell_backup::Why;
use cell_host::config::{self, Access, Container, FILE, Network};
use cell_host::packages;
use cell_host::programs::{self, Step};
use cell_host::sites::covered;
use cell_host::tend::{Cancel, Errand};
use cell_host::{App, Class, Host, Now, STOPPED, Start, StopsFor, secrets};
use crate::apps;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::apps::{Entry, Found, look, plain};
use crate::git::{self, Address, At, Follows, apps_in, changed, inside};
use crate::needs::{Waits, is_ahead};
use crate::programs::{can, get, words};
use crate::{Answer, Core, settings};

/// How long one build step can take.
const BUILD: Duration = Duration::from_secs(60 * 60);
/// How often to look for new versions, and how soon again when that didn't work.
pub(crate) const DAY: Duration = Duration::from_secs(24 * 60 * 60);
pub(crate) const HOUR: Duration = Duration::from_secs(60 * 60);

/// Where an app in the list came from.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    pub address: String,
    /// The app's folder in the repository, if it isn't the whole of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub follows: Follows,
    pub at: At,
    /// A newer one, from the last look.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newer: Option<At>,
    /// One that's newer still, and for a newer Cell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits: Option<Waits>,
    /// When that look was, in milliseconds since 1970.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<i64>,
    /// Why the last look or the last update didn't work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// What its build changed or added in the clone, so that it isn't taken for someone's own work.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub made: Vec<String>,
    /// What to go back to, until this version has started once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Before>,
    /// What another version of Cell says about it.
    #[serde(flatten)]
    pub others: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Before {
    dir: PathBuf,
    at: At,
    /// Whether its first page answered. If not, a new one needn't either.
    showed: bool,
    #[serde(default)]
    made: Vec<String>,
    /// The classes whose data goes once the new version has started, as someone agreed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    deletes: Vec<String>,
}

impl Before {
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }
}

/// A clone that someone looks at, and may want.
pub(crate) struct Stage {
    clone: PathBuf,
    address: String,
    follows: Follows,
    at: At,
    /// The app that this is a new version of.
    of: Option<String>,
    /// How its apps get the programs that they need, as it was shown.
    shown: Vec<Step>,
}

struct Job {
    cancel: Arc<Cancel>,
    runs: bool,
    since: Instant,
    stage: Option<Stage>,
    /// The app that it updates.
    of: Option<String>,
}

pub struct Clones {
    folder: PathBuf,
    /// What's under way or waits for a yes, by a name that whoever asked made up.
    jobs: Mutex<HashMap<String, Job>>,
    /// What only one can do at a time.
    held: Mutex<HashSet<String>>,
    tried: Mutex<HashMap<String, Instant>>,
    count: AtomicU64,
}

struct Hold<'a>(&'a Clones, String);

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        self.0.held.lock().unwrap().remove(&self.1);
    }
}

/// An app in a repository, with what it does before it runs.
#[derive(Serialize)]
pub struct Offer {
    #[serde(flatten)]
    found: Found,
    /// Where in the repository it is. Empty for the whole of it.
    folder: String,
    /// What runs on this computer to make it ready.
    build: Vec<String>,
    /// All that it can reach and runs, in words.
    reach: Vec<String>,
    /// Whether an app with its id left data here, which this one would get.
    data: bool,
    /// The extensions that come with it, each of which is installed on its own.
    with: Vec<Offer>,
}

impl Offer {
    /// How it and what comes with it get the programs that they need.
    fn steps(&self) -> Vec<Step> {
        self.found.needs.iter().filter_map(|n| n.step.clone()).chain(self.with.iter().flat_map(Self::steps)).collect()
    }
}

/// What came of installing an app and some of the extensions that come with it.
#[derive(Serialize)]
pub struct Installed {
    pub id: String,
    with: Vec<String>,
    /// Those that couldn't be, and why. The app is here all the same.
    failed: Vec<String>,
}

/// What a repository has.
#[derive(Serialize)]
pub struct Got {
    name: String,
    address: String,
    /// The version, or the branch and commit.
    at: String,
    follows: Follows,
    apps: Vec<Offer>,
    broken: Vec<String>,
    /// Why this isn't the newest version, if it isn't.
    waits: Option<String>,
}

/// What an update would change.
#[derive(Serialize)]
pub struct Change {
    from: String,
    to: String,
    app: Offer,
    /// What the new version can do or runs that this one doesn't.
    grown: Vec<String>,
    /// What this one keeps that the new version has no name for.
    lost: Vec<String>,
    /// What it deletes of what this one stored, for good.
    deletes: Vec<String>,
    #[serde(skip)]
    classes: Vec<String>,
    /// The files in the clone that someone changed here. They go.
    changed: Vec<String>,
}

pub(crate) fn now() -> i64 {
    i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()).unwrap_or(0)
}

pub(crate) fn remove(folder: &Path) -> Answer<()> {
    /// Some builds leave folders that nobody may change.
    fn open_up(folder: &Path) {
        let _ = fs::set_permissions(folder, fs::Permissions::from_mode(0o700));
        fs::read_dir(folder).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).for_each(|e| open_up(&e.path()));
    }
    let mut done = fs::remove_dir_all(folder);
    if done.as_ref().is_err_and(|e| e.kind() == ErrorKind::PermissionDenied) {
        open_up(folder);
        done = fs::remove_dir_all(folder);
    }
    match done {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(format!("{}: {e}", folder.display())),
        _ => Ok(()),
    }
}

/// The same for what nobody needs any more. If it stays, it's only in the way.
fn clear(folder: &Path) {
    if let Err(e) = remove(folder) {
        eprintln!("{e}");
    }
}

/// Where the copies of apps' data are while a new version is tried.
struct Copies {
    folder: PathBuf,
    /// A whole copy. That it's there means that what has the app's own place may not be as it was.
    whole: PathBuf,
    /// Half of one, or what was left over.
    part: PathBuf,
}

impl Copies {
    fn of(storage: &Path, id: &str) -> Self {
        let folder = storage.join(".before");
        Self { whole: folder.join("whole").join(id), part: folder.join("part").join(id), folder }
    }

    fn take(&self, host: &Host, id: &str) -> Answer<()> {
        let (_rest, state) = (host.at_rest(id)?, &host.state_dir(id));
        let io = |e: std::io::Error| format!("{}: {e}", self.folder.display());
        remove(&self.part)?;
        for to in [&self.whole, &self.part] {
            fs::create_dir_all(to.parent().expect("in a folder")).map_err(io)?;
        }
        settings::copy(state, &self.part)?;
        fs::rename(&self.part, &self.whole).map_err(io)
    }

    /// Puts the data back as it was. At no moment is there none.
    fn put_back(&self, host: &Host, id: &str) -> Answer<()> {
        let (_rest, state) = (host.at_rest(id)?, &host.state_dir(id));
        let at = |e: std::io::Error| format!("{}: {e}", state.display());
        remove(&self.part)?;
        fs::create_dir_all(self.part.parent().expect("in a folder")).map_err(at)?;
        if state.exists() {
            fs::rename(state, &self.part).map_err(at)?;
        }
        if let Err(e) = fs::rename(&self.whole, state) {
            let _ = fs::rename(&self.part, state);
            return Err(at(e));
        }
        self.tidy();
        Ok(())
    }

    /// The copy isn't needed any more. First it stops being a whole one, since deleting takes a while.
    fn drop(&self) -> Answer<()> {
        if self.whole.exists() {
            remove(&self.part)?;
            fs::create_dir_all(self.part.parent().expect("in a folder")).and_then(|()| fs::rename(&self.whole, &self.part)).map_err(|e| format!("{}: {e}", self.whole.display()))?;
        }
        self.tidy();
        Ok(())
    }

    fn tidy(&self) {
        clear(&self.part);
        for folder in [self.whole.parent(), self.part.parent(), Some(&*self.folder)].into_iter().flatten() {
            // Only with nothing in it.
            let _ = fs::remove_dir(folder);
        }
    }
}

/// The folder of an app in a clone. Links in a repository can lead anywhere, so this looks where it really is.
fn app_folder(clone: &Path, folder: &str) -> Answer<PathBuf> {
    let dir = clone.join(inside(folder)?).canonicalize().map_err(|_| format!("There's no folder {folder} in the repository."))?;
    if dir.starts_with(clone) { Ok(dir) } else { Err(format!("{folder} isn't a folder in the repository.")) }
}

/// Where all of an app's code has to be. What runs on this computer as its user can go anywhere already.
fn within(app: &App, dir: &Path, clone: &Path) -> Option<PathBuf> {
    (app.build_steps(dir).is_empty() && app.commands().is_empty()).then(|| clone.to_owned())
}

/// What loading code comes to for whoever agrees to an app once, and not to each thing that it runs.
const LOADS: &str = "It can run code that isn't in its repository, such as a plugin that it gets later. You aren't asked each time";

/// What `new` can do that `old` can't. Without an old one, that's all that it can do.
pub(crate) fn grown(old: Option<(&App, &Path)>, (new, new_dir): (&App, &Path)) -> Vec<String> {
    let old_app = old.map(|(app, _)| app);
    let widest = |app: &App| Network::widest(app.workers.values().map(|w| &w.network));
    let mut all = Vec::new();
    let steps: Vec<_> = { let had = old.map(|(app, dir)| app.build_steps(dir)).unwrap_or_default(); new.build_steps(new_dir).into_iter().filter(|s| !had.contains(s)).collect() };
    if !steps.is_empty() {
        all.push(format!("It runs this on your computer to get ready: {}", steps.join(", then ")));
    }
    // Other packages from where the old version had its own are what an update is for.
    let same = old.is_some_and(|(app, dir)| packages::from(new, new_dir).is_subset(&packages::from(app, dir)));
    all.extend(programs::steps(new, new_dir).unwrap_or_default().iter().filter(|step| !(same && matches!(step, Step::Packages { .. }))).map(words));
    let commands: Vec<_> = new.commands().into_iter().filter(|p| !old_app.is_some_and(|o| o.commands().contains(p))).map(|p| p.join(" ")).collect();
    if !commands.is_empty() {
        all.push(format!("It runs {}. A native program can do anything that you can on this computer", commands.join(", ")));
    }
    if new.loads_code() && !old_app.is_some_and(App::loads_code) {
        all.push(LOADS.into());
    }
    let has = |app: &App, what: fn(&Container) -> bool| app.containers().iter().any(|(_, _, c)| what(c));
    if has(new, |_| true) && !old_app.is_some_and(|o| has(o, |_| true)) {
        let kept = if has(new, |c| c.fuse) { "" } else { ". They can't get to your files" };
        all.push(format!("It runs Linux containers on this computer, with Docker{kept}"));
    }
    if has(new, |c| c.fuse) && !old_app.is_some_and(|o| has(o, |c| c.fuse)) {
        all.push("Its containers can mount folders (FUSE). A program that wants to can get out of one with that, and then reach your files and your network".into());
    }
    for (name, now) in new.standing() {
        let before = old_app.and_then(|o| o.services.get(name)?.container.as_ref());
        if before.is_none_or(|before| apps::gets_more(before, now)) {
            all.push(format!("It runs the container {}", apps::gets(name, now)));
        }
    }
    if let Some(more) = widest(new).beyond(&old_app.map_or(Network::None, widest)) {
        all.push(format!("It can reach {more}"));
    }
    if new.access == Access::Local && old_app.is_none_or(|o| o.access != Access::Local) {
        all.push("Anything on this computer can call it".into());
    }
    let open: Vec<_> = new.public.iter().filter(|f| !old_app.is_some_and(|o| o.public.contains(f))).cloned().collect();
    if !open.is_empty() {
        all.push(format!("Whoever reaches its address can ask for what's in {}", open.join(", ")));
    }
    let frames: Vec<_> = new.frames.iter().filter(|s| !old_app.is_some_and(|o| covered(s, &o.frames))).cloned().collect();
    if !frames.is_empty() {
        all.push(format!("It shows pages of {} in its windows", frames.join(", ")));
    }
    let had = old_app.map(App::secrets).unwrap_or_default();
    let secrets: Vec<_> = new.secrets().into_iter().filter(|s| !had.contains(s)).collect();
    if !secrets.is_empty() {
        all.push(format!("It asks for these secrets: {}", secrets.join(", ")));
    }
    for (name, f) in &new.folders {
        match old_app.and_then(|o| o.folders.get(name)) {
            None => all.push(format!("It asks for a folder of yours, {}: {name}, \"{}\". It has none until you choose one", if f.write { "to read and to change what's in it" } else { "to read" }, f.about.trim())),
            Some(had) if f.write && !had.write => all.push(format!("It asks to change and delete what's in the folder for {name}. It still only reads there, until you allow that in its settings")),
            _ => {}
        }
    }
    let uses: [(fn(&App) -> bool, &str); 3] = [
        (App::notifies, "It shows notifications. You can turn them off in its settings"),
        (App::asks_for_files, "It can ask you for files. It gets only those that you pick"),
        (|app| app.tray.is_some(), "It has an icon in the menu bar or tray while it runs. You can turn that off in its settings"),
    ];
    all.extend(uses.iter().filter(|(does, _)| does(new) && !old_app.is_some_and(does)).map(|(_, what)| (*what).to_owned()));
    // Who gets a secret that it had already counts too.
    for (_, k) in new.kept() {
        let was: Vec<_> = old_app.iter().flat_map(|o| o.kept()).filter(|(_, o)| o.name == k.name).map(|(_, o)| o).collect();
        if !had.contains(&k.name) || !was.is_empty() {
            let sites: Vec<_> = k.sites.iter().filter(|s| !was.iter().any(|o| o.sites.contains(s))).cloned().collect();
            if !sites.is_empty() {
                all.push(format!("It can send {} to {}", k.name, sites.join(", ")));
            }
            if k.seen && !was.iter().any(|o| o.seen) {
                all.push(format!("Its code can read {}", k.name));
            }
        }
    }
    let freed: Vec<_> = old_app.iter().flat_map(|o| o.kept()).map(|(_, k)| k.name.clone()).filter(|name| new.secrets().contains(name) && !new.kept().iter().any(|(_, k)| k.name == *name)).collect();
    if !freed.is_empty() {
        all.push(format!("Its code can read {}, and send it anywhere that it reaches", freed.join(", ")));
    }
    for service in new.connections().into_iter().filter(|s| !old_app.is_some_and(|o| o.connections().contains(s))).filter_map(cell_host::connections::service) {
        all.push(format!("It asks to use your {} account. It can't until you let it", service.name));
    }
    let asks: Vec<_> = new.asks().into_iter().filter(|a| !old_app.is_some_and(|o| o.asks().contains(a))).map(|(id, what)| format!("{id} for {what}")).collect();
    if !asks.is_empty() {
        all.push(format!("It can ask {}", asks.join(", ")));
    }
    let addresses: Vec<_> = new.addresses().into_iter().filter(|a| !old_app.is_some_and(|o| o.addresses().contains(a)))
        .map(|a| format!("{a} on {}", if config::Address::parse(a).is_ok_and(|a| a.is_this_computer()) { "your computer" } else { "your network" })).collect();
    if !addresses.is_empty() {
        all.push(format!("It can reach {}", addresses.join(", ")));
    }
    if let Some(to) = &new.extends {
        let same = old_app.filter(|o| o.extends.as_ref().is_some_and(|e| e.app == to.app));
        let uses: Vec<_> = new.uses().into_iter().filter(|u| !same.is_some_and(|o| o.uses().contains(u))).collect();
        if !uses.is_empty() {
            all.push(format!("It calls {} from {}", uses.join(", "), to.app));
        }
    }
    let shares: Vec<_> = new.added().into_iter().filter(|s| !old_app.is_some_and(|o| o.added().contains(s))).map(|(a, _)| format!("{} from {}", a.name, a.from)).collect();
    if !shares.is_empty() {
        all.push(format!("It uses {}, which other apps can use too", shares.join(", ")));
    }
    let follows: Vec<_> = new.follows().into_iter().filter(|f| !old_app.is_some_and(|o| o.follows().contains(f))).map(|(id, topic)| format!("{topic} from {id}")).collect();
    if !follows.is_empty() {
        all.push(format!("It gets every event in {}", follows.join(", ")));
    }
    all.iter().map(|line| plain(line)).collect()
}

/// What an app's data is filed under, apart from its classes: the folder, and how to say it. All its queues share a folder.
fn kept_as(app: &App) -> Vec<(PathBuf, String)> {
    let buckets = app.buckets().into_iter().map(str::to_owned);
    let lists = app.queues.keys().map(|q| format!("the queue {q}")).chain(app.topics.keys().map(|t| format!("the topic {t}")));
    buckets.map(|b| (Path::new("buckets").join(&b), format!("the bucket {b}"))).chain(lists.map(|l| (PathBuf::from("queues"), l))).chain(app.jobs.keys().map(|j| (Path::new("jobs").join(j), format!("the runs of {j}")))).collect()
}

fn home(folder: &Path, id: &str, at: &At) -> PathBuf {
    folder.join(id).join(&at.commit[..at.commit.len().min(12)])
}

impl Clones {
    /// Takes away what a core that ended halfway left here. `listed` are the apps in the list, and `unread` are those
    /// that this Cell can't read, whose clones are for the one that can.
    pub fn open(folder: PathBuf, listed: &[Entry], unread: &[String]) -> Answer<Self> {
        let at = |e: std::io::Error| format!("{}: {e}", folder.display());
        fs::create_dir_all(&folder).map_err(at)?;
        let folder = folder.canonicalize().map_err(at)?;
        clear(&folder.join(".new"));
        let used: HashSet<_> = listed
            .iter()
            .filter_map(|e| Some((e, e.git.as_ref()?)))
            .flat_map(|(e, g)| [Some(&g.at), g.before.as_ref().map(|b| &b.at)].into_iter().flatten().map(|at| home(&folder, &e.id, at)))
            .collect();
        for app in fs::read_dir(&folder).map_err(at)?.flatten().filter(|e| !unread.iter().any(|id| e.file_name() == **id)).map(|e| e.path()) {
            for clone in fs::read_dir(&app).into_iter().flatten().flatten().map(|e| e.path()).filter(|c| c.is_dir()) {
                if !used.contains(&clone) {
                    clear(&clone);
                }
            }
            // Only one with nothing in it goes.
            let _ = fs::remove_dir(app);
        }
        Ok(Self { folder, jobs: Mutex::default(), held: Mutex::default(), tried: Mutex::default(), count: AtomicU64::default() })
    }

    fn hold(&self, what: String, else_say: &str) -> Answer<Hold<'_>> {
        if self.held.lock().unwrap().insert(what.clone()) { Ok(Hold(self, what)) } else { Err(else_say.to_owned()) }
    }

    fn home(&self, id: &str, at: &At) -> PathBuf {
        home(&self.folder, id, at)
    }

    /// Whether something is under way that ending the core would cut off.
    pub fn busy(&self) -> bool {
        self.jobs.lock().unwrap().values().any(|j| j.runs)
    }

    /// Forgets what nobody came back for.
    pub fn tidy(&self) {
        let old: Vec<_> = self.jobs.lock().unwrap().iter().filter(|(_, j)| !j.runs && j.since.elapsed() > HOUR).map(|(name, _)| name.clone()).collect();
        for job in old {
            self.drop_job(&job);
        }
    }

    /// Ends what's under way by this name, and takes away what it got.
    /// Gives back the app that it was for, if it was an update.
    pub fn drop_job(&self, name: &str) -> Option<String> {
        let mut jobs = self.jobs.lock().unwrap();
        let job = jobs.get(name)?;
        job.cancel.cancel();
        let of = job.of.clone();
        // One that runs still takes its own things away.
        if !job.runs && let Some(Job { stage: Some(stage), .. }) = jobs.remove(name) {
            drop(jobs);
            let _ = remove(&stage.clone);
        }
        of
    }

    /// Does something that takes a while and can be cancelled by this name.
    pub(crate) fn work<T>(&self, name: &str, what: impl FnOnce(&Cancel, Option<Stage>) -> Answer<(T, Option<Stage>)>) -> Answer<T> {
        let (cancel, stage) = {
            let mut jobs = self.jobs.lock().unwrap();
            let cancel = Arc::new(Cancel::default());
            let stage = match jobs.remove(name) {
                Some(job) if job.runs => {
                    jobs.insert(name.to_owned(), job);
                    return Err("That's under way already.".into());
                }
                job => job.and_then(|j| j.stage),
            };
            jobs.insert(name.to_owned(), Job { cancel: cancel.clone(), runs: true, since: Instant::now(), stage: None, of: stage.as_ref().and_then(|s: &Stage| s.of.clone()) });
            (cancel, stage)
        };
        let done = what(&cancel, stage).and_then(|(said, stage)| match cancel.check() {
            Err(e) if stage.is_some() => {
                stage.into_iter().for_each(|s| drop(remove(&s.clone)));
                Err(e)
            }
            _ => Ok((said, stage)),
        });
        let mut jobs = self.jobs.lock().unwrap();
        jobs.remove(name);
        let (said, stage) = done?;
        if stage.is_some() {
            jobs.insert(name.to_owned(), Job { cancel: Arc::default(), runs: false, since: Instant::now(), of: None, stage });
        }
        Ok(said)
    }

    /// A new folder for something that's on its way.
    pub(crate) fn room(&self) -> PathBuf {
        self.folder.join(".new").join(self.count.fetch_add(1, Ordering::Relaxed).to_string())
    }

    fn fetch(&self, url: &str, at: &At, cancel: &Cancel) -> Answer<(PathBuf, At)> {
        let clone = self.room();
        match git::fetch(url, at, &clone, cancel) {
            Ok(at) => Ok((clone, at)),
            Err(e) => {
                let _ = remove(&clone);
                Err(e)
            }
        }
    }

    /// Moves a clone to where the app's own are.
    fn settle(&self, stage: &Stage, id: &str) -> Answer<PathBuf> {
        let home = self.home(id, &stage.at);
        remove(&home)?;
        fs::create_dir_all(home.parent().expect("in a folder")).and_then(|()| fs::rename(&stage.clone, &home)).map_err(|e| format!("{}: {e}", home.display()))?;
        Ok(home)
    }
}

impl Core {
    fn offer(&self, clone: &Path, folder: &str) -> Answer<Offer> {
        let mut offer = self.offer_one(clone, folder)?;
        // What one of those brings in turn isn't asked for.
        offer.with = offer.found.brings.iter().map(|b| self.offer_one(clone, &Path::new(folder).join(&b.folder).to_string_lossy())).collect::<Answer<_>>()?;
        Ok(offer)
    }

    fn offer_one(&self, clone: &Path, folder: &str) -> Answer<Offer> {
        let dir = app_folder(clone, folder)?;
        let found = look(&dir)?;
        let app = App::load(&dir)?;
        let state = self.host().state_dir(&app.id);
        let left = || ["objects", "buckets", "queues", "jobs"].iter().any(|kind| fs::read_dir(state.join(kind)).is_ok_and(|mut d| d.next().is_some()));
        let known = || app.secrets().iter().any(|name| secrets::get(&app.id, name).is_ok_and(|v| v.is_some()));
        let data = self.registry.find(&app.id).is_err() && (left() || known());
        Ok(Offer { found, folder: folder.to_owned(), build: app.build_steps(&dir).iter().map(|s| plain(s)).collect(), reach: grown(None, (&app, &dir)), data, with: Vec::new() })
    }

    /// Gets a repository and says which apps are in it. This runs nothing of it.
    pub fn git_look(&self, job: &str, address: &str) -> Answer<Got> {
        let address = Address::parse(address)?;
        self.clones.work(job, |cancel, had| {
            had.into_iter().for_each(|s| drop(remove(&s.clone)));
            let refs = git::refs(&address.url, cancel)?;
            let (follows, folder) = refs.asked(&address)?;
            let (mut clone, mut at) = self.clones.fetch(&address.url, &refs.now(&follows)?, cancel)?;
            let mut waits = None;
            if app_folder(&clone, folder.as_deref().unwrap_or_default()).is_ok_and(|dir| is_ahead(&dir)) {
                let older = self.newest_for_this(&address.url, &refs, &follows, None, folder.as_deref(), cancel).and_then(|(older, newer)| {
                    Ok(older.map(|older| self.clones.fetch(&address.url, &older, cancel)).transpose()?.zip(newer))
                });
                // Without an older one that runs here, this one says what it needs.
                if !matches!(older, Ok(None)) {
                    let _ = remove(&clone);
                }
                if let Some(((its, older), newer)) = older? {
                    (clone, at, waits) = (its, older, Some(newer.say()));
                }
            }
            let mut stage = Stage { clone, address: address.url.clone(), follows, at, of: None, shown: Vec::new() };
            let mut got = || -> Answer<Got> {
                let folders = match &folder {
                    Some(folder) => vec![folder.clone()],
                    None => apps_in(&stage.clone, FILE).into_iter().map(|p| p.to_string_lossy().into_owned()).collect(),
                };
                let (mut apps, mut broken) = (Vec::new(), Vec::new());
                for folder in &folders {
                    if !app_folder(&stage.clone, folder)?.join(FILE).is_file() {
                        return Err(format!("There's no {FILE} in {folder}, in {}.", address.name()));
                    }
                    match self.offer(&stage.clone, folder) {
                        Ok(offer) => apps.push(offer),
                        Err(e) => broken.push(if folder.is_empty() { e } else { format!("{folder}: {e}") }),
                    }
                }
                stage.shown = apps.iter().flat_map(Offer::steps).collect();
                if apps.is_empty() {
                    return Err(if broken.is_empty() {
                        format!("There's no app for Cell in {}. It has no {FILE}, at its top or in a folder near it.", address.name())
                    } else {
                        format!("There's no app in {} that this Cell can use. {}", address.name(), broken.join("\n"))
                    });
                }
                Ok(Got { name: address.name().to_owned(), address: stage.address.clone(), at: stage.at.label(), follows: stage.follows.clone(), apps, broken, waits: waits.clone() })
            };
            match got() {
                Ok(got) => Ok((got, Some(stage))),
                Err(e) => {
                    let _ = remove(&stage.clone);
                    Err(e)
                }
            }
        })
    }

    /// Gets the programs that an app needs, runs its build steps, and then tries whether its workers can be bundled.
    fn make(&self, job: &str, clone: &Path, dir: &Path, shown: &[Step], cancel: &Cancel) -> Answer<()> {
        let app = App::load(dir)?;
        let tell = |line: &str| self.events.tell("git", json!({ "job": job, "line": line }));
        // First, since a build can write another app.json.
        get(&app, dir, shown, cancel, &|heard| self.events.tell("git", heard.event(job)))?;
        let steps = app.build_steps(dir);
        for step in &steps {
            tell(step);
            let done = Errand::new("sh", ["-c", step], dir, BUILD).run(cancel, &tell).map_err(|e| format!("{step}: {e}"))?;
            cancel.check()?;
            if !done.ok {
                return Err(format!("{step} didn't work, so {} isn't ready to run.\n\n{}", app.name, done.last.join("\n")));
            }
        }
        // The build may have written app.json.
        let app = App::load(dir)?;
        can(&app, dir)?;
        self.host().try_build(dir, within(&app, dir, clone).as_deref()).map_err(|e| format!("{} can't be built.\n\n{e}", app.name))?;
        // The version before it goes on while this takes its time.
        self.host().build_images(dir, within(&app, dir, clone).as_deref(), cancel, &tell)?;
        // From here on there's nothing that takes long, so nothing to cancel.
        cancel.check()
    }

    /// Adds an app from what a look got, and these of the extensions that come with it. `agreed` says that someone read
    /// what they run here.
    pub fn git_install(&self, job: &str, folder: &str, with: &[String], agreed: bool) -> Answer<Installed> {
        self.clones.work(job, |cancel, stage| {
            let stage = stage.filter(|s| s.of.is_none()).ok_or("That's gone by now. Look at the address again.")?;
            // Each has a clone of its own, so that each can be updated and removed without the others.
            let mut others = Vec::new();
            let all = (|| {
                for folder in with {
                    others.push(Stage { clone: self.clones.room(), address: stage.address.clone(), follows: stage.follows.clone(), at: stage.at.clone(), of: None, shown: stage.shown.clone() });
                    settings::copy(&stage.clone, &others[others.len() - 1].clone).map_err(|e| format!("{folder}: {e}"))?;
                }
                let id = self.install_one(job, &stage, folder, agreed, cancel)?;
                let (mut came, mut failed) = (Vec::new(), Vec::new());
                for (folder, stage) in with.iter().zip(&others) {
                    match self.install_one(job, stage, folder, agreed, cancel) {
                        Ok(id) => came.push(id),
                        Err(e) => failed.push(format!("{}: {e}", plain(folder))),
                    }
                }
                Ok(Installed { id, with: came, failed })
            })();
            others.iter().chain([&stage]).for_each(|s| drop(remove(&s.clone)));
            self.events.tell("apps", ());
            all.map(|done| (done, None))
        })
    }

    /// Puts one app of a clone in the list, and the clone where it stays.
    fn install_one(&self, job: &str, stage: &Stage, folder: &str, agreed: bool, cancel: &Cancel) -> Answer<String> {
        let dir = app_folder(&stage.clone, folder)?;
        let app = App::load(&dir)?;
        if (within(&app, &dir, &stage.clone).is_none() || app.has_containers()) && !agreed {
            return Err(format!("{} runs programs on this computer, so someone has to agree first.", app.name));
        }
        self.registry.vacant(&app.id, &app.name)?;
        let _hold = self.clones.hold(format!("app {}", app.id), "That app is being installed already.")?;
        let home = self.clones.settle(stage, &app.id)?;
        let added = (|| {
            let dir = app_folder(&home, folder)?;
            self.make(job, &home, &dir, &stage.shown, cancel)?;
            let origin = Origin {
                address: stage.address.clone(),
                folder: Some(folder.to_owned()).filter(|f| !f.is_empty()),
                follows: stage.follows.clone(),
                at: stage.at.clone(),
                newer: None, waits: None, checked: Some(now()), problem: None, before: None,
                made: changed(&home, &stage.at.commit).unwrap_or_default(), others: Map::new(),
            };
            self.registry.add(&dir, Some(origin))
        })();
        if added.is_err() {
            self.spare(&app);
            let _ = remove(&home);
            let _ = fs::remove_dir(self.clones.folder.join(&app.id));
        }
        added
    }

    fn origin(&self, id: &str) -> Answer<(Entry, Origin)> {
        let entry = self.registry.find(id)?;
        let origin = entry.git.clone().ok_or_else(|| format!("{} didn't come from Git", entry.name))?;
        Ok((entry, origin))
    }

    /// Gets the newest version of an app, and says what it would change. Nothing if there is none.
    pub fn git_look_update(&self, job: &str, id: &str) -> Answer<Option<Change>> {
        let (entry, origin) = self.origin(id)?;
        self.clones.work(job, |cancel, had| {
            had.into_iter().for_each(|s| drop(remove(&s.clone)));
            let found = self.newer(&origin, cancel)?;
            self.saw(id, &origin.at, Ok(found.clone()));
            let Some(newer) = found.0 else { return Ok((None, None)) };
            let (clone, at) = self.clones.fetch(&origin.address, &newer, cancel)?;
            let mut stage = Stage { clone, address: origin.address.clone(), follows: origin.follows.clone(), at, of: Some(id.to_owned()), shown: Vec::new() };
            match self.change(&entry, &origin, &stage) {
                Ok(change) => {
                    stage.shown = change.app.steps();
                    Ok((Some(change), Some(stage)))
                }
                Err(e) => {
                    let _ = remove(&stage.clone);
                    Err(e)
                }
            }
        })
    }

    /// What someone changed in an app's clone, as far as that can be told.
    fn own_work(&self, id: &str, origin: &Origin) -> Vec<String> {
        match changed(&self.clones.home(id, &origin.at), &origin.at.commit) {
            Ok(all) => all.into_iter().filter(|f| !origin.made.contains(f)).map(|f| plain(&f)).collect(),
            Err(_) => vec!["something, perhaps: Git can't read this copy any more".into()],
        }
    }

    fn change(&self, entry: &Entry, origin: &Origin, stage: &Stage) -> Answer<Change> {
        let folder = origin.folder.as_deref().unwrap_or_default();
        let app = self.offer(&stage.clone, folder).map_err(|e| format!("{} can't be used: {e}", stage.at.label()))?;
        if app.found.id != entry.id {
            return Err(format!("In {} the app's id is {}, and it was {}. The id names its data, so this is another app. Install it on its own.", stage.at.label(), app.found.id, entry.id));
        }
        let new_dir = app_folder(&stage.clone, folder)?;
        let new = App::load(&new_dir)?;
        // One that can't be read had nothing, as far as anyone knows.
        let old = App::load(&entry.dir).ok();
        let state = self.host().state_dir(&entry.id);
        let names = kept_as(&new);
        let has_data = |at: &Path| fs::read_dir(state.join(at)).is_ok_and(|mut d| d.next().is_some());
        self.host().check_classes(&new)?;
        let gone: Vec<_> = self.host().classes(&new)?.into_iter().filter(|c| c.objects > 0).collect();
        let say = |c: &Class| format!("{} ({} {}, {})", plain(&c.name), c.objects, if c.objects == 1 { "object" } else { "objects" }, programs::size(c.bytes));
        let (deletes, classes) = gone.iter().filter(|c| c.now == Now::Deleted).map(|c| (say(c), c.name.clone())).unzip();
        let left = gone.iter().filter(|c| c.now == Now::Left).map(say);
        let lost = left.chain(old.iter().flat_map(kept_as).filter(|k| !names.contains(k) && has_data(&k.0)).map(|(_, name)| name)).collect();
        let grown = match &old {
            Some(old) => grown(Some((old, &entry.dir)), (&new, &new_dir)).into_iter().chain(self.more_outside(&entry.id, old, &new)).collect(),
            None => vec![format!("The {FILE} here can't be read, so what's new in it isn't known")],
        };
        Ok(Change { from: origin.at.label(), to: stage.at.label(), app, grown, lost, deletes, classes, changed: self.own_work(&entry.id, origin) })
    }

    /// Puts a new version in the place of the one that's here. It's made ready while the old one runs. The old one
    /// comes back, with its data as it was, when the new one doesn't start.
    pub fn git_update(&self, job: &str, id: &str, agreed: bool) -> Answer<()> {
        let done = self.clones.work(job, |cancel, stage| {
            let stage = stage.filter(|s| s.of.as_deref() == Some(id)).ok_or("That's gone by now. Look for the update again.")?;
            let done = self.update(job, id, &stage, agreed, cancel);
            let _ = remove(&stage.clone);
            done.map(|()| ((), None))
        });
        self.events.tell("apps", ());
        done
    }

    fn update(&self, job: &str, id: &str, stage: &Stage, agreed: bool, cancel: &Cancel) -> Answer<()> {
        let _hold = self.clones.hold(format!("app {id}"), "This app is being updated already.")?;
        let (entry, origin) = self.origin(id)?;
        let change = self.change(&entry, &origin, stage)?;
        if !agreed && !(change.grown.is_empty() && change.lost.is_empty() && change.deletes.is_empty() && change.changed.is_empty()) {
            return Err(format!("{} changes what {} can do here, so someone has to agree first.", change.to, entry.name));
        }
        if origin.at.commit == stage.at.commit {
            return self.registry.edit(id, |e| if let Some(g) = &mut e.git { (g.at, g.newer) = (stage.at.clone(), None) });
        }
        let (was, copies) = (origin.before.clone(), Copies::of(&self.store.storage(), id));
        let old_home = self.clones.home(id, &origin.at);
        // Back to the one before, which is here still, past one that never started.
        if let Some(was) = was.as_ref().filter(|b| b.at.commit == stage.at.commit) {
            let _start = self.clones.hold(format!("start {id}"), "It's starting. Try again in a moment.")?;
            if copies.whole.exists() {
                copies.put_back(&self.host(), id)?;
            }
            self.registry.edit(id, |e| {
                e.dir.clone_from(&was.dir);
                if let Some(g) = &mut e.git {
                    (g.at, g.newer, g.problem, g.before) = (stage.at.clone(), None, None, None);
                }
            })?;
            clear(&old_home);
            return Ok(());
        }
        let home = self.clones.settle(stage, id)?;
        let made = app_folder(&home, origin.folder.as_deref().unwrap_or_default()).and_then(|dir| self.make(job, &home, &dir, &stage.shown, cancel).map(|()| dir));
        // Only now that the new one is ready, it waits for what the old one is in the middle of.
        let ready = made.and_then(|dir| {
            let still = self.settle(std::slice::from_ref(&entry), StopsFor::Update)?;
            self.back_up_first(job, id, &copies, cancel).map(|()| (dir, still))
        });
        let (dir, _still) = match ready {
            Ok(ready) => ready,
            Err(e) => {
                app_folder(&home, origin.folder.as_deref().unwrap_or_default()).and_then(|dir| App::load(&dir)).iter().for_each(|new| self.spare(new));
                clear(&home);
                return Err(e);
            }
        };
        let up = self.is_up(id) || self.comes_back(id);
        let showed = !up || self.host().shows(id);
        let name = App::load(&dir).ok().map(|a| a.name);
        let old = was.clone().unwrap_or(Before { dir: entry.dir.clone(), at: origin.at.clone(), showed, made: origin.made.clone(), deletes: Vec::new() });
        let old = Before { deletes: change.classes, ..old };
        let made = changed(&home, &stage.at.commit).unwrap_or_default();
        let listed = (if was.is_none() { copies.drop() } else { Ok(()) }).and_then(|()| {
            self.registry.edit(id, |e| {
                e.dir.clone_from(&dir);
                if let Some(name) = name.clone() {
                    e.named(name);
                }
                if let Some(g) = &mut e.git {
                    (g.at, g.newer, g.problem, g.before, g.made) = (stage.at.clone(), None, None, Some(old.clone()), made.clone());
                }
            })
        });
        if let Err(e) = listed {
            clear(&home);
            return Err(e);
        }
        if was.is_some() {
            clear(&old_home);
        }
        // The list says what comes next, so if Cell ends between these two, the new one is tried when it's back.
        if up {
            self.host().stop(id);
            return self.run(&self.registry.find(id)?);
        }
        Ok(())
    }

    /// Cell's own copy of the data goes once a new version has started. This one is for later, where there's a place for
    /// backups.
    fn back_up_first(&self, job: &str, id: &str, copies: &Copies, cancel: &Cancel) -> Answer<()> {
        if self.store.get().backup.to.is_some() && !copies.whole.exists() {
            let tell = |line: String| self.events.tell("git", json!({ "job": job, "line": line }));
            tell("Making a backup first".into());
            if let Err(e) = self.back_up(id, Why::Update) {
                tell(format!("There's no backup from before this update. {e}"));
            }
        }
        cancel.check()
    }

    /// Keeps updates away from an app while its data is replaced.
    pub(crate) fn hold_still(&self, id: &str) -> Answer<impl Drop + '_> {
        let entry = self.registry.find(id)?;
        let hold = self.clones.hold(format!("app {id}"), &format!("{} is being updated. Try again when that's done.", entry.name))?;
        if Copies::of(&self.store.storage(), id).whole.exists() {
            return Err(format!("{} was stopped while a new version of it was being tried. Start it first.", entry.name));
        }
        Ok(hold)
    }

    /// How to start an app from Git.
    pub(crate) fn start_of(&self, entry: &Entry) -> Start {
        let usual = Start { dir: entry.dir.clone(), silent: entry.silent.clone(), moved: entry.moved.clone(), ..Start::default() };
        let Some(git) = &entry.git else { return usual };
        let clone = self.clones.home(&entry.id, &git.at);
        let within = App::load(&entry.dir).ok().and_then(|app| within(&app, &entry.dir, &clone));
        Start { within, proves: git.before.as_ref().is_some_and(|b| b.showed), ..usual }
    }

    /// Starts a version for the first time, with a copy of the data as it was before.
    pub(crate) fn try_out(&self, entry: &Entry, before: &Before) -> Answer<()> {
        let id = &entry.id;
        let _hold = self.clones.hold(format!("start {id}"), "It's starting already.")?;
        let host = self.host();
        let (state, copies) = (host.state_dir(id), Copies::of(&self.store.storage(), id));
        if copies.whole.exists() {
            // Someone stopped it, or Cell ended, while it was being tried.
            copies.put_back(&host, id)?;
        }
        let had = state.exists();
        let copied = if had { copies.take(&host, id).map_err(|e| format!("Its data can't be copied, which comes first. {e}")) } else { Ok(()) };
        let went = copied.clone().and_then(|()| host.start_as(&self.start_of(entry)).map(drop));
        let (now, label) = entry.git.as_ref().map(|g| (Some(g.at.clone()), g.at.label())).unwrap_or_default();
        match went {
            Ok(()) => {
                // If this fails, the copy is a stale one from the next line on, and nobody looks at it again.
                if let Err(e) = copies.drop() {
                    eprintln!("{e}");
                }
                let old = App::load(&before.dir);
                self.registry.edit(id, |e| if let Some(g) = &mut e.git { g.before = None })?;
                // Nothing goes back to the old version from here on.
                for name in &before.deletes {
                    if let Err(e) = self.delete_gone(entry, name) {
                        eprintln!("{}: {e}", entry.name);
                    }
                }
                old.iter().for_each(|old| self.spare(old));
                if now.is_none_or(|at| at.commit != before.at.commit) {
                    clear(&self.clones.home(id, &before.at));
                }
                Ok(())
            }
            // It's tried again the next time that someone starts it.
            Err(e) if e == STOPPED => Err(e),
            Err(e) => {
                match (had, copied.is_ok()) {
                    (true, true) => copies.put_back(&host, id)?,
                    // It had no data before this.
                    (false, _) => remove(&state)?,
                    // Nothing has touched it.
                    (true, false) => copies.tidy(),
                }
                let new = App::load(&entry.dir);
                let problem = format!("{label} didn't start, so {} is back, with the data as it was.\n\n{e}", before.at.label());
                self.registry.edit(id, |x| {
                    x.dir.clone_from(&before.dir);
                    if let Some(g) = &mut x.git {
                        (g.at, g.newer, g.problem, g.before, g.made) = (before.at.clone(), now.clone(), Some(problem.clone()), None, before.made.clone());
                    }
                })?;
                new.iter().for_each(|new| self.spare(new));
                if let Some(at) = now.filter(|at| at.commit != before.at.commit) {
                    clear(&self.clones.home(id, &at));
                }
                let back = self.registry.find(id)?;
                host.start_as(&self.start_of(&back)).map_err(|e| format!("{problem}\n\nAnd {} didn't start either: {e}", before.at.label()))?;
                self.registry.set_on(id, true)?;
                Err(problem)
            }
        }
    }

    /// Deletes what a class stored, if app.json still says that it's gone.
    fn delete_gone(&self, entry: &Entry, name: &str) -> Answer<()> {
        let (host, app) = (self.host(), App::load(&entry.dir)?);
        if host.classes(&app)?.iter().any(|c| c.name == name && c.now == Now::Deleted) { host.delete_class(&app, name) } else { Ok(()) }
    }

    /// Takes an app out of the list. Its data stays, and so does its folder, unless that's a clone of Cell's own.
    /// With `volumes`, what its containers kept is deleted too.
    pub fn forget(self: &Arc<Self>, id: &str, volumes: bool) -> Answer<()> {
        let entry = self.registry.find(id)?;
        let busy = format!("{} is being updated. Try again when that's done.", entry.name);
        let _holds = (self.clones.hold(format!("app {id}"), &busy)?, self.clones.hold(format!("start {id}"), &busy)?);
        let _ready = self.settle(std::slice::from_ref(&entry), StopsFor::Remove)?;
        self.forget_outside(id)?;
        self.host().stop(id);
        if App::load(&entry.dir).is_ok_and(|a| a.has_containers()) {
            self.host().delete_images(id);
        }
        // None of them may stay up with nobody to stop it.
        self.host().stop_kept(id)?;
        if volumes {
            self.host().delete_volumes(id)?;
        }
        let copies = Copies::of(&self.store.storage(), id);
        if copies.whole.exists() && entry.git.as_ref().is_some_and(|g| g.before.is_some()) {
            // A new version was stopped while it was being tried. What stays is the data from before.
            copies.put_back(&self.host(), id)?;
        } else {
            copies.drop()?;
        }
        let app = App::load(&entry.dir);
        self.registry.change(|all| {
            all.retain(|e| e.id != id);
            Ok(())
        })?;
        app.iter().for_each(|app| self.spare(app));
        if let Err(e) = programs::folder().and_then(|folder| programs::note(&folder, id, None)) {
            eprintln!("{e}");
        }
        self.drop_icon(id);
        if entry.git.is_some() { remove(&self.clones.folder.join(id)) } else { Ok(()) }
    }

    /// What someone changed in an app's clone.
    pub fn git_changed(&self, id: &str) -> Answer<Vec<String>> {
        let (_, origin) = self.origin(id)?;
        Ok(self.own_work(id, &origin))
    }

    /// Notes how a look for a new version went.
    /// What there is for an app that came from there: the next version, and one that waits for a newer Cell.
    fn newer(&self, origin: &Origin, cancel: &Cancel) -> Answer<(Option<At>, Option<Waits>)> {
        let refs = git::refs(&origin.address, cancel)?;
        self.newest_for_this(&origin.address, &refs, &origin.follows, Some(&origin.at), origin.folder.as_deref(), cancel)
    }

    fn saw(&self, id: &str, had: &At, found: Answer<(Option<At>, Option<Waits>)>) {
        let _ = self.registry.edit(id, |e| {
            // It may have been updated meanwhile.
            let Some(g) = e.git.as_mut().filter(|g| g.at == *had) else { return };
            match &found {
                Ok((newer, waits)) => (g.newer, g.waits, g.checked, g.problem) = (newer.clone(), waits.clone(), Some(now()), None),
                Err(e) => g.problem = Some(format!("The last look for a new version didn't work. {e}")),
            }
        });
    }

    /// Looks for new versions of one app, or of all, and notes what it finds.
    pub fn git_check(&self, id: Option<&str>) {
        let some: Vec<_> = self.registry.all().into_iter().filter(|e| id.is_none_or(|id| e.id == id)).collect();
        self.check(&some);
    }

    fn check(&self, entries: &[Entry]) {
        thread::scope(|scope| {
            for (entry, origin) in entries.iter().filter_map(|e| Some((e, e.git.as_ref()?))) {
                self.clones.tried.lock().unwrap().insert(entry.id.clone(), Instant::now());
                scope.spawn(move || self.saw(&entry.id, &origin.at, self.newer(origin, &Cancel::default())));
            }
        });
        self.events.tell("apps", ());
    }

    /// Looks for new versions of those apps that it's been a day for, if the settings allow it.
    pub(crate) fn check_daily(&self) {
        if !self.store.get().updates {
            return;
        }
        let day = i64::try_from(DAY.as_millis()).unwrap_or(i64::MAX);
        let due: Vec<_> = {
            let tried = self.clones.tried.lock().unwrap();
            let waited = |e: &Entry| tried.get(&e.id).is_none_or(|t| t.elapsed() > HOUR);
            self.registry.all().into_iter().filter(|e| waited(e) && e.git.as_ref().is_some_and(|g| g.follows_on() && (g.checked.is_none_or(|c| now() - c > day) || g.waits.as_ref().is_some_and(|w| !w.still())))).collect()
        };
        if !due.is_empty() {
            self.check(&due);
        }
    }
}

impl Origin {
    /// Whether there can be anything newer for it.
    fn follows_on(&self) -> bool {
        !matches!(self.follows, Follows::Tag(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(more: &str) -> App {
        App::parse(&format!(r#"{{"id":"a.b","name":"A","compatibilityDate":"2026-12-01"{more}}}"#)).unwrap()
    }

    #[test]
    fn only_what_is_new_needs_a_yes() {
        let here = Path::new("/nowhere");
        let old = app(r#","build":["npm ci"],"workers":{"web":{"main":"a.js","network":"none","objects":{"Room":{}},"bindings":{"K":{"secret":"KEY"}}}}"#);
        let new = app(r#","build":["npm ci","make"],"access":"local","public":["/files/"],"frames":["a.example"],"services":{"v":{"command":["./v","x"]}},"workers":{"web":{"main":"a.js","objects":{"Space":{}},"bindings":{"K":{"secret":"KEY"},"L":{"loader":true},"T":{"secret":"TOKEN"}}}}"#);
        let said = grown(Some((&old, here)), (&new, here));
        for (one, expected) in said.iter().zip(["ready: make", "It runs ./v x", "code that isn't in its repository", "the public internet", "Anything on this computer", "ask for what's in /files/", "pages of a.example", "secrets: TOKEN"]) {
            assert!(one.contains(expected), "{one}");
        }
        assert_eq!(said.len(), 8);
        assert!(grown(Some((&new, here)), (&old, here)).is_empty() && grown(Some((&old, here)), (&old, here)).is_empty());
        assert_eq!(grown(None, (&old, here)).len(), 2);

        let boxes = |more: &str| app(&format!(r#","workers":{{"web":{{"main":"a.js","objects":{{"Room":{{"container":{{"image":{{"dockerfile":"Dockerfile"}}{more}}}}}}}}}}}"#));
        let (plain, mounts) = (boxes(""), boxes(r#","fuse":true"#));
        fn asks(old: &App, new: &App) -> Vec<String> {
            grown(Some((old, Path::new("/nowhere"))), (new, Path::new("/nowhere")))
        }
        assert!(asks(&old, &plain).iter().any(|s| s.contains("Linux containers")) && !asks(&old, &plain).iter().any(|s| s.contains("FUSE")));

        let with = |services: &str| app(&format!(r#","workers":{{"web":{{"main":"a.js","network":"none"}}}},"services":{{{services}}}"#));
        let db = |more: &str| with(&format!(r#""db":{{"container":{{"image":"postgres:17"{more}}}}}"#));
        let (bare, newer) = (db(r#","network":"none""#), with(r#""db":{"container":{"image":"postgres:18@sha256:0a","network":"none"}}"#));
        assert_eq!(asks(&with(""), &bare), ["It runs the container db from the image postgres:17, it reaches nothing outside of the app"]);
        assert!(asks(&bare, &newer).is_empty() && asks(&db(r#","keep":true"#), &bare).is_empty());
        for more in [r#","network":"public""#, r#","network":"none","keep":true"#, r#","network":"none","ports":{"5432":5432}"#, r#","network":"none","volumes":{"data":"/data"}"#] {
            assert_eq!(asks(&bare, &db(more)).len(), 1, "{more}");
        }
        assert_eq!(asks(&bare, &with(r#""db":{"container":{"image":"another:17","network":"none"}}"#)).len(), 1);
        assert!(asks(&plain, &mounts).len() == 1 && asks(&plain, &mounts)[0].contains("FUSE") && asks(&mounts, &plain).is_empty());
    }

    #[test]
    fn a_folder_that_it_asks_for_shows() {
        let here = Path::new("/nowhere");
        let of = |folders: &str| app(&format!(r#","workers":{{"web":{{"main":"a.js","network":"none"}}}},"folders":{{{folders}}}"#));
        let (none, reads, writes) = (of(""), of(r#""photos":{"about":"The pictures"}"#), of(r#""photos":{"about":"The pictures","write":true}"#));
        let said = |old, new| grown(old, (new, here)).join("|");
        assert_eq!(said(None, &reads), "It asks for a folder of yours, to read: photos, \"The pictures\". It has none until you choose one");
        assert!(said(Some((&none, here)), &writes).contains("to read and to change"));
        assert!(said(Some((&reads, here)), &writes).contains("asks to change and delete what's in the folder for photos"));
        assert!(said(Some((&writes, here)), &reads).is_empty() && said(Some((&reads, here)), &reads).is_empty());
    }

    #[test]
    fn a_link_in_a_repository_does_not_lead_out_of_it() {
        let temp = std::env::temp_dir().join(format!("wdt-clones-{}", std::process::id()));
        fs::create_dir_all(temp.join("clone/app")).unwrap();
        fs::create_dir_all(temp.join("mine")).unwrap();
        std::os::unix::fs::symlink(temp.join("mine"), temp.join("clone/out")).unwrap();
        let clone = temp.join("clone").canonicalize().unwrap();
        assert_eq!(app_folder(&clone, ""), Ok(clone.clone()));
        assert_eq!(app_folder(&clone, "app"), Ok(clone.join("app")));
        for bad in ["out", "../mine", "/etc", "gone"] {
            assert!(app_folder(&clone, bad).is_err(), "{bad}");
        }
        fs::remove_dir_all(temp).unwrap();
    }
}

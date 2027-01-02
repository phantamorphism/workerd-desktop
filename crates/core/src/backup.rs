//! Keeps copies of every app's data in another place, and puts an app's data back from one. An app needs to do
//! nothing for it, and goes on while it's copied.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::Duration;

use cell_backup::{About, At, Bucket, Copies, Copy, Folder, Keys, Manifest, Place, Saved, Seen, Taken, Why, Work, count_on, surplus, take};
use cell_host::{App, Host, StopsFor, Tools, secrets};
use serde::{Deserialize, Serialize};

use crate::apps::Entry;
use crate::{Answer, Core, replace};

const MINUTE: i64 = 60_000;
/// How often to look whether it's time for a copy.
const LOOK: Duration = Duration::from_secs(20);
/// In the folder with every app's data, for what's read on its way to the place. An app's id has no dot at its start.
const STAGE: &str = ".backup";

/// What the keys of the bucket are kept under, with the apps' secrets. No app can have this id.
const KEYS: (&str, &str, &str) = ("(backup)", "access-key-id", "secret-access-key");

/// Where copies go.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum To {
    /// A folder, on this disk or another one.
    Folder(PathBuf),
    /// A bucket on S3, R2 or a server that speaks S3. Its keys are with the secrets.
    Bucket {
        endpoint: String,
        region: String,
        bucket: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        prefix: String,
    },
}

/// The keys of a bucket, as someone gives them.
#[derive(Deserialize)]
pub struct Given {
    id: String,
    secret: String,
}

impl To {
    fn bucket(&self, keys: &Keys) -> Answer<Option<Bucket>> {
        let Self::Bucket { endpoint, region, bucket, prefix } = self else { return Ok(None) };
        let at = At { endpoint: endpoint.clone(), region: region.clone(), bucket: bucket.clone(), prefix: prefix.clone() };
        Bucket::new(at, keys.clone()).map(Some)
    }
}

/// What the settings say about it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Backup {
    /// Nothing means that no copies are made.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<To>,
    /// How many minutes there are from one copy to the next.
    pub every: u32,
    /// For how many days copies are kept.
    pub days: u32,
    /// The apps that are left out.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub without: BTreeSet<String>,
}

impl Default for Backup {
    fn default() -> Self {
        Self { to: None, every: 60, days: 30, without: BTreeSet::new() }
    }
}

impl Backup {
    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }
}

/// How an app's copies went, kept in a file so that it's known after a start.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Went {
    /// When the last copy was made, or nothing had changed since. In milliseconds since 1970, as is the next.
    good: Option<i64>,
    tried: i64,
    /// Why the last try failed, and how many in a row did.
    #[serde(skip_serializing_if = "Option::is_none")]
    failed: Option<String>,
    fails: u32,
}

impl Went {
    /// When to try next. After a failure that's sooner, and then less and less often.
    fn next(&self, every: u32, now: i64) -> i64 {
        let every = i64::from(every) * MINUTE;
        // The clock was ahead then.
        if self.tried > now {
            return now;
        }
        self.tried + if self.fails == 0 { every } else { every.min(MINUTE << (self.fails - 1).min(10)) }
    }
}

/// An app's copies, for whoever shows them.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    #[serde(flatten)]
    went: Went,
    /// Whether this app is left out.
    without: bool,
    /// How many bytes are done of how many, while one is made or put back.
    busy: Option<(u64, u64)>,
    copies: Vec<Listed>,
}

#[derive(Serialize)]
struct Listed {
    #[serde(flatten)]
    copy: Copy,
    /// Whether this Cell made it.
    own: bool,
}

/// What came of a copy.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Made {
    /// Nothing for an app that has no data.
    copy: Option<Copy>,
    /// Whether it's the one from before, since nothing changed.
    same: bool,
    /// How many bytes went to the place.
    sent: u64,
    /// For how many milliseconds the app was held still.
    held: u64,
    left_out: Vec<String>,
}

/// What came of putting one back.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Restored {
    /// The copy of what was there before, if there was anything.
    before: Option<Copy>,
    /// Why that isn't at the place yet, if so, and the folder that has it meanwhile.
    aside: Option<(String, PathBuf)>,
    /// The secrets that the app needs and that aren't set here.
    secrets: Vec<String>,
    /// Why the app didn't start again, if it ran before and didn't.
    stopped: Option<String>,
}

/// What goes on with one app.
#[derive(Default)]
struct Turn {
    /// Only one at a time makes copies, puts one back or takes some away.
    lock: Mutex<()>,
    work: Mutex<Option<Arc<Work>>>,
}

pub struct Backups {
    folder: PathBuf,
    /// What this Cell's copies are under, next to those of others.
    by: String,
    turns: Mutex<HashMap<String, Arc<Turn>>>,
    /// The keys of the bucket, once they've been read. A Mac may ask its user each time.
    keys: Mutex<Option<Keys>>,
    /// Whoever moves all data at once has this alone.
    moving: RwLock<()>,
    busy: AtomicUsize,
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Tells this computer from others, if it has anything that does.
fn computer() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let (mut id, wait) = ([0u8; 16], libc::timespec { tv_sec: 5, tv_nsec: 0 });
        // SAFETY: both are as long as the system says.
        let done = unsafe { libc::gethostuuid(id.as_mut_ptr(), &raw const wait) } == 0;
        done.then(|| id.iter().map(|b| format!("{b:02x}")).collect())
    }
    #[cfg(not(target_os = "macos"))]
    fs::read_to_string("/etc/machine-id").ok().map(|id| id.trim().to_owned()).filter(|id| !id.is_empty())
}

/// A name for this Cell that people recognize and that no other one has. One that came along with its data to
/// another computer or folder gets a new one, since the Cell that it's from may still be there.
fn named(folder: &Path, name: Option<&str>) -> Answer<String> {
    let file = folder.join("name");
    // Inside a container the folder is always the same, and the computer may be as well. Its data has the name.
    let here = computer().map_or("-".into(), |id| format!("{:016x}", crate::login::fnv(&format!("{id} {}", folder.display()))));
    if let Ok(text) = fs::read_to_string(&file)
        && let Some((by, home)) = text.trim().split_once('\n')
        && (home == here || here == "-")
    {
        return Ok(by.to_owned());
    }
    let mut host = [0u8; 256];
    // SAFETY: the length is that of the buffer.
    unsafe { libc::gethostname(host.as_mut_ptr().cast(), host.len() - 1) };
    let host = String::from_utf8_lossy(&host).split(['\0', '.']).next().unwrap_or_default().to_owned();
    let text: String = name.unwrap_or(&host).to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).take(40).collect();
    let text = text.trim_matches('-');
    let by = format!("{}-{}", if text.is_empty() { "cell" } else { text }, &cell_host::random_hex()?[..8]);
    fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    replace(&file, format!("{by}\n{here}\n").as_bytes())?;
    Ok(by)
}

/// The version of workerd that runs apps here.
fn workerd() -> Answer<String> {
    let program = Tools::from_env().workerd;
    let said = std::process::Command::new(&program).arg("--version").output().map_err(|e| format!("{}: {e}", program.display()))?;
    let said = String::from_utf8_lossy(&said.stdout);
    said.split_whitespace().nth(1).map(str::to_owned).ok_or_else(|| format!("{} doesn't say its version", program.display()))
}

/// Keeps the core from ending because nobody uses it.
struct Occupied<'a>(&'a AtomicUsize);

impl Drop for Occupied<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Marks an app as busy for as long as it lives.
struct Busy<'a> {
    _occupied: Occupied<'a>,
    turn: &'a Turn,
    work: Arc<Work>,
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        *self.turn.work.lock().unwrap() = None;
    }
}

impl Backups {
    pub fn new(data: &Path, name: Option<&str>) -> Answer<Self> {
        let folder = data.join("backup");
        Ok(Self { by: named(&folder, name)?, folder, turns: Mutex::default(), keys: Mutex::default(), moving: RwLock::default(), busy: AtomicUsize::new(0) })
    }

    pub fn busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst) > 0
    }

    fn turn(&self, id: &str) -> Arc<Turn> {
        self.turns.lock().unwrap().entry(id.to_owned()).or_default().clone()
    }

    fn work<'a>(&'a self, turn: &'a Turn) -> Busy<'a> {
        let work = Arc::new(Work::default());
        *turn.work.lock().unwrap() = Some(work.clone());
        Busy { _occupied: self.occupied(), turn, work }
    }

    /// Whether a copy of this app is being made or put back right now.
    pub fn works_on(&self, id: &str) -> bool {
        self.turn(id).work.lock().unwrap().is_some()
    }

    fn occupied(&self) -> Occupied<'_> {
        self.busy.fetch_add(1, Ordering::SeqCst);
        Occupied(&self.busy)
    }

    /// Ends what's going on with an app, or with all of them. What was sent so far is used the next time.
    pub fn stop(&self, id: Option<&str>) {
        let turns: Vec<_> = self.turns.lock().unwrap().iter().filter(|(app, _)| id.is_none_or(|id| *app == id)).map(|(_, t)| t.clone()).collect();
        for turn in turns {
            if let Some(work) = &*turn.work.lock().unwrap() {
                work.stop();
            }
        }
    }

    fn file(&self, id: &str, what: &str) -> PathBuf {
        self.folder.join(id).join(what)
    }

    fn keep(&self, id: &str, what: &str, it: &impl Serialize) -> Answer<()> {
        let file = self.file(id, what);
        let folder = file.parent().expect("it's in the app's folder");
        fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        replace(&file, &serde_json::to_vec(it).map_err(|e| e.to_string())?)
    }

    fn kept<T: Default + for<'a> Deserialize<'a>>(&self, id: &str, what: &str) -> T {
        fs::read(self.file(id, what)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn keys(&self) -> Answer<Keys> {
        let mut keys = self.keys.lock().unwrap();
        if let Some(keys) = &*keys {
            return Ok(keys.clone());
        }
        let (app, id, secret) = KEYS;
        let (Some(id), Some(secret)) = (secrets::get(app, id)?, secrets::get(app, secret)?) else {
            return Err("the bucket's access key isn't set. In a script, AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY give it".into());
        };
        Ok(keys.insert(Keys { id, secret }).clone())
    }

    fn open(&self, to: &To) -> Answer<Arc<dyn Place>> {
        match to {
            To::Folder(dir) => Ok(Arc::new(Folder::open(dir)?)),
            To::Bucket { .. } => Ok(Arc::new(to.bucket(&self.keys()?)?.expect("it's one"))),
        }
    }

    /// Takes a place into use, or says why that can't be. Keys are only kept once they've worked.
    fn begin(&self, to: &To, given: Option<Given>, storage: &Path) -> Answer<()> {
        match to {
            To::Folder(dir) => {
                let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
                if real(dir).starts_with(real(storage)) {
                    return Err("that's the folder with the apps' data itself. Choose one outside it".into());
                }
                Folder::begin(dir).map(drop)
            }
            To::Bucket { .. } => {
                let keys = given.as_ref().map_or_else(|| self.keys(), |g| Ok(Keys { id: g.id.trim().to_owned(), secret: g.secret.trim().to_owned() }))?;
                to.bucket(&keys)?.expect("it's one").try_out()?;
                if given.is_some() {
                    let (app, id, secret) = KEYS;
                    secrets::set(app, id, &keys.id)?;
                    secrets::set(app, secret, &keys.secret)?;
                    *self.keys.lock().unwrap() = Some(keys);
                }
                Ok(())
            }
        }
    }

    fn copies(&self, to: &To, id: &str) -> Answer<Copies> {
        Ok(Copies::new(self.open(to)?, id, &self.by, self.file(id, "copies")))
    }

    /// Takes away what a core that was killed left in the folder with every app's data.
    pub fn sweep(storage: &Path) {
        let _ = fs::remove_dir_all(storage.join(STAGE));
    }

    /// Runs `f` with every app's copies left alone.
    pub fn while_still<T>(&self, f: impl FnOnce() -> T) -> T {
        self.stop(None);
        let _moving = self.moving.write().unwrap();
        f()
    }
}

impl Core {
    fn backup(&self) -> Backup {
        self.store.get().backup
    }

    fn place(&self) -> Answer<To> {
        self.backup().to.ok_or_else(|| "choose where backups go first".into())
    }

    fn about(&self, entry: &Entry) -> Answer<About> {
        // One whose app.json is broken still has its data.
        let app = App::load(&entry.dir).ok();
        Ok(About {
            app: entry.id.clone(),
            name: entry.name.clone(),
            version: app.as_ref().and_then(|a| a.version.clone()),
            workerd: workerd()?,
            secrets: app.map(|a| a.secrets()).unwrap_or_default(),
        })
    }

    /// Takes an app's data as it is now, which holds the app still for a moment if it runs.
    fn take(host: &Host, id: &str, seen: &Seen, work: &Work) -> Answer<Option<Taken>> {
        let data = host.state_dir(id);
        let stage = data.with_file_name(STAGE).join(id);
        let mut tries = 0;
        loop {
            // It may stop or fall over just then. Once it's up or down again, there's another chance.
            let moved = std::cell::Cell::new(false);
            let note = |e| { moved.set(true); e };
            let taken = take(&data, &stage, seen, work, || host.hold(id).map_err(note), |held| held.release().map_err(note));
            tries += 1;
            if taken.is_ok() || !moved.get() || tries == 3 {
                return taken;
            }
            thread::sleep(Duration::from_millis(500));
        }
    }

    /// Copies an app's data to the place, if there's anything new.
    pub(crate) fn back_up(&self, id: &str, why: Why) -> Answer<Made> {
        let entry = self.registry.find(id)?;
        let backups = &self.backups;
        let _still = backups.moving.read().unwrap();
        let turn = backups.turn(id);
        let _turn = turn.lock.lock().unwrap();
        let busy = backups.work(&turn);
        self.events.tell("backup", id);
        let made = self.back_up_now(&entry, why, &busy.work);
        let ended = busy.work.stopped();
        drop(busy);
        let before: Went = backups.kept(id, "went.json");
        let went = match &made {
            Ok(_) => Went { good: Some(now()), tried: now(), failed: None, fails: 0 },
            // Something else came first, so that's no failure, and it's still due.
            Err(_) if ended => before,
            Err(e) => Went { tried: now(), failed: Some(e.clone()), fails: before.fails + 1, ..before },
        };
        let _ = backups.keep(id, "went.json", &went);
        self.events.tell("backup", id);
        made
    }

    fn back_up_now(&self, entry: &Entry, why: Why, work: &Work) -> Answer<Made> {
        let (id, host) = (entry.id.as_str(), self.host());
        let copies = self.backups.copies(&self.place()?, id)?;
        self.put_away(&host, &copies, entry, work)?;
        if !host.state_dir(id).exists() {
            return Ok(Made { copy: None, same: true, sent: 0, held: 0, left_out: Vec::new() });
        }
        let mut seen: Seen = self.backups.kept(id, "seen.json");
        copies.check(&mut seen)?;
        let made = match Self::take(&host, id, &seen, work)? {
            None => Made { copy: copies.own()?.into_iter().next(), same: true, sent: 0, held: 0, left_out: Vec::new() },
            Some(taken) => {
                let Saved { copy, same, seen, sent } = copies.save(&self.about(entry)?, why, now(), &taken, work)?;
                self.backups.keep(id, "seen.json", &seen)?;
                Made { copy: Some(copy), same, sent, held: taken.held.map_or(0, |d| d.as_millis() as u64), left_out: taken.left_out.clone() }
            }
        };
        let gone = surplus(&copies.own()?, self.backup().days);
        if !gone.is_empty() {
            copies.delete(&gone).map_err(|e| format!("there is a new copy, but old ones couldn't be taken away: {e}"))?;
        }
        Ok(made)
    }

    /// Makes copies of the data that restores put aside, and then takes that away.
    fn put_away(&self, host: &Host, copies: &Copies, entry: &Entry, work: &Work) -> Answer<Option<Copy>> {
        let mut last = None;
        for old in host.replaced().into_iter().filter(|r| r.app == entry.id) {
            // Nobody writes there any more, so there's nobody to hold.
            let stage = host.state_dir(&entry.id).with_file_name(STAGE).join(&entry.id);
            if let Some(taken) = take(&old.folder, &stage, &Seen::default(), work, || Ok(()), |()| Ok(()))? {
                last = Some(copies.save(&self.about(entry)?, Why::Restore, old.at, &taken, work)?.copy);
            }
            // By another name first, so that what's left of it if this is cut short isn't taken for data again.
            let fail = |e| format!("{}: {e}", old.folder.display());
            let done = old.folder.with_file_name(format!("done-{}", old.at));
            fs::rename(&old.folder, &done).map_err(fail)?;
            fs::remove_dir_all(&done).map_err(fail)?;
        }
        // Only when there's nothing in them.
        let room = host.room(&entry.id);
        let _ = fs::remove_dir(&room).and_then(|()| fs::remove_dir(room.parent().expect("it's in a folder of its own")));
        Ok(last)
    }

    /// Puts an app's data back to how it was when a copy was made. Until all of that is here and whole, nothing
    /// happens to the app. What it had until now becomes a copy as well.
    pub(crate) fn restore(&self, id: &str, by: &str, check: &str) -> Answer<Restored> {
        let _hold = self.hold_still(id)?;
        let entry = self.registry.find(id)?;
        let backups = &self.backups;
        let to = self.place()?;
        let _still = backups.moving.read().unwrap();
        let turn = backups.turn(id);
        // Nobody waits for a copy that's being made.
        backups.stop(Some(id));
        let _turn = turn.lock.lock().unwrap();
        let busy = backups.work(&turn);
        self.events.tell("backup", id);
        let done = self.restore_now(&entry, &to, by, check, &busy.work);
        drop(busy);
        self.events.tell("backup", id);
        done
    }

    fn restore_now(&self, entry: &Entry, to: &To, by: &str, check: &str, work: &Work) -> Answer<Restored> {
        let (id, host) = (entry.id.as_str(), self.host());
        let copies = self.backups.copies(to, id)?;
        let copy = copies.all()?.into_iter().find(|c| c.by == by && c.check == check).ok_or("that copy isn't there any more")?;
        let manifest = copies.read(&copy)?;
        let here = workerd()?;
        // Going on with data of a newer one fails for some apps, and only once they run.
        if manifest.about.workerd > here {
            return Err(format!("a newer workerd wrote this data: {}, and here it's {here}. Update Cell first", manifest.about.workerd));
        }
        let (ran, old) = self.fill_and_swap(&host, entry, &copies, &copy, &manifest, work)?;
        let secrets = manifest.about.secrets.iter().filter(|name| !cell_host::secrets::get(id, name).is_ok_and(|v| v.is_some())).cloned().collect();
        // The app needn't wait for the rest.
        let stopped = if ran { self.run(entry).err() } else { None };
        let (before, aside) = match old {
            None => (None, None),
            Some(folder) => match self.put_away(&host, &copies, entry, work) {
                Ok(before) => (before, None),
                Err(e) => (None, Some((e, folder))),
            },
        };
        Ok(Restored { before, aside, secrets, stopped })
    }

    /// Gives back whether the app ran, and where the data is that it had.
    fn fill_and_swap(&self, host: &Host, entry: &Entry, copies: &Copies, copy: &Copy, manifest: &Manifest, work: &Work) -> Answer<(bool, Option<PathBuf>)> {
        let room = host.room(&entry.id);
        let (part, ready) = (room.join("part"), room.join("new"));
        let clear = || {
            let _ = fs::remove_dir_all(&part);
            let _ = fs::remove_dir_all(&ready);
        };
        clear();
        fs::create_dir_all(&room).map_err(|e| format!("{}: {e}", room.display()))?;
        let fill = || {
            copies.fill(copy, manifest, &part, work)?;
            fs::rename(&part, &ready).map_err(|e| format!("{}: {e}", ready.display()))?;
            let ran = self.is_up(&entry.id) || self.comes_back(&entry.id);
            let _ready = self.settle(std::slice::from_ref(entry), StopsFor::Restore)?;
            match host.swap(&entry.id, count_on) {
                Ok(old) => Ok((ran, old)),
                Err(e) => {
                    // It was stopped for this, and has the data that it had.
                    if ran
                        && host.state_dir(&entry.id).exists()
                        && let Err(e) = self.run(entry)
                    {
                        eprintln!("{}: {e}", entry.name);
                    }
                    Err(e)
                }
            }
        };
        fill().inspect_err(|_| {
            // Without its own data the app needs what's here. The next start puts one or the other in place.
            if host.state_dir(&entry.id).exists() || !ready.exists() {
                clear();
            }
        })
    }

    /// An app's copies, and how making them went.
    /// How the last backup of each app went that isn't left out. Nothing for an app that hasn't had its turn yet.
    pub(crate) fn backup_state(&self) -> BTreeMap<String, Went> {
        let set = self.backup();
        let all = self.registry.all().into_iter().filter(|e| !set.without.contains(&e.id));
        all.map(|e| (e.id.clone(), self.backups.kept::<Went>(&e.id, "went.json"))).filter(|(_, went)| went.tried > 0).collect()
    }

    pub(crate) fn backups_of(&self, id: &str) -> Answer<Shown> {
        self.registry.find(id)?;
        let set = self.backup();
        let copies = match &set.to {
            Some(to) => self.backups.copies(to, id)?.all()?,
            None => Vec::new(),
        };
        let work = self.backups.turn(id).work.lock().unwrap().clone();
        Ok(Shown {
            went: self.backups.kept(id, "went.json"),
            without: set.without.contains(id),
            busy: work.map(|w| w.far()),
            copies: copies.into_iter().map(|copy| Listed { own: copy.by == self.backups.by, copy }).collect(),
        })
    }

    pub(crate) fn set_backup(&self, mut to: Backup, keys: Option<Given>) -> Answer<()> {
        (to.every, to.days) = (to.every.clamp(5, 7 * 24 * 60), to.days.clamp(1, 3650));
        let before = self.backup();
        if let Some(place) = to.to.as_ref().filter(|t| before.to.as_ref() != Some(t) || keys.is_some()) {
            // A server that doesn't answer takes a while to give up on.
            let _busy = self.backups.occupied();
            self.backups.begin(place, keys, &self.store.storage())?;
        }
        let moved = before.to != to.to;
        self.store.change(|s| s.backup = to)?;
        if moved {
            // The copies there are others, so every app is due.
            self.backups.stop(None);
            for entry in self.registry.all() {
                let _ = fs::remove_file(self.backups.file(&entry.id, "went.json"));
            }
        }
        Ok(())
    }

    /// Copies every app's data now. Something that's about to change more than one app calls this first. Gives back
    /// what came of each, and nothing at all when there's no place for copies.
    pub(crate) fn back_up_all(&self, why: Why) -> BTreeMap<String, Answer<Made>> {
        let set = self.backup();
        if set.to.is_none() {
            return BTreeMap::new();
        }
        self.registry.all().into_iter().filter(|e| !set.without.contains(&e.id)).map(|e| (e.id.clone(), self.back_up(&e.id, why))).collect()
    }

    /// Makes copies when it's time, for as long as the core lives.
    pub(crate) fn watch_backups(&self) {
        while !self.closed.load(Ordering::SeqCst) {
            let set = self.backup();
            if set.to.is_some() {
                for entry in self.registry.all().into_iter().filter(|e| !set.without.contains(&e.id)) {
                    let went: Went = self.backups.kept(&entry.id, "went.json");
                    if self.closed.load(Ordering::SeqCst) || went.next(set.every, now()) > now() {
                        continue;
                    }
                    // Why is kept with the app's backups. It comes from elsewhere, so it isn't for a log.
                    if self.back_up(&entry.id, Why::Time).is_err() {
                        eprintln!("The backup of {} failed. `cell copies {}` says why.", entry.name, entry.id);
                    }
                }
            }
            thread::sleep(LOOK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_is_tried_again_soon_and_then_less_often() {
        assert_eq!((Went { tried: 900 * MINUTE, ..Went::default() }).next(60, 5), 5);
        let after = |fails| (Went { tried: 0, fails, ..Went::default() }).next(60, 5) / MINUTE;
        assert_eq!([0, 1, 2, 3, 6, 7, 99].map(after), [60, 1, 2, 4, 32, 60, 60]);
    }

    #[test]
    fn a_cell_keeps_its_name() {
        let dir = std::env::temp_dir().join(format!("wdt-named-{}", std::process::id()));
        let first = named(&dir, Some("Michael's Mac!")).unwrap();
        assert!(first.starts_with("michael-s-mac-") && first.len() == 22, "{first}");
        assert_eq!(named(&dir, Some("other")).unwrap(), first);
        // A copy of its data elsewhere isn't the same Cell.
        let other = dir.with_extension("copy");
        fs::create_dir_all(&other).unwrap();
        fs::copy(dir.join("name"), other.join("name")).unwrap();
        if computer().is_some() {
            assert_ne!(named(&other, Some("other")).unwrap(), first);
        }
        fs::remove_dir_all(other).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}

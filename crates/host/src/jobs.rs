//! Runs a native program once for each call, in a folder of its own. A run is on disk from when it's made: what it
//! was given, how it went and what it left. Runs of one job wait for each other when `app.json` says how many can go
//! on at once.
//!
//! Each program has a keeper: this same program in a third role, which ends it when its time or its memory is up,
//! and when the host goes away for whatever reason.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};
use std::env;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::{App, Job};
use crate::{clock, random_hex};

pub(crate) const KEEP: &str = "--cell-host-job";
const ABOUT: &str = "run.json";
const PARAMS: &str = "params.json";
const OUTPUT: &str = "output";
/// Where the program works, and where the files are that go in and out.
const FILES: &str = "files";
/// How much of what a program prints is in its run's status.
const PRINTED: u64 = 1024 * 1024;
const DAY: i64 = 86_400_000;
/// How long a program has to end by itself when it's told to.
const GRACE: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    /// Its files are on their way in.
    Preparing,
    Queued,
    Running,
    Complete,
    Errored,
    Terminated,
}

impl State {
    fn is_over(self) -> bool {
        matches!(self, Self::Complete | Self::Errored | Self::Terminated)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Failure {
    pub name: String,
    pub message: String,
}

/// A run, as it's kept and as workers see it, with the names that an instance of a Cloudflare Workflow has.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: String,
    pub status: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Failure>,
    /// What the program last said about how far it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub created: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    args: Vec<String>,
    /// Whether the queue that hears about the end of each run still has to hear about this one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    untold: bool,
}

/// A job and its runs, the newest first.
#[derive(Debug, Serialize)]
pub struct Shown {
    pub name: String,
    pub runs: Vec<Run>,
    /// How many there are, when those are more than the runs here.
    pub count: usize,
}

struct Live {
    /// Closing it ends the program.
    stop: Option<ChildStdin>,
    /// What to say of a run that was ended, when its keeper doesn't know.
    told: Option<(State, Option<Failure>)>,
}

/// The jobs of an app that runs.
struct Crew {
    jobs: BTreeMap<String, Job>,
    app_dir: PathBuf,
    folder: PathBuf,
    runs: BTreeMap<(String, String), Run>,
    live: HashMap<(String, String), Live>,
}

#[derive(Default)]
struct All {
    crews: HashMap<String, Crew>,
    /// How many keepers each app has. Those of an app that stopped may take a moment.
    keepers: HashMap<String, usize>,
}

/// Says that a run is over, to the queue that `app.json` names.
type Told = dyn Fn(&str, &str, Value) -> Result<(), String> + Send + Sync;
type Log = dyn Fn(&str, &str, String) + Send + Sync;

pub(crate) struct Jobs {
    all: Mutex<All>,
    changed: Condvar,
    tell: Box<Told>,
    log: Box<Log>,
}

pub(crate) fn is_run_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 100 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A file in a run's folder, and nowhere else.
fn inside(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let path = Path::new(name);
    if name.is_empty() || name.ends_with('/') || !path.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("\"{name}\" isn't the name of a file in the run's folder"));
    }
    Ok(folder.join(path))
}

fn save(folder: &Path, run: &Run) -> Result<(), String> {
    let temp = folder.join(format!("{ABOUT}.tmp"));
    let text = serde_json::to_vec_pretty(run).map_err(|e| e.to_string())?;
    fs::write(&temp, text).and_then(|()| fs::rename(&temp, folder.join(ABOUT))).map_err(|e| format!("{}: {e}", folder.display()))
}

fn failure(name: &str, message: impl Into<String>) -> Option<Failure> {
    Some(Failure { name: name.into(), message: message.into() })
}

/// Every run in an app's folder of jobs.
fn read(folder: &Path) -> BTreeMap<(String, String), Run> {
    let list = |at: &Path| fs::read_dir(at).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let name = |at: &Path| at.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut all = BTreeMap::new();
    for job in list(folder) {
        for run in list(&job) {
            if let Some(about) = fs::read(run.join(ABOUT)).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
                all.insert((name(&job), name(&run)), about);
            }
        }
    }
    all
}

fn show(names: impl Iterator<Item = String>, runs: &BTreeMap<(String, String), Run>, most: usize) -> Vec<Shown> {
    names
        .map(|name| {
            let mut all: Vec<_> = runs.iter().filter(|((job, _), _)| *job == name).map(|(_, r)| r.clone()).collect();
            all.sort_by_key(|r| std::cmp::Reverse(r.created));
            let count = all.len();
            all.truncate(most);
            Shown { name, runs: all, count }
        })
        .collect()
}

impl Crew {
    fn at(&self, job: &str, id: &str) -> PathBuf {
        self.folder.join(job).join(id)
    }

    /// Changes a run, on disk too.
    fn change(&mut self, key: &(String, String), f: impl FnOnce(&mut Run)) {
        let folder = self.at(&key.0, &key.1);
        if let Some(run) = self.runs.get_mut(key) {
            f(run);
            let _ = save(&folder, run);
        }
    }

    fn end(&mut self, key: &(String, String), status: State, error: Option<Failure>, exit_code: Option<i32>) {
        let untold = self.jobs.get(&key.0).is_some_and(|j| j.done.is_some());
        self.change(key, |r| (r.status, r.error, r.exit_code, r.ended, r.untold) = (status, error, exit_code, Some(clock::now()), untold));
    }

    /// Takes away runs that have been over for long enough.
    fn sweep(&mut self) {
        let now = clock::now();
        let old: Vec<_> = self.runs.iter().filter(|((job, _), r)| {
            let keep = self.jobs.get(job).and_then(|j| j.keep_days).unwrap_or(7);
            r.status.is_over() && !r.untold && r.ended.is_some_and(|t| now - t > i64::from(keep) * DAY)
        }).map(|(key, _)| key.clone()).collect();
        for key in old {
            let _ = fs::remove_dir_all(self.at(&key.0, &key.1));
            self.runs.remove(&key);
        }
    }
}

impl Jobs {
    pub fn new(tell: impl Fn(&str, &str, Value) -> Result<(), String> + Send + Sync + 'static, log: impl Fn(&str, &str, String) + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self { all: Mutex::default(), changed: Condvar::new(), tell: Box::new(tell), log: Box::new(log) })
    }

    fn all(&self) -> MutexGuard<'_, All> {
        self.all.lock().unwrap()
    }

    /// Takes an app's jobs on, once it runs. What waited goes on waiting its turn. What ran when the app last
    /// stopped can't be taken up again.
    pub fn follow(self: &Arc<Self>, app: &App, dir: &Path, state: &Path) {
        if app.jobs.is_empty() {
            return;
        }
        let folder = state.join("jobs");
        let mut crew = Crew { jobs: app.jobs.clone(), app_dir: dir.to_owned(), runs: read(&folder), folder, live: HashMap::new() };
        for key in crew.runs.keys().cloned().collect::<Vec<_>>() {
            match crew.runs[&key].status {
                State::Preparing => {
                    let _ = fs::remove_dir_all(crew.at(&key.0, &key.1));
                    crew.runs.remove(&key);
                }
                State::Running => crew.end(&key, State::Errored, failure("Interrupted", "the app stopped while this ran"), None),
                _ => {}
            }
        }
        crew.sweep();
        self.all().crews.insert(app.id.clone(), crew);
        self.pump(&app.id);
        self.say_so(&app.id);
    }

    /// Lets go of an app that stopped, and ends what it had running.
    pub fn leave(&self, app: &str) {
        if let Some(mut crew) = self.all().crews.remove(app) {
            for key in crew.live.keys().cloned().collect::<Vec<_>>() {
                crew.end(&key, State::Errored, failure("Interrupted", "the app stopped while this ran"), None);
            }
            // Dropping what's live closes what each keeper listens to.
        }
        self.changed.notify_all();
    }

    /// Ends everything, and waits for it.
    pub fn close(&self) {
        let apps: Vec<_> = self.all().crews.keys().cloned().collect();
        apps.iter().for_each(|app| self.leave(app));
        let _ = self.changed.wait_timeout_while(self.all(), GRACE * 2, |all| !all.keepers.is_empty());
    }

    /// Waits until nothing of an app's jobs runs any more, once it has stopped. Says whether that's so.
    pub fn over(&self, app: &str) -> bool {
        let (all, _) = self.changed.wait_timeout_while(self.all(), GRACE * 2, |all| all.keepers.contains_key(app)).unwrap();
        !all.keepers.contains_key(app)
    }

    /// Starts runs for as long as there's room.
    fn pump(self: &Arc<Self>, app: &str) {
        let mut all = self.all();
        let Some(crew) = all.crews.get_mut(app) else { return };
        let mut started = Vec::new();
        for (name, job) in crew.jobs.clone() {
            let most = job.max_concurrency.unwrap_or(1) as usize;
            let mut waiting: Vec<_> = crew.runs.iter().filter(|((j, _), r)| *j == name && r.status == State::Queued).map(|(key, r)| (r.created, key.clone())).collect();
            waiting.sort();
            for (_, key) in waiting {
                if crew.live.keys().filter(|(j, _)| *j == name).count() >= most {
                    break;
                }
                let folder = crew.at(&key.0, &key.1);
                match start(&job, &crew.app_dir, &folder, &key.1, &crew.runs[&key].args) {
                    Ok(mut keeper) => {
                        crew.live.insert(key.clone(), Live { stop: keeper.stdin.take(), told: None });
                        crew.change(&key, |r| (r.status, r.started) = (State::Running, Some(clock::now())));
                        started.push((key, keeper));
                    }
                    Err(e) => crew.end(&key, State::Errored, failure("NotStarted", e), None),
                }
            }
        }
        if !started.is_empty() {
            *all.keepers.entry(app.to_owned()).or_default() += started.len();
        }
        drop(all);
        for (key, keeper) in started {
            let (jobs, app) = (self.clone(), app.to_owned());
            thread::spawn(move || jobs.mind(&app, &key, keeper));
        }
        self.changed.notify_all();
    }

    /// Listens to a keeper until its program has ended, and notes how that went.
    fn mind(self: Arc<Self>, app: &str, key: &(String, String), mut keeper: Child) {
        let (jobs, to, at) = (self.clone(), app.to_owned(), key.clone());
        let said = keeper.stderr.take().expect("piped");
        let listens = thread::spawn(move || {
            let mut said = BufReader::new(said);
            let mut line = Vec::new();
            while matches!(said.read_until(b'\n', &mut line), Ok(n) if n > 0) {
                let text = String::from_utf8_lossy(&line).trim_end().to_owned();
                line.clear();
                match text.strip_prefix("progress: ") {
                    // Only in memory: it's of no use once the run is over, and there can be a lot of it.
                    Some(progress) => {
                        if let Some(run) = jobs.all().crews.get_mut(&to).and_then(|c| c.runs.get_mut(&at)) {
                            run.progress = Some(progress.to_owned());
                        }
                        jobs.changed.notify_all();
                    }
                    None => (jobs.log)(&to, &at.0, text),
                }
            }
        });
        let mut result = String::new();
        let _ = keeper.stdout.take().expect("piped").read_to_string(&mut result);
        let _ = keeper.wait();
        let _ = listens.join();
        let result: Ended = serde_json::from_str(&result).unwrap_or(Ended { code: None, why: Some("its keeper was killed".into()), name: "Error".into() });
        {
            let mut all = self.all();
            if let Some(n) = all.keepers.get_mut(app) {
                *n -= 1;
                if *n == 0 {
                    all.keepers.remove(app);
                }
            }
            // After a stop and a start, the app's jobs are others, and this run has its end already.
            if let Some(crew) = all.crews.get_mut(app)
                && let Some(live) = crew.live.remove(key)
            {
                let (status, error) = match (live.told, result.why) {
                    (Some(told), _) => told,
                    (None, None) => (State::Complete, None),
                    (None, Some(why)) => (State::Errored, failure(&result.name, why)),
                };
                if let Some(e) = &error {
                    (self.log)(app, "host", format!("the run {} of {} failed: {}", key.1, key.0, e.message));
                }
                crew.end(key, status, error, result.code);
                crew.sweep();
            }
        }
        self.changed.notify_all();
        self.pump(app);
        self.say_so(app);
    }

    /// Tells the queue that wants to know about each run that's over.
    fn say_so(&self, app: &str) {
        let untold: Vec<_> = {
            let all = self.all();
            let Some(crew) = all.crews.get(app) else { return };
            let to = |job: &str| crew.jobs.get(job).and_then(|j| j.done.clone());
            crew.runs.iter().filter(|(_, r)| r.untold).filter_map(|(key, r)| Some((key.clone(), to(&key.0)?, json!({ "job": key.0, "id": key.1, "status": r.status })))).collect()
        };
        for (key, queue, what) in untold {
            match (self.tell)(app, &queue, what) {
                Ok(()) => {
                    if let Some(crew) = self.all().crews.get_mut(app) {
                        crew.change(&key, |r| r.untold = false);
                    }
                }
                // It's told the next time that the app starts.
                Err(e) => (self.log)(app, "host", format!("the queue {queue} didn't hear about the run {} of {}: {e}", key.1, key.0)),
            }
        }
    }

    // --- What workers and the manager ask ---

    pub fn show(&self, app: &App, state: &Path) -> Vec<Shown> {
        let names = app.jobs.keys().cloned();
        match self.all().crews.get(&app.id) {
            Some(crew) => show(names, &crew.runs, 20),
            None => show(names, &read(&state.join("jobs")), 20),
        }
    }

    /// Makes a run, which waits for `go`.
    pub fn create(&self, app: &str, job: &str, id: Option<String>, args: Vec<String>, params: &[u8]) -> Result<String, String> {
        let id = match id {
            Some(id) => id,
            None => random_hex()?[..16].to_owned(),
        };
        if !is_run_id(&id) {
            return Err("use letters, digits, - and _ in a run's id, at most 100".into());
        }
        let mut all = self.all();
        let crew = all.crews.get_mut(app).ok_or("the app is stopping")?;
        let folder = crew.at(job, &id);
        if folder.exists() {
            return Err(format!("{job} has a run called {id} already"));
        }
        let run = Run { id: id.clone(), status: State::Preparing, error: None, progress: None, exit_code: None, created: clock::now(), started: None, ended: None, args, untold: false };
        fs::create_dir_all(folder.join(FILES)).and_then(|()| fs::write(folder.join(PARAMS), params)).map_err(|e| format!("{}: {e}", folder.display()))?;
        save(&folder, &run)?;
        crew.runs.insert((job.to_owned(), id.clone()), run);
        Ok(id)
    }

    /// Puts a run in line: a new one, or one that's over and should go once more.
    pub fn go(self: &Arc<Self>, app: &str, job: &str, id: &str) -> Result<(), String> {
        {
            let mut all = self.all();
            let crew = all.crews.get_mut(app).ok_or("the app is stopping")?;
            let key = (job.to_owned(), id.to_owned());
            match crew.runs.get(&key).map(|r| r.status) {
                None => return Err(format!("{job} has no run called {id}")),
                Some(State::Queued | State::Running) => return Err("it isn't over yet".into()),
                Some(_) => crew.change(&key, |r| {
                    (r.status, r.error, r.progress, r.exit_code) = (State::Queued, None, None, None);
                    (r.started, r.ended, r.untold) = (None, None, false);
                }),
            }
        }
        self.pump(app);
        Ok(())
    }

    /// How a run is, with what it has printed once it's over. `patience` waits for that.
    pub fn status(&self, app: &str, job: &str, id: &str, patience: bool) -> Result<Value, String> {
        let key = (job.to_owned(), id.to_owned());
        let mut all = self.all();
        loop {
            let crew = all.crews.get(app).ok_or("the app stopped")?;
            let run = crew.runs.get(&key).ok_or_else(|| format!("{job} has no run called {id}"))?;
            if run.status.is_over() || !patience {
                let mut said = serde_json::to_value(run).map_err(|e| e.to_string())?;
                let at = crew.at(job, id).join(OUTPUT);
                let about = said.as_object_mut().expect("a run");
                about.remove("args");
                about.remove("untold");
                if run.status.is_over() {
                    let mut output = Vec::new();
                    let _ = File::open(at).and_then(|f| f.take(PRINTED).read_to_end(&mut output));
                    about.insert("output".into(), String::from_utf8_lossy(&output).into());
                }
                return Ok(said);
            }
            all = self.changed.wait(all).unwrap();
        }
    }

    pub fn terminate(self: &Arc<Self>, app: &str, job: &str, id: &str) -> Result<(), String> {
        let key = (job.to_owned(), id.to_owned());
        let over = {
            let mut all = self.all();
            let crew = all.crews.get_mut(app).ok_or("start the app first")?;
            match crew.runs.get(&key).map(|r| r.status) {
                None => return Err(format!("{job} has no run called {id}")),
                Some(State::Running) => {
                    if let Some(live) = crew.live.get_mut(&key) {
                        live.told = Some((State::Terminated, None));
                        live.stop = None;
                    }
                    false
                }
                Some(State::Queued | State::Preparing) => {
                    crew.end(&key, State::Terminated, None, None);
                    true
                }
                Some(_) => return Err("it's over already".into()),
            }
        };
        self.changed.notify_all();
        if over {
            self.say_so(app);
        }
        Ok(())
    }

    /// Takes a run that's over away, with its files.
    pub fn remove(&self, app: &str, job: &str, id: &str) -> Result<(), String> {
        let key = (job.to_owned(), id.to_owned());
        let mut all = self.all();
        let crew = all.crews.get_mut(app).ok_or("start the app first")?;
        match crew.runs.get(&key).map(|r| r.status) {
            None => Err(format!("{job} has no run called {id}")),
            Some(status) if !status.is_over() => Err("it isn't over yet".into()),
            Some(_) => {
                let folder = crew.at(job, id);
                fs::remove_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
                crew.runs.remove(&key);
                Ok(())
            }
        }
    }

    /// The folder that a run's program works in.
    fn files_of(&self, app: &str, job: &str, id: &str) -> Result<PathBuf, String> {
        let all = self.all();
        let crew = all.crews.get(app).ok_or("the app is stopping")?;
        if !crew.runs.contains_key(&(job.to_owned(), id.to_owned())) {
            return Err(format!("{job} has no run called {id}"));
        }
        Ok(crew.at(job, id).join(FILES))
    }

    /// The names and sizes of a run's files.
    pub fn list(&self, app: &str, job: &str, id: &str) -> Result<Value, String> {
        fn walk(top: &Path, at: &Path, out: &mut Vec<Value>) {
            for e in fs::read_dir(at).into_iter().flatten().flatten() {
                match e.file_type() {
                    Ok(t) if t.is_dir() => walk(top, &e.path(), out),
                    Ok(t) if t.is_file() => out.push(json!({ "name": e.path().strip_prefix(top).unwrap_or(&e.path()).to_string_lossy(), "size": e.metadata().map_or(0, |m| m.len()) })),
                    _ => {}
                }
            }
        }
        let (folder, mut all) = (self.files_of(app, job, id)?, Vec::new());
        walk(&folder, &folder, &mut all);
        all.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        Ok(all.into())
    }

    pub fn open(&self, app: &str, job: &str, id: &str, name: &str) -> Result<Option<File>, String> {
        let folder = self.files_of(app, job, id)?;
        let path = inside(&folder, name)?;
        // A link that leads out of the folder isn't one of its files.
        match path.canonicalize() {
            Ok(real) if real.is_file() && folder.canonicalize().is_ok_and(|f| real.starts_with(f)) => File::open(real).map(Some).map_err(|e| e.to_string()),
            _ => Ok(None),
        }
    }

    /// Takes in a file for a run that hasn't started.
    pub fn put(&self, app: &str, job: &str, id: &str, name: &str, mut from: impl Read) -> Result<(), String> {
        let path = inside(&self.files_of(app, job, id)?, name)?;
        if self.all().crews.get(app).and_then(|c| c.runs.get(&(job.to_owned(), id.to_owned()))).map(|r| r.status) != Some(State::Preparing) {
            return Err("its files were given already".into());
        }
        let mut write = || -> io::Result<()> {
            fs::create_dir_all(path.parent().expect("in a folder"))?;
            io::copy(&mut from, &mut File::create(&path)?).map(drop)
        };
        write().map_err(|e| {
            // Half of a file is worse than none.
            let _ = fs::remove_file(&path);
            format!("{name}: {e}")
        })
    }
}

// --- The keeper ---

#[derive(Debug, Serialize, Deserialize)]
struct Task {
    command: Vec<String>,
    folder: PathBuf,
    id: String,
    seconds: u64,
    megabytes: Option<u64>,
}

/// How a program ended. `why` is nothing when all was well.
#[derive(Debug, Serialize, Deserialize)]
struct Ended {
    code: Option<i32>,
    name: String,
    why: Option<String>,
}

fn start(job: &Job, app_dir: &Path, folder: &Path, id: &str, args: &[String]) -> Result<Child, String> {
    let app = app_dir.to_string_lossy();
    let mut command: Vec<_> = job.command.iter().map(|part| part.replace("{app}", &app)).chain(args.iter().cloned()).collect();
    // "./program" is in the app's folder; a bare name is looked up as usual.
    if Path::new(&command[0]).components().count() > 1 {
        command[0] = app_dir.join(&command[0]).to_string_lossy().into_owned();
    }
    let task = Task { command, folder: folder.to_owned(), id: id.to_owned(), seconds: job.timeout.unwrap_or(3600).into(), megabytes: job.memory.map(u64::from) };
    let mut keeper = Command::new(env::current_exe().map_err(|e| e.to_string())?)
        .arg(KEEP)
        // Ctrl-C in a terminal is for the host, which then ends this.
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let line = serde_json::to_string(&task).map_err(|e| e.to_string())? + "\n";
    keeper.stdin.as_mut().expect("piped").write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    Ok(keeper)
}

/// The memory that a group of processes has, in bytes.
#[cfg(target_os = "linux")]
fn memory_of(group: i32) -> u64 {
    let pages = |e: fs::DirEntry| -> Option<u64> {
        let stat = fs::read_to_string(e.path().join("stat")).ok()?;
        // The name can have spaces and brackets in it, and the group is the third field after it.
        let fields: Vec<_> = stat.rsplit_once(')')?.1.split_whitespace().collect();
        (fields.get(2)?.parse::<i32>().ok()? == group).then(|| fields.get(21)?.parse().ok())?
    };
    // SAFETY: a plain question to the system.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(1) as u64;
    fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(pages).sum::<u64>() * page
}

#[cfg(not(target_os = "linux"))]
fn memory_of(group: i32) -> u64 {
    let Ok(out) = Command::new("ps").args(["-A", "-o", "pgid=,rss="]).output() else { return 0 };
    let lines = String::from_utf8_lossy(&out.stdout).into_owned();
    lines.lines().filter_map(|l| l.trim().split_once(char::is_whitespace)).filter(|(g, _)| g.parse() == Ok(group)).filter_map(|(_, rss)| rss.trim().parse::<u64>().ok()).sum::<u64>() * 1024
}

pub(crate) fn signal(group: i32, signal: i32) {
    // SAFETY: plain system call. The group has the id of a child that hasn't been waited on, or has its own members.
    unsafe { libc::kill(-group, signal) };
}

/// Ends a program if it still runs, and whatever it started and left behind.
pub(crate) fn end(child: &mut Child, group: i32) {
    if matches!(child.try_wait(), Ok(None)) {
        signal(group, libc::SIGTERM);
        let asked = Instant::now();
        while asked.elapsed() < GRACE && matches!(child.try_wait(), Ok(None)) {
            thread::sleep(Duration::from_millis(20));
        }
    }
    if has_members(group) {
        signal(group, libc::SIGKILL);
    }
    let _ = child.wait();
}

/// Whether anyone is left in a group.
fn has_members(group: i32) -> bool {
    // SAFETY: signal 0 only asks.
    unsafe { libc::kill(-group, 0) == 0 }
}

fn said(status: ExitStatus) -> Ended {
    let why = match (status.code(), status.signal()) {
        (Some(0), _) => None,
        (Some(n), _) => Some(format!("it ended with code {n}")),
        (None, Some(s)) => Some(format!("it was ended by signal {s}")),
        _ => Some("it ended".into()),
    };
    Ended { code: status.code(), name: "Failed".into(), why }
}

/// The whole life of a keeper. It gets its task in one line, and listens from then on: when that ends, so does the
/// program, however the host went away.
pub(crate) fn keep() {
    let mut task = String::new();
    let _ = io::stdin().read_line(&mut task);
    let Ok(task) = serde_json::from_str::<Task>(&task) else { return };
    let ended = carry_out(&task).unwrap_or_else(|e| Ended { code: None, name: "NotStarted".into(), why: Some(e) });
    let _ = writeln!(io::stdout(), "{}", serde_json::to_string(&ended).expect("plain data"));
}

fn carry_out(task: &Task) -> Result<Ended, String> {
    let at = |e: io::Error| format!("{}: {e}", task.folder.display());
    let mut command = Command::new(&task.command[0]);
    for (name, _) in env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("CELL_")) {
        command.env_remove(name);
    }
    command.args(&task.command[1..]).env("CELL_RUN", &task.id).current_dir(task.folder.join(FILES)).process_group(0);
    command.stdin(File::open(task.folder.join(PARAMS)).map_err(at)?).stdout(File::create(task.folder.join(OUTPUT)).map_err(at)?);
    #[cfg(target_os = "linux")]
    // SAFETY: prctl is safe to call between fork and exec. If even the keeper is killed, the program goes with it.
    unsafe {
        command.pre_exec(|| if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 { Err(io::Error::last_os_error()) } else { Ok(()) });
    }
    let mut child = command.spawn().map_err(|e| format!("{}: {e}", task.command[0]))?;
    let group = child.id() as i32;

    let (tx, gone) = mpsc::channel::<()>();
    thread::spawn(move || {
        let _tx = tx;
        let _ = io::copy(&mut io::stdin(), &mut io::sink());
    });
    let (start, mut measured) = (Instant::now(), Instant::now());
    let end = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break said(status);
        }
        let stop = |name: &str, why: String| Ended { code: None, name: name.into(), why: Some(why) };
        let over = if let Err(RecvTimeoutError::Disconnected) = gone.recv_timeout(Duration::from_millis(50)) {
            Some(stop("Stopped", "it was stopped".into()))
        } else if start.elapsed().as_secs() >= task.seconds {
            Some(stop("Timeout", format!("it took longer than {} seconds", task.seconds)))
        } else if let Some(most) = task.megabytes.filter(|_| measured.elapsed() > Duration::from_secs(1)) {
            measured = Instant::now();
            let has = memory_of(group) / 1024 / 1024;
            (has > most).then(|| stop("Memory", format!("it took {has} MB of memory, and {most} is the most")))
        } else {
            None
        };
        if let Some(over) = over {
            break over;
        }
    };
    self::end(&mut child, group);
    Ok(end)
}

pub(crate) fn is_keeper(arg: Option<&OsStr>) -> bool {
    arg == Some(OsStr::new(KEEP))
}

//! How Cell updates itself, where it runs from a clone of its repo. The new version is built in a folder of its
//! own while everything goes on. Then the one that runs now, which is known to work, starts the new one in its
//! own place, and puts itself and the data back if that doesn't work.

use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use cell_host::{JobState, Tools};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::client::{Client, build_of};
use crate::serve::is_held;
use crate::settings::copy;
use crate::{Answer, Core, Hello, replace};

/// What this one is. package.json has the same number.
const VERSION: &str = env!("CARGO_PKG_VERSION");
const DAY: i64 = 24 * 60 * 60;
/// What's in the folder of a version, beside its programs.
const FROM: &str = "from.json";
/// Where the newest version and the main branch are kept in the clone. They show among neither its branches nor its tags.
const NEWEST: &str = "refs/cell/newest";
const MAIN: &str = "refs/cell/main";
/// How long the apps that ran have to start again.
const PATIENCE: Duration = Duration::from_secs(60);

/// The clone and the commit that the programs in a folder were made from.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct From {
    repo: PathBuf,
    commit: String,
    /// Where that is on the main branch: see `Newest`.
    main: String,
}

/// The version that `cell` starts in that clone, for as long as the clone stays at `head`.
#[derive(Serialize)]
struct Current<'a> {
    dir: &'a Path,
    repo: &'a Path,
    head: String,
}

/// What's known from one start of Cell to the next.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Kept {
    /// When it last looked, in seconds since 1970.
    checked: i64,
    newest: Option<Newest>,
    last: Option<Outcome>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Newest {
    /// Such as 0.2.0.
    version: String,
    /// What its tag is on.
    commit: String,
    /// The last commit in it that's on the main branch. Usually that's the same one. If somebody merged while the version
    /// was made, the commit with its number is on no branch, and a clone that went there couldn't go forward again.
    main: String,
    branch: String,
}

/// How the last update went, or going back.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Outcome {
    done: bool,
    /// Short names of commits.
    from: String,
    to: String,
    /// What went wrong, or what's left to do.
    note: Option<String>,
}

/// For the settings.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    version: &'static str,
    /// The clone it runs from. Without one, the rest says nothing.
    repo: Option<PathBuf>,
    commit: Option<String>,
    on: bool,
    checked: Option<i64>,
    offer: Option<Offer>,
    /// The commit of the version before this one, when it's still here.
    back: Option<String>,
    doing: Option<&'static str>,
    problem: Option<String>,
    last: Option<Outcome>,
    /// How many jobs an update would interrupt.
    jobs: usize,
}

/// Something newer than what the clone has.
#[derive(Debug, PartialEq, Serialize)]
struct Offer {
    version: String,
    commit: String,
    /// Whether apps may have to change something for it.
    big: bool,
    /// Why it can't be installed from here, for the user to sort out.
    blocked: Option<String>,
}

#[derive(Default)]
struct Now {
    doing: Option<&'static str>,
    problem: Option<String>,
    /// What an update has running, in a process group of its own.
    child: Option<i32>,
    ending: bool,
}

pub struct Updates {
    data: PathBuf,
    /// The clone, if this Cell runs from one and has the usual data. One with other data is there to try things.
    from: Option<From>,
    dir: PathBuf,
    now: Mutex<Now>,
}

/// The clone that a program of Cell's belongs to.
pub fn repo_of(program: &Path) -> Option<PathBuf> {
    let program = program.canonicalize().ok()?;
    if let Some(from) = from_in(program.parent()?) {
        return Some(from.repo);
    }
    // <repo>/target/<profile>/cell-core
    let repo = program.ancestors().nth(3)?;
    repo.join("crates/core").is_dir().then(|| repo.to_owned())
}

fn from_in(dir: &Path) -> Option<From> {
    serde_json::from_slice(&fs::read(dir.join(FROM)).ok()?).ok()
}

/// A version in a folder of its own runs with the workerd and esbuild beside it, whatever this one was told.
pub fn settle(command: &mut Command, program: &Path) {
    if program.with_file_name(FROM).exists() {
        command.env_remove("CELL_WORKERD").env_remove("CELL_ESBUILD");
    }
}

fn git(repo: &Path, args: &[&str]) -> Answer<String> {
    let said = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "http.lowSpeedLimit=1", "-c", "http.lowSpeedTime=30", "-c", "core.hooksPath=/dev/null"])
        .args(args)
        // Nobody is there to answer.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_SSH_COMMAND", "ssh -oBatchMode=yes -oConnectTimeout=30")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if said.status.success() {
        return Ok(String::from_utf8_lossy(&said.stdout).trim().to_owned());
    }
    let why = String::from_utf8_lossy(&said.stderr);
    Err(format!("git: {}", why.trim().lines().last().unwrap_or("it failed").trim_start_matches("fatal: ")))
}

fn holds(repo: &Path, older: &str, newer: &str) -> bool {
    git(repo, &["merge-base", "--is-ancestor", older, newer]).is_ok()
}

fn short(commit: &str) -> String {
    commit.chars().take(7).collect()
}

/// A version's three numbers. Anything else, such as a beta, isn't one. .github/actions/versions/README.md says what they mean.
fn numbers(version: &str) -> Option<[u64; 3]> {
    let number = |n: &str| n.bytes().all(|b| b.is_ascii_digit()).then(|| n.parse().ok())?;
    let parts: Vec<_> = version.split('.').map(number).collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// Whether what uses it may have to change something: the middle number went up, or from 1.0.0 on the first.
fn is_big(from: [u64; 3], to: [u64; 3]) -> bool {
    from[0] != to[0] || (from[0] == 0 && from[1] != to[1])
}

/// The newest version at the clone's origin: its highest version tag. Before the first one, there's none.
fn find_newest(repo: &Path) -> Answer<Option<Newest>> {
    let all = git(repo, &["ls-remote", "--symref", "origin", "HEAD", "refs/tags/*"])?;
    let refs: Vec<_> = all.lines().filter_map(|l| l.split_once('\t')).collect();
    let branch = refs.iter().find_map(|(what, name)| what.strip_prefix("ref: refs/heads/").filter(|_| *name == "HEAD")).ok_or("git: origin has no main branch")?;
    let tag = refs.iter().filter_map(|(_, name)| name.strip_prefix("refs/tags/")).filter_map(|tag| tag.strip_prefix('v')).filter_map(|v| Some((numbers(v)?, v))).max();
    let Some((_, version)) = tag else { return Ok(None) };
    let (tag, main) = (format!("+refs/tags/v{version}:{NEWEST}"), format!("+refs/heads/{branch}:{MAIN}"));
    git(repo, &["fetch", "--quiet", "--no-tags", "--no-write-fetch-head", "--refmap=", "origin", &tag, &main])?;
    Ok(Some(Newest {
        version: version.to_owned(),
        commit: git(repo, &["rev-parse", &format!("{NEWEST}^{{commit}}")])?,
        main: git(repo, &["merge-base", NEWEST, MAIN])?,
        branch: branch.to_owned(),
    }))
}

/// What a newer version than `now` would mean for this clone. Nothing when the clone has it already, as after a pull.
fn offer(repo: &Path, newest: &Newest, now: &str) -> Option<Offer> {
    let (from, to) = (numbers(now)?, numbers(&newest.version)?);
    if to <= from || holds(repo, &newest.main, "HEAD") {
        return None;
    }
    let say = |args: &[&str]| git(repo, args).unwrap_or_default();
    let (branch, changed) = (say(&["branch", "--show-current"]), say(&["status", "--porcelain", "--untracked-files=no"]).lines().count());
    let blocked = if branch != newest.branch {
        Some(if branch.is_empty() { format!("Your clone isn't on {}.", newest.branch) } else { format!("Your clone is on the branch {branch}, and not on {}.", newest.branch) })
    } else if changed > 0 {
        Some(format!("Your clone has changes that aren't committed, in {changed} {}.", if changed == 1 { "file" } else { "files" }))
    } else if !holds(repo, "HEAD", &newest.main) {
        Some("Your clone has commits of its own.".into())
    } else {
        None
    };
    Some(Offer { version: newest.version.clone(), commit: short(&newest.commit), big: is_big(from, to), blocked })
}

impl Updates {
    pub fn of(data: &Path) -> Self {
        let program = std::env::current_exe().unwrap_or_default();
        let dir = program.parent().map(Path::to_owned).unwrap_or_default();
        let repo = repo_of(&program).filter(|repo| std::env::var_os("CELL_DATA").is_none() && repo.join(".git").exists());
        let from = repo.and_then(|repo| from_in(&dir).or_else(|| {
            let head = git(&repo, &["rev-parse", "HEAD"]).ok()?;
            Some(From { main: head.clone(), commit: head, repo })
        }));
        Self { data: data.to_owned(), from, dir, now: Mutex::default() }
    }

    fn file(&self) -> PathBuf {
        self.data.join("update.json")
    }

    fn versions(&self) -> PathBuf {
        self.data.join("versions")
    }

    fn kept(&self) -> Kept {
        fs::read(self.file()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

    fn keep(&self, f: impl FnOnce(&mut Kept)) -> Answer<()> {
        let mut kept = self.kept();
        f(&mut kept);
        replace(&self.file(), json!(kept).to_string().as_bytes())
    }

    fn from(&self) -> Answer<&From> {
        self.from.as_ref().ok_or_else(|| "This Cell doesn't run from a clone of its repo with the usual data, so it can't update itself.".into())
    }

    /// The version before this one: the last other one that was put in its folder.
    fn back(&self) -> Option<(PathBuf, From)> {
        let this = &self.from.as_ref()?.commit;
        let all = fs::read_dir(self.versions()).ok()?.flatten().map(|e| e.path());
        let others = all.filter_map(|dir| Some((fs::metadata(dir.join(FROM)).ok()?.modified().ok()?, from_in(&dir)?, dir))).filter(|(_, from, _)| from.commit != *this);
        others.max_by_key(|(at, ..)| *at).map(|(_, from, dir)| (dir, from))
    }

    /// Ends what an update has running, so that nothing of it outlives Cell.
    pub fn end(&self) {
        let mut now = self.now.lock().unwrap();
        now.ending = true;
        if let Some(group) = now.child {
            // SAFETY: a plain system call, on a group that this program started and hasn't collected yet.
            unsafe { libc::killpg(group, libc::SIGTERM) };
        }
    }

    /// Runs one step of a build, and says how it ended in the log.
    fn step(&self, command: &mut Command, log: &Path) -> Answer<()> {
        let name = command.get_program().to_string_lossy().into_owned();
        let to = fs::OpenOptions::new().append(true).create(true).open(log).map_err(|e| format!("{}: {e}", log.display()))?;
        let err = to.try_clone().map_err(|e| e.to_string())?;
        let mut child: Child = {
            let mut now = self.now.lock().unwrap();
            if now.ending {
                return Err("Cell is stopping".into());
            }
            let child = command.stdin(Stdio::null()).stdout(to).stderr(err).process_group(0).spawn().map_err(|e| format!("{name}: {e}"))?;
            now.child = i32::try_from(child.id()).ok();
            child
        };
        // The lock stays free while this takes its time, and the process stays uncollected until `child` is empty.
        // SAFETY: siginfo_t is plain data, and the process is this program's own.
        unsafe {
            let mut info = std::mem::zeroed();
            libc::waitid(libc::P_PID, child.id(), &raw mut info, libc::WEXITED | libc::WNOWAIT);
        }
        self.now.lock().unwrap().child = None;
        match child.wait() {
            Ok(status) if status.success() => Ok(()),
            _ => Err(format!("The new version can't be built: {name} failed. {} says more.", log.display())),
        }
    }

    /// Puts the programs that run now in a folder of their own, so that a build can't replace them.
    fn keep_running(&self, build: &str) -> Answer<PathBuf> {
        let from = self.from()?;
        if self.dir.join(FROM).exists() {
            return Ok(self.dir.clone());
        }
        let core = self.dir.join("cell-core");
        let name = format!("{}-{}", short(&from.commit), build.split('-').next().unwrap_or_default());
        let (to, temp) = (self.versions().join(&name), self.versions().join(".new"));
        let Tools { workerd, esbuild } = Tools::from_env();
        let _ = fs::remove_dir_all(&temp);
        let io = |e: std::io::Error| format!("{}: {e}", temp.display());
        fs::create_dir_all(&temp).map_err(io)?;
        let all = [("workerd", workerd), ("esbuild", esbuild), ("cell-core", core.clone()), ("Cell", self.dir.join("Cell")), ("shell", self.dir.join("shell"))];
        for (name, program) in all.iter().filter(|(_, p)| p.exists()) {
            fs::copy(program, temp.join(name)).map_err(io)?;
        }
        if build_of(&core).as_deref() != Ok(build) {
            return Err("Cell was built again after it started. Open it again, and then update.".into());
        }
        fs::write(temp.join(FROM), json!(from).to_string()).map_err(io)?;
        let _ = fs::remove_dir_all(&to);
        fs::rename(&temp, &to).map_err(io)?;
        Ok(to)
    }

    /// Takes away what a build left, so that it doesn't look like a version to go back to.
    fn sweep(&self, built: Option<&Path>) {
        for dir in [Some(self.versions().join(".source").as_path()), Some(self.versions().join(".new").as_path()), built].into_iter().flatten() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    /// Builds that version in a copy of the clone, and gives back the folder with its programs.
    fn build(&self, newest: &Newest) -> Answer<PathBuf> {
        let commit = newest.commit.as_str();
        let from = self.from()?;
        let (source, temp, to) = (self.versions().join(".source"), self.versions().join(".new"), self.versions().join(short(commit)));
        let log = self.data.join("update.log");
        let text = |p: &Path| p.to_string_lossy().into_owned();
        for old in [&source, &temp, &to, &log] {
            let _ = fs::remove_dir_all(old).or_else(|_| fs::remove_file(old));
        }
        // It borrows the clone's history, and the clone doesn't know about it.
        git(&from.repo, &["clone", "--quiet", "--shared", "--no-checkout", &text(&from.repo), &text(&source)])?;
        git(&source, &["checkout", "--quiet", "--detach", commit])?;
        // How a version is built is its own business. Only this much is fixed: the script's name, and where it puts
        // the programs. It shares the clone's target folder, so only what changed is built.
        let mut script = Command::new("node");
        script.arg("scripts/programs.mjs").arg(&temp).current_dir(&source).env("CARGO_TARGET_DIR", from.repo.join("target"));
        if !self.dir.join("Cell").exists() {
            script.arg("--no-window");
        }
        self.step(&mut script, &log)?;
        let _ = fs::remove_dir_all(&source);
        let io = |e: std::io::Error| format!("{}: {e}", temp.display());
        fs::write(temp.join(FROM), json!(From { repo: from.repo.clone(), commit: commit.into(), main: newest.main.clone() }).to_string()).map_err(io)?;
        fs::rename(&temp, &to).map_err(io)?;
        Ok(to)
    }
}

impl Core {
    pub fn updates(&self) -> Shown {
        let it = &self.updates;
        let (kept, now) = (it.kept(), it.now.lock().unwrap());
        let host = self.host();
        Shown {
            version: VERSION,
            repo: it.from.as_ref().map(|f| f.repo.clone()),
            commit: it.from.as_ref().map(|f| short(&f.commit)),
            on: self.store.get().updates,
            checked: (kept.checked > 0).then_some(kept.checked * 1000),
            offer: it.from.as_ref().zip(kept.newest.as_ref()).and_then(|(from, newest)| offer(&from.repo, newest, VERSION)),
            // What was only just built isn't a version to go back to.
            back: it.back().filter(|(_, from)| now.doing.is_none() || kept.newest.as_ref().is_none_or(|n| n.commit != from.commit)).map(|(_, from)| short(&from.commit)),
            doing: now.doing,
            problem: now.problem.clone(),
            last: kept.last,
            jobs: self.up().iter().filter_map(|e| host.app(&e.id)).flat_map(|app| host.jobs(&app)).flat_map(|job| job.runs).filter(|run| matches!(run.status, JobState::Running)).count(),
        }
    }

    pub fn look_for_update(&self) -> Answer<Shown> {
        let newest = find_newest(&self.updates.from()?.repo);
        self.updates.now.lock().unwrap().problem = newest.as_ref().err().cloned();
        // A failure counts too, or it would try again and again.
        self.updates.keep(|kept| {
            kept.checked = OffsetDateTime::now_utc().unix_timestamp();
            if let Ok(newest) = newest {
                kept.newest = newest;
            }
        })?;
        self.events.tell("updates", ());
        Ok(self.updates())
    }

    /// Looks once a day, for as long as Cell runs. The time of day counts, so a computer that slept looks when it wakes.
    pub fn look_every_day(self: &Arc<Self>) {
        if self.updates.from.is_none() {
            return;
        }
        let core = self.clone();
        thread::spawn(move || {
            loop {
                let since = OffsetDateTime::now_utc().unix_timestamp() - core.updates.kept().checked;
                if core.store.get().updates && !(0..DAY).contains(&since) {
                    let _ = core.look_for_update();
                }
                thread::sleep(Duration::from_secs(60));
            }
        });
    }

    /// Runs something that changes which Cell this is, one at a time. What goes wrong shows in the settings.
    fn change(self: &Arc<Self>, first: &'static str, f: impl FnOnce(&Self) -> Answer<()> + Send + 'static) -> Answer<()> {
        {
            let mut now = self.updates.now.lock().unwrap();
            if now.doing.is_some() {
                return Err("An update is going on already".into());
            }
            (now.doing, now.problem) = (Some(first), None);
        }
        self.events.tell("updates", ());
        let core = self.clone();
        thread::spawn(move || {
            let done = f(&core);
            let mut now = core.updates.now.lock().unwrap();
            // Once the switch has begun, this core is about to end.
            if let Err(e) = done {
                (now.doing, now.problem) = (None, Some(e));
            }
            drop(now);
            core.events.tell("updates", ());
        });
        Ok(())
    }

    /// Builds the newest version, checks that it can start here, and has it take this one's place.
    pub fn update(self: &Arc<Self>) -> Answer<()> {
        let repo = self.updates.from()?.repo.clone();
        let newest = self.updates.kept().newest.ok_or("There is no newer version")?;
        let found = offer(&repo, &newest, VERSION).ok_or("There is no newer version")?;
        if let Some(why) = found.blocked {
            return Err(why);
        }
        self.change("Building", move |core| {
            let it = &core.updates;
            let old = it.keep_running(&core.build)?;
            let new = it.build(&newest).inspect_err(|_| it.sweep(None))?;
            let mut check = Command::new(new.join("cell-core"));
            settle(&mut check, &new.join("cell-core"));
            let said = check.arg("check").output().map_err(|e| format!("The new version doesn't run here: {e}"))?;
            if !said.status.success() {
                it.sweep(Some(&new));
                return Err(format!("The new version can't start here. {}", String::from_utf8_lossy(&said.stderr).trim()));
            }
            core.switch(&old, &new)
        })
    }

    pub fn go_back(self: &Arc<Self>) -> Answer<()> {
        self.updates.from()?;
        let (to, _) = self.updates.back().ok_or("There is no other version here")?;
        self.change("Going back", move |core| {
            let old = core.updates.keep_running(&core.build)?;
            core.switch(&old, &to)
        })
    }

    /// Leaves the rest to a program of the version that runs now, since this process has to end for it.
    fn switch(&self, old: &Path, new: &Path) -> Answer<()> {
        self.updates.now.lock().unwrap().doing = Some("Switching");
        self.events.tell("updates", ());
        let log = fs::OpenOptions::new().append(true).create(true).open(self.data.join("update.log")).map_err(|e| e.to_string())?;
        let program = old.join("cell-core");
        let mut switch = Command::new(&program);
        settle(&mut switch, &program);
        switch.arg("switch").arg(new).current_dir("/").stdin(Stdio::null()).stdout(Stdio::null()).stderr(log).process_group(0);
        switch.spawn().map(drop).map_err(|e| format!("{}: {e}", program.display()))
    }
}

// --- The switch itself, in a process of its own ---

/// Waits until the apps have settled, and says whether the new core is good: it answers, and where apps ran
/// before, at least one of them runs. One that fails alone may have a fault of its own.
fn came_up(core: &Client, ran: usize) -> Answer<()> {
    let end = Instant::now() + PATIENCE;
    loop {
        let apps: Vec<Value> = core.ask("apps", json!({}))?;
        let count = |state: &str| apps.iter().filter(|a| a["status"]["state"] == state).count();
        if count("starting") == 0 && count("running") + count("failed") >= ran || Instant::now() > end {
            return if ran == 0 || count("running") > 0 { Ok(()) } else { Err("none of the apps started with it".into()) };
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// A copy of what a version could change: Cell's own files, and all the apps' data when another workerd will use it.
struct Copy {
    data: PathBuf,
    storage: Option<PathBuf>,
}

const FILES: [&str; 2] = ["settings.json", "apps.json"];

impl Copy {
    fn beside(path: &Path) -> PathBuf {
        let mut name = path.file_name().unwrap_or_default().to_owned();
        name.push(".before");
        path.with_file_name(name)
    }

    fn of(data: &Path, storage: Option<PathBuf>) -> Answer<Self> {
        for file in FILES.map(|f| data.join(f)) {
            let _ = fs::remove_file(Self::beside(&file));
            if file.exists() {
                fs::copy(&file, Self::beside(&file)).map_err(|e| format!("{}: {e}", file.display()))?;
            }
        }
        if let Some(storage) = storage.as_ref().filter(|s| s.exists()) {
            let _ = fs::remove_dir_all(Self::beside(storage));
            copy(storage, &Self::beside(storage))?;
        }
        Ok(Self { data: data.to_owned(), storage: storage.filter(|s| s.exists()) })
    }

    fn put_back(&self) -> Answer<()> {
        for file in FILES.map(|f| self.data.join(f)) {
            if Self::beside(&file).exists() {
                fs::rename(Self::beside(&file), &file).map_err(|e| format!("{}: {e}", file.display()))?;
            }
        }
        if let Some(storage) = &self.storage {
            let io = |e: std::io::Error| format!("{}: {e}", storage.display());
            let failed = storage.with_extension("failed");
            let _ = fs::remove_dir_all(&failed);
            fs::rename(storage, &failed).and_then(|()| fs::rename(Self::beside(storage), storage)).map_err(io)?;
            let _ = fs::remove_dir_all(failed);
        }
        Ok(())
    }

    fn forget(&self) {
        for file in FILES {
            let _ = fs::remove_file(Self::beside(&self.data.join(file)));
        }
        if let Some(storage) = &self.storage {
            let _ = fs::remove_dir_all(Self::beside(storage));
        }
    }
}

fn workerd_in(dir: &Path) -> Option<Vec<u8>> {
    Command::new(dir.join("workerd")).arg("--version").output().ok().map(|o| o.stdout)
}

/// Takes the running core away and starts the one in `new`. This program is of the version that ran, so it goes
/// on whatever the new one does.
pub fn switch(data: &Path, new: &Path) -> Answer<()> {
    let old = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_owned())).ok_or("where is this program?")?;
    let (was, will) = (from_in(&old).ok_or("this isn't a kept version")?, from_in(new).ok_or("that isn't a kept version")?);
    let updates = Updates { data: data.to_owned(), from: None, dir: old.clone(), now: Mutex::default() };
    let running = Client::find(data).ok_or("Cell stopped before the update was done")?;
    let (hello, apps): (Hello, _) = (running.ask("hello", json!({}))?, running.up()?);
    let settings: Value = running.ask("settings", json!({}))?;
    let (env, window) = (hello.hand_on(), hello.window);
    let back = holds(&will.repo, &will.main, &was.main);

    running.ask::<Value>("quit", json!({}))?;
    let end = Instant::now() + PATIENCE;
    while is_held(data) {
        if Instant::now() > end {
            return Err("Cell didn't stop".into());
        }
        thread::sleep(Duration::from_millis(50));
    }

    let storage = settings["storage"].as_str().map(PathBuf::from).filter(|_| workerd_in(&old) != workerd_in(new));
    let copy = Copy::of(data, storage);
    let tried = copy.as_ref().map_err(Clone::clone).and_then(|_| {
        let core = Client::start(data, &new.join("cell-core"), &env, &apps)?;
        came_up(&core, apps.len())
    });
    let mut outcome = Outcome { done: tried.is_ok(), from: short(&was.commit), to: short(&will.commit), note: None };
    let now = match tried {
        Ok(()) => {
            if let Ok(copy) = &copy {
                copy.forget();
            }
            // Going back leaves the clone where it is.
            let moved = if holds(&will.repo, &will.main, "HEAD") { Ok(String::new()) } else { git(&will.repo, &["merge", "--ff-only", "--quiet", &will.main]) };
            if let Err(e) = moved {
                outcome.note = Some(format!("Your clone stayed where it was. {e}"));
            }
            new
        }
        Err(e) => {
            let mut note = e;
            if let Some(core) = Client::find(data) {
                let _ = core.ask::<Value>("quit", json!({}));
                let end = Instant::now() + PATIENCE;
                while is_held(data) && Instant::now() < end {
                    thread::sleep(Duration::from_millis(50));
                }
            }
            // Without a copy, the new one never started, and nothing has changed.
            if let Some(Err(e)) = copy.ok().map(|copy| copy.put_back()) {
                note = format!("{note}. The data wasn't put back: {e}");
            }
            Client::start(data, &old.join("cell-core"), &env, &apps)?;
            outcome.note = Some(note);
            &old
        }
    };
    if let Ok(head) = git(&will.repo, &["rev-parse", "HEAD"]) {
        replace(&data.join("versions/current.json"), json!(Current { dir: now, repo: &will.repo, head }).to_string().as_bytes())?;
    }
    let done = outcome.done;
    updates.keep(|kept| kept.last = Some(outcome))?;
    // The one that runs and the one before it stay. What failed is of no use, unless it's where someone went back to.
    let gone = |dir: &Path| if done { dir != now && dir != old } else { dir == new && !back };
    for dir in fs::read_dir(data.join("versions")).into_iter().flatten().flatten().map(|e| e.path()).filter(|d| d.is_dir() && gone(d)) {
        let _ = fs::remove_dir_all(dir);
    }
    if let Some(core) = Client::find(data) {
        let _ = core.ask::<Value>("updated", json!({}));
    }
    if window && now.join("Cell").exists() {
        let mut open = Command::new(now.join("Cell"));
        settle(&mut open, &now.join("Cell"));
        open.current_dir("/").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{is_big, numbers};

    #[test]
    fn versions_are_read_as_the_tags_are_made() {
        assert_eq!(numbers("0.10.2"), Some([0, 10, 2]));
        for other in ["0.1", "0.1.2.3", "0.1.2-beta.1", "+1.0.0", "v0.1.2", "0..2", ""] {
            assert_eq!(numbers(other), None, "{other}");
        }
        assert!(numbers("0.10.0") > numbers("0.9.12"));
    }

    #[test]
    fn what_may_ask_for_changes_is_big() {
        assert!(!is_big([0, 1, 2], [0, 1, 9]));
        assert!(is_big([0, 1, 2], [0, 2, 0]) && is_big([0, 9, 1], [1, 0, 0]) && is_big([1, 4, 0], [2, 0, 0]));
        assert!(!is_big([1, 4, 0], [1, 5, 0]));
    }
}

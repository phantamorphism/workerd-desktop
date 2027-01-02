//! Owns every workerd and native service. It runs as its own process, so that all of them stop even
//! when the app that started it crashes or is killed: its stdin closes, and that means stop.
//!
//! Commands come in on stdin and events go out on stdout, one JSON object per line.

use std::collections::{BTreeMap, HashMap};
use std::ffi::CString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, BufRead, BufReader, Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::engine;
use crate::sandbox::{self, Room};
use crate::service::{At, Kept, Task};

const DRAIN: Duration = Duration::from_secs(3);
pub(crate) const SERVICE_START: Duration = Duration::from_secs(10);
/// How often to say that a folder of sockets is in use. macOS clears what nothing has touched for three
/// days out of its temporary folder, and apps can run for longer.
const TOUCH: Duration = Duration::from_secs(6 * 60 * 60);
/// How long an app can be held still. It goes on by itself after that, whatever the host is doing.
const HOLD: Duration = Duration::from_secs(120);
/// The descriptor that workerd reports its port on. High, so it's clear of what Rust uses.
const CONTROL_FD: i32 = 100;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Order {
    Start(Box<Spec>),
    Stop { id: String },
    /// Stops workerd in its tracks, and the servers that keep data for it, with nothing closed and nothing lost,
    /// until `Release`.
    Hold { id: String },
    Release { id: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Spec {
    pub id: String,
    pub workerd: PathBuf,
    /// A workerd config, as text or encoded (`.bin`).
    pub config: PathBuf,
    pub port: u16,
    /// The app's own folder of data. Holds the lock and the Durable Objects.
    pub state: PathBuf,
    /// A private folder for Unix sockets, removed when the app stops.
    pub sockets: PathBuf,
    /// The host's own socket, for an app that calls it.
    pub host: Option<PathBuf>,
    pub cwd: PathBuf,
    /// The programs that were written for Cell, and the others.
    pub services: BTreeMap<String, Vec<String>>,
    pub servers: BTreeMap<String, Task>,
    /// The sockets of services that are containers. The host answers there.
    #[serde(default)]
    pub doors: BTreeMap<String, PathBuf>,
    pub has_objects: bool,
    pub has_buckets: bool,
    pub has_queues: bool,
    /// The folders of files that workers serve.
    pub assets: BTreeMap<String, PathBuf>,
    /// For what workerd calls experimental: its R2, loading code, one worker calling another's `scheduled()`, and letting raw
    /// connections pass through a worker.
    pub experimental: bool,
    /// What this run's containers are labelled with, for an app that can have some.
    pub containers: Option<String>,
    /// What its workerd is held to, unless it isn't, and whether this system can judge each connection that it makes.
    #[serde(default)]
    pub room: Option<(Room, bool)>,
    pub env: BTreeMap<String, String>,
}

impl Spec {
    /// The folders that its workerd keeps data in, by what it calls them.
    fn kept(&self) -> BTreeMap<&'static str, PathBuf> {
        [("objects", self.has_objects), ("buckets", self.has_buckets), ("queues", self.has_queues)].into_iter().filter(|(_, has)| *has).map(|(name, _)| (name, self.state.join(name))).collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Report {
    Started { id: String, pid: u32 },
    Listening { id: String, port: u16 },
    Log { id: String, source: String, line: String },
    /// Whether it's still now.
    Held { id: String, still: bool },
    /// It goes on. `still` says whether it was still all along.
    Released { id: String, still: bool },
    /// The app is down. `reason` is set when nobody asked for it.
    Stopped { id: String, reason: Option<String> },
}

fn report(r: &Report) {
    let mut line = serde_json::to_string(r).expect("a report is plain data");
    line.push('\n');
    // Nobody left to tell means that stdin is about to close as well.
    let _ = io::stdout().lock().write_all(line.as_bytes());
}

pub(crate) fn socket_path(sockets: &Path, service: &str) -> PathBuf {
    sockets.join(format!("{service}.sock"))
}

/// Never leaves the process behind, whichever way its owner returns.
struct Guard(Child);

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Says that a folder, and what's right inside it, is in use.
pub fn touch(folder: &Path) {
    let inside = fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
    for path in inside.chain([folder.to_owned()]) {
        if let Ok(path) = CString::new(path.into_os_string().into_vec()) {
            // SAFETY: the path ends in a zero, and no times means now.
            unsafe { libc::utimes(path.as_ptr(), std::ptr::null()) };
        }
    }
}

/// Takes a folder away when its owner returns.
struct RemoveDir(PathBuf);

impl Drop for RemoveDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Takes an app's containers away when its owner returns.
struct ClearUp<'a> {
    spec: &'a Spec,
    /// workerd fell over by itself. The next one takes them up, and the host says when there won't be one.
    leaves: bool,
}

impl Drop for ClearUp<'_> {
    fn drop(&mut self) {
        if let (Some(session), Some(state), false) = (&self.spec.containers, self.spec.state.parent(), self.leaves) {
            // The host takes the note away, once nothing that it was asked for can still be on its way.
            engine::clear_up(state, session, false);
        }
    }
}

pub(crate) fn exited_within(child: &mut Child, limit: Duration) -> bool {
    let end = Instant::now() + limit;
    loop {
        if !matches!(child.try_wait(), Ok(None)) {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

pub(crate) fn try_lock(file: &File) -> io::Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

fn open_lock(file: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).write(true).create(true).truncate(false).open(file)
}

/// Locks an app's data. workerd holds the same lock, as its stdin. There is one supervisor per
/// state folder, so if the lock is taken, its holder is a workerd whose supervisor was killed: its
/// process id is in the file, and it's stopped before the data is opened again.
pub(crate) fn lock(state: &Path) -> io::Result<File> {
    fs::create_dir_all(state)?;
    let mut file = open_lock(&state.join("lock"))?;
    let free = try_lock(&file)?;
    let mut left = String::new();
    file.read_to_string(&mut left)?;
    let (pid, sockets) = left.split_once('\n').unwrap_or_default();
    // It's still there if the supervisor was killed, also when its workerd was killed with it.
    if Path::new(sockets).file_name().is_some_and(|n| n.to_string_lossy().starts_with("wd-")) {
        let _ = fs::remove_dir_all(sockets);
    }
    if !free {
        if let Ok(pid) = pid.parse::<i32>()
            && pid > 1
        {
            // SAFETY: plain system call. The lock being held means that this process still exists.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        let end = Instant::now() + DRAIN;
        while !try_lock(&file)? {
            if Instant::now() > end {
                return Err(io::Error::other("another process is using this app's data"));
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
    Ok(file)
}

/// Notes who holds a lock and which folder goes with it, for whoever comes after a crash.
fn write_holder(mut file: &File, pid: Option<u32>, sockets: &Path) -> io::Result<()> {
    file.set_len(0)?;
    file.rewind()?;
    if let Some(pid) = pid {
        writeln!(file, "{pid}")?;
    }
    write!(file, "{}", sockets.display())
}

/// Picks what's for people out of all that workerd says: its warnings and errors, and from what it says only for
/// information, the errors that workers didn't catch.
#[derive(Default)]
struct Errors {
    /// Whether the lines up to the next message belong to one that's left out.
    skips: bool,
}

impl Errors {
    fn pick(&mut self, line: String) -> Option<String> {
        // Messages start with the place in workerd's source, like workerd/io/worker.c++:3213: info: ...
        let (place, rest) = line.split_once(": ").unwrap_or_default();
        let starts = place.rsplit_once(':').is_some_and(|(file, n)| file.contains(".c++") && n.parse::<u32>().is_ok());
        if !starts {
            // The rest of a message that's left out is where in workerd it was.
            self.skips &= ["stack: ", "details: "].iter().any(|s| line.starts_with(s));
            return (!self.skips).then_some(line);
        }
        self.skips = rest.starts_with("info: ");
        if !self.skips {
            return Some(line);
        }
        let error = rest.strip_prefix("info: uncaught exception; source = ")?.split_once("; stack = ")?.1.to_owned();
        self.skips = false;
        Some(format!("Uncaught {error}"))
    }
}

fn forward(id: &str, source: &str, from: impl Read + Send + 'static, last: Option<Arc<Mutex<Vec<String>>>>) -> thread::JoinHandle<()> {
    let (id, source) = (id.to_owned(), source.to_owned());
    // Only workerd's own messages are kept for when it ends.
    let mut errors = last.is_some().then(Errors::default);
    thread::spawn(move || {
        let mut from = BufReader::new(from);
        let mut bytes = Vec::new();
        while matches!(from.read_until(b'\n', &mut bytes), Ok(n) if n > 0) {
            let line = String::from_utf8_lossy(&bytes).trim_end().to_owned();
            bytes.clear();
            let Some(line) = errors.as_mut().map_or(Some(line.clone()), |e| e.pick(line)) else { continue };
            if let Some(last) = &last {
                let mut last = last.lock().unwrap();
                if last.len() == 8 {
                    last.remove(0);
                }
                last.push(line.clone());
            }
            report(&Report::Log { id: id.clone(), source: source.clone(), line });
        }
    })
}

/// Starts a native service and waits until it says that its socket is open.
fn start_service(spec: &Spec, name: &str, command: &[String]) -> Result<(Guard, ChildStdin), String> {
    let fail = |e: String| format!("service {name}: {e}");
    let program = Path::new(&command[0]);
    // "./vault" is in the app's folder; a bare name is looked up as usual.
    let program = if program.components().count() > 1 { spec.cwd.join(program) } else { program.to_owned() };
    let mut child = Guard(
        Command::new(&program)
            .args(&command[1..])
            .arg(socket_path(&spec.sockets, name))
            .current_dir(&spec.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| fail(format!("{}: {e}", program.display())))?,
    );
    forward(&spec.id, name, child.0.stderr.take().unwrap(), None);
    let mut out = BufReader::new(child.0.stdout.take().unwrap());
    let (tx, rx) = mpsc::channel();
    let (id, source) = (spec.id.clone(), name.to_owned());
    thread::spawn(move || {
        let mut first = String::new();
        let _ = out.read_line(&mut first);
        let _ = tx.send(first);
        let _ = forward(&id, &source, out, None).join();
    });
    match rx.recv_timeout(SERVICE_START) {
        Ok(line) if line.trim() == "ready" => {}
        Ok(_) => return Err(fail("it stopped, or its first line wasn't \"ready\"".into())),
        Err(_) => return Err(fail("it didn't say \"ready\" in time".into())),
    }
    let stdin = child.0.stdin.take().unwrap();
    Ok((child, stdin))
}

enum Change {
    Stop,
    Hold,
    Release,
    WorkerdGone,
    /// A server that wasn't told to ended, which is why the app can't go on.
    ServerGone(String),
}

/// Stops a child in its tracks and waits until all of its threads have. Whatever it was writing is written by then.
pub(crate) fn hold(pid: u32) -> bool {
    // SAFETY: the child hasn't been waited on, so the id is still its own.
    unsafe { libc::kill(pid as i32, libc::SIGSTOP) };
    let end = Instant::now() + DRAIN;
    while Instant::now() < end {
        // SAFETY: plain system call on a struct that lives here. WNOWAIT leaves the child for whoever waits for its end.
        let (told, code) = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let what = libc::WSTOPPED | libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
            (libc::waitid(libc::P_PID, pid as libc::id_t, &raw mut info, what) == 0 && info.si_pid() != 0, info.si_code)
        };
        if told {
            return code == libc::CLD_STOPPED;
        }
        thread::sleep(Duration::from_millis(1));
    }
    false
}

/// What the host said about an app's network, with the places that are known here.
fn whole_room(spec: &Spec) -> Option<(Room, bool)> {
    let (mut room, gate) = spec.room.clone()?;
    room.read.extend(spec.config.parent().map(Path::to_owned));
    room.read.extend((!spec.assets.is_empty()).then(|| spec.state.join("assets")));
    room.write.extend(spec.kept().into_values());
    room.sockets.extend(spec.services.keys().map(|name| socket_path(&spec.sockets, name)));
    room.sockets.extend(spec.doors.values().cloned());
    for task in spec.servers.values() {
        match &task.at {
            At::Socket(path) => room.sockets.push(path.clone()),
            At::Port(port) => drop(room.ports.insert(*port)),
        }
    }
    // Only an app that calls the host gets there.
    room.host = room.host.filter(|_| spec.host.is_some());
    room.port = spec.port;
    room.at.clone_from(&spec.state);
    Some((room, gate))
}

/// Runs one app until it's told to stop or workerd ends. An error is why it isn't running any more.
fn run(spec: &Spec, stop: &Sender<Change>, changes: &Receiver<Change>) -> Result<(), String> {
    let _sockets = RemoveDir(spec.sockets.clone());
    let mut containers = ClearUp { spec, leaves: false };
    let lock = lock(&spec.state).map_err(|e| e.to_string())?;
    let mut services = Vec::new();
    for (name, command) in &spec.services {
        services.push(start_service(spec, name, command)?);
    }
    let mut servers = Vec::new();
    for (name, task) in &spec.servers {
        let say = |why: &str| format!("service {name}: {why}");
        let (said, gone) = (say(""), stop.clone());
        let tell = move |why: String| drop(gone.send(Change::ServerGone(said + &why)));
        servers.push(Kept::start(task, |out| drop(forward(&spec.id, name, out, None)), tell).map_err(|why| say(&why))?);
    }

    let kept = spec.kept();
    for dir in kept.values() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    // Their places are in the config, and it's the same wherever the app is.
    let links = spec.state.join("assets");
    let _ = fs::remove_dir_all(&links);
    for (name, dir) in &spec.assets {
        fs::create_dir_all(&links).and_then(|()| symlink(dir, links.join(name))).map_err(|e| format!("{}: {e}", links.display()))?;
    }
    let (mut cmd, held) = match whole_room(spec) {
        None => (Command::new(&spec.workerd), None),
        Some((room, gate)) => sandbox::hold(&spec.workerd, &room, gate).map(|(cmd, held)| (cmd, Some(held))).map_err(|e| format!("its sandbox can't be made: {e}"))?,
    };
    cmd.arg("serve");
    // Without this, an error that a worker doesn't catch is known to nobody. `Errors` leaves out the rest.
    cmd.arg("--verbose");
    if spec.config.extension().is_some_and(|e| e == "bin") {
        cmd.arg("-b");
    }
    cmd.arg(&spec.config).arg("--control-fd").arg(CONTROL_FD.to_string());
    cmd.arg("--socket-addr").arg(format!("main=127.0.0.1:{}", spec.port));
    for (name, dir) in &kept {
        cmd.arg("--directory-path").arg(format!("{name}={}", dir.display()));
    }
    if spec.experimental {
        cmd.arg("--experimental");
    }
    for name in spec.services.keys() {
        cmd.arg("--external-addr").arg(format!("service/{name}=unix:{}", socket_path(&spec.sockets, name).display()));
    }
    for (name, task) in &spec.servers {
        cmd.arg("--external-addr").arg(format!("service/{name}={}", task.at.address()));
    }
    for (name, door) in &spec.doors {
        cmd.arg("--external-addr").arg(format!("service/{name}=unix:{}", door.display()));
    }
    if let Some(host) = &spec.host {
        cmd.arg("--external-addr").arg(format!("host=unix:{}", host.display()));
    }
    let (control, control_write) = io::pipe().map_err(|e| e.to_string())?;
    let fd = control_write.as_raw_fd();
    // SAFETY: dup2 is safe to call between fork and exec, and fd stays open until after spawn.
    unsafe {
        cmd.pre_exec(move || if libc::dup2(fd, CONTROL_FD) < 0 { Err(io::Error::last_os_error()) } else { Ok(()) });
    }
    let mut workerd = Guard(
        cmd.current_dir(&spec.state)
            // Nothing from the user's shell reaches the workers, proxy settings included.
            .env_clear()
            .envs(&spec.env)
            .stdin(Stdio::from(lock.try_clone().map_err(|e| e.to_string())?))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{}: {e}", spec.workerd.display()))?,
    );
    drop(control_write);
    let pid = workerd.0.id();
    write_holder(&lock, Some(pid), &spec.sockets).map_err(|e| e.to_string())?;
    drop(lock);
    let is_held = held.is_some();
    let calls = if held.is_some_and(|h| h.answers_for_it()) { std::process::id() } else { pid };
    for (_, stdin) in &mut services {
        // A service answers this process and no other.
        let _ = writeln!(stdin, "{calls}");
    }
    report(&Report::Started { id: spec.id.clone(), pid });

    let last = Arc::new(Mutex::new(Vec::new()));
    let out = forward(&spec.id, "worker", workerd.0.stdout.take().unwrap(), None);
    let err = forward(&spec.id, "workerd", workerd.0.stderr.take().unwrap(), Some(last.clone()));
    let (id, gone) = (spec.id.clone(), stop.clone());
    thread::spawn(move || {
        for line in BufReader::new(control).lines().map_while(io::Result::ok) {
            let event = serde_json::from_str::<serde_json::Value>(&line).unwrap_or_default();
            if event["event"] == "listen"
                && let Some(port) = event["port"].as_u64()
            {
                report(&Report::Listening { id: id.clone(), port: port as u16 });
            }
        }
        // workerd held the other end, so it has ended.
        let _ = gone.send(Change::WorkerdGone);
    });

    // SAFETY: the child is waited on only after this, so the id is still its own.
    let go_on = |servers: &mut Vec<Kept>| unsafe {
        servers.iter_mut().for_each(Kept::release);
        libc::kill(pid as i32, libc::SIGCONT)
    };
    let mut still = false;
    let change = loop {
        match changes.recv_timeout(if still { HOLD } else { TOUCH }) {
            Err(RecvTimeoutError::Timeout) if still => {
                go_on(&mut servers);
                still = false;
            }
            Err(RecvTimeoutError::Timeout) => touch(&spec.sockets),
            Ok(Change::Hold) => {
                // First whoever asks, then whoever answers.
                still = hold(pid) && servers.iter_mut().all(Kept::hold);
                if !still {
                    go_on(&mut servers);
                }
                report(&Report::Held { id: spec.id.clone(), still });
            }
            Ok(Change::Release) => {
                go_on(&mut servers);
                report(&Report::Released { id: spec.id.clone(), still: std::mem::take(&mut still) });
            }
            change => break change,
        }
    };
    if still {
        // It can't hear that it should stop until it goes on.
        go_on(&mut servers);
    }
    let result = match change {
        Ok(Change::WorkerdGone) => {
            containers.leaves = true;
            let status = workerd.0.wait().map_err(|e| e.to_string())?;
            let _ = err.join();
            let why = last.lock().unwrap().join("\n");
            // It was tried with a worker of Cell's own. Should that have missed something, this says where to look.
            let shut = is_held && ["Operation not permitted", "Permission denied"].iter().any(|e| why.contains(e));
            let why = if why.is_empty() { format!("workerd stopped ({status})") } else { why };
            Err(if shut { format!("{why}\nThat may be the sandbox, which can be switched off in Cell's settings") } else { why })
        }
        Ok(Change::ServerGone(why)) => {
            report(&Report::Log { id: spec.id.clone(), source: "host".into(), line: why.clone() });
            let _ = workerd.0.kill();
            let _ = err.join();
            Err(why)
        }
        _ => {
            // SAFETY: the child hasn't been waited on, so the id is still its own.
            unsafe { libc::kill(pid as i32, libc::SIGTERM) };
            if !exited_within(&mut workerd.0, DRAIN) {
                // Connections are still open. The data is safe: SQLite has it from each write on.
                let _ = workerd.0.kill();
            }
            let _ = err.join();
            Ok(())
        }
    };
    let _ = out.join();
    for (service, stdin) in &mut services {
        let _ = stdin.flush();
        // SAFETY: as above.
        unsafe { libc::kill(service.0.id() as i32, libc::SIGTERM) };
        exited_within(&mut service.0, DRAIN);
    }
    result
}

/// The supervisor's whole life. `state` is the folder that this supervisor is the only one for.
pub(crate) fn supervise(state: &Path, sockets: &Path) -> io::Result<()> {
    fs::create_dir_all(state)?;
    let _sockets = RemoveDir(sockets.to_owned());
    let mut only = open_lock(&state.join("supervisor.lock"))?;
    if !try_lock(&only)? {
        return Err(io::Error::other("already running"));
    }
    // If the last supervisor was killed, the folder that it should have removed is still there.
    let mut last = String::new();
    only.read_to_string(&mut last)?;
    if Path::new(&last).file_name().is_some_and(|n| n.to_string_lossy().starts_with("wd-")) {
        let _ = fs::remove_dir_all(&last);
    }
    write_holder(&only, None, sockets)?;
    println!("ready");
    let in_use = sockets.to_owned();
    thread::spawn(move || {
        loop {
            thread::sleep(TOUCH);
            touch(&in_use);
        }
    });

    type Running = HashMap<String, (Sender<Change>, thread::JoinHandle<()>)>;
    let tell = |running: &Running, id: &str, change| {
        if let Some((tx, _)) = running.get(id) {
            let _ = tx.send(change);
        }
    };
    let mut running: Running = HashMap::new();
    for line in io::stdin().lines() {
        match serde_json::from_str(&line?).map_err(io::Error::other)? {
            Order::Start(spec) => {
                // The host waits for Stopped before it starts an app again, so this is short.
                if let Some((_, thread)) = running.remove(&spec.id) {
                    let _ = thread.join();
                }
                let (tx, rx) = mpsc::channel();
                let (id, stop) = (spec.id.clone(), tx.clone());
                let thread = thread::spawn(move || {
                    let reason = run(&spec, &stop, &rx).err();
                    report(&Report::Stopped { id: spec.id.clone(), reason });
                });
                running.insert(id, (tx, thread));
            }
            Order::Stop { id } => tell(&running, &id, Change::Stop),
            Order::Hold { id } => tell(&running, &id, Change::Hold),
            Order::Release { id } => tell(&running, &id, Change::Release),
        }
    }
    for (tx, _) in running.values() {
        let _ = tx.send(Change::Stop);
    }
    for (_, thread) in running.into_values() {
        let _ = thread.join();
    }
    // And those of an app that was about to start again.
    engine::clear_up_all(state);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worker_s_error_is_told_and_workerd_s_own_talk_is_not() {
        let mut errors = Errors::default();
        let said = "workerd/io/worker.c++:3213: info: uncaught exception; source = Uncaught (in promise); stack = Error: no\n    at Object.scheduled (file:///bundle/web.js:32:52)\n\
            workerd/io/io-context.c++:739: info: uncaught exception; exception = workerd/jsg/value.h:1503: failed: jsg.Error: no\ndetails: 0xe8\nstack: /x/workerd@51d01b0\n\
            Did you remember to export a scheduled() function?\nkj/async-io.c++:12: error: broken\nstack: /x/workerd@1";
        let told: Vec<_> = said.lines().filter_map(|l| errors.pick(l.to_owned())).collect();
        assert_eq!(told, [
            "Uncaught Error: no", "    at Object.scheduled (file:///bundle/web.js:32:52)", "Did you remember to export a scheduled() function?", "kj/async-io.c++:12: error: broken", "stack: /x/workerd@1",
        ]);
    }
}

//! Runs a server that wasn't written for Cell. Such a program doesn't say when it's ready and doesn't notice that
//! whoever started it is gone, so it has a keeper: this same program in another role, which ends it when the
//! supervisor goes away for whatever reason.

use std::collections::BTreeMap;
use std::env;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Seek, Write};
use std::net::TcpStream;
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::supervisor::{SERVICE_START, exited_within, hold, try_lock};

pub(crate) const KEEP: &str = "--cell-host-service";
/// How long the program has to end by itself when it's told to.
const GRACE: Duration = Duration::from_secs(3);
/// What it gets to know of the user's own surroundings.
const HANDED_ON: [&str; 6] = ["PATH", "HOME", "USER", "TMPDIR", "LANG", "TZ"];
/// Where programs are that someone installed, for a Cell that wasn't started from a terminal and doesn't know.
const PLACES: [&str; 4] = ["/opt/homebrew/bin", "/usr/local/bin", "/home/linuxbrew/.linuxbrew/bin", "/opt/local/bin"];

/// Where a server answers.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum At {
    Socket(PathBuf),
    /// On this computer only.
    Port(u16),
}

impl At {
    /// As workerd wants it.
    pub fn address(&self) -> String {
        match self {
            Self::Socket(path) => format!("unix:{}", path.display()),
            Self::Port(port) => format!("127.0.0.1:{port}"),
        }
    }

    fn answers(&self) -> bool {
        match self {
            Self::Socket(path) => UnixStream::connect(path).is_ok(),
            Self::Port(port) => TcpStream::connect(("127.0.0.1", *port)).is_ok(),
        }
    }
}

/// What to run, with everything filled in.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Task {
    pub command: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub at: At,
    /// Its own folder, where it's started. Beside it is a file that it holds locked for as long as it runs.
    pub data: PathBuf,
    /// Others that it expects to be there.
    pub folders: Vec<PathBuf>,
    /// How to get the program, for someone who doesn't have it.
    pub install: Option<String>,
}

/// What a keeper tells.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Said {
    /// The program runs, in a group of processes of this id.
    Runs(i32),
    /// Whether it's still now.
    Held(bool),
    /// It doesn't run any more, or never did.
    Ended(String),
}

/// A server that runs. It ends when this goes.
pub(crate) struct Kept {
    keeper: Child,
    orders: Option<ChildStdin>,
    said: Receiver<Said>,
    group: Option<i32>,
}

impl Kept {
    /// Starts a server and waits until it takes connections. `log` gets all that it prints, and `gone` is called
    /// with the reason when it ends, also when it was told to.
    pub fn start(task: &Task, log: impl FnOnce(Box<dyn Read + Send>), gone: impl FnOnce(String) + Send + 'static) -> Result<Self, String> {
        let text = |e: io::Error| e.to_string();
        let mut keeper = Command::new(env::current_exe().map_err(text)?)
            .arg(KEEP)
            // Ctrl-C in a terminal is for the host, which then ends this.
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(text)?;
        log(Box::new(keeper.stderr.take().expect("piped")));
        let out = BufReader::new(keeper.stdout.take().expect("piped"));
        let (tx, said) = mpsc::channel();
        thread::spawn(move || {
            let mut why = "its keeper was killed".to_owned();
            for line in out.lines().map_while(Result::ok) {
                match serde_json::from_str(&line) {
                    Ok(Said::Ended(reason)) => why = reason,
                    Ok(other) => drop(tx.send(other)),
                    Err(_) => {}
                }
            }
            let _ = tx.send(Said::Ended(why.clone()));
            gone(why);
        });
        let mut it = Self { orders: keeper.stdin.take(), keeper, said, group: None };
        it.order(&serde_json::to_string(task).map_err(|e| e.to_string())?)?;
        let end = Instant::now() + SERVICE_START;
        loop {
            match it.said.recv_timeout(Duration::from_millis(20)) {
                Ok(Said::Runs(group)) => it.group = Some(group),
                Ok(Said::Ended(why)) => return Err(why),
                Ok(Said::Held(_)) | Err(_) => {}
            }
            if it.group.is_some() && task.at.answers() {
                return Ok(it);
            }
            if Instant::now() > end {
                return Err("it doesn't take connections where it was told to".into());
            }
        }
    }

    fn order(&mut self, line: &str) -> Result<(), String> {
        writeln!(self.orders.as_mut().expect("until the end"), "{line}").map_err(|e| e.to_string())
    }

    /// Stops it in its tracks. Gives back whether it's still.
    pub fn hold(&mut self) -> bool {
        self.order("hold").is_ok() && matches!(self.said.recv_timeout(GRACE * 2), Ok(Said::Held(true)))
    }

    pub fn release(&mut self) {
        let _ = self.order("release");
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        // The keeper ends the program when it hears nothing more.
        self.orders = None;
        if !exited_within(&mut self.keeper, GRACE * 2) {
            let _ = self.keeper.kill();
        }
        let clean = self.keeper.wait().is_ok_and(|status| status.success());
        if let Some(group) = self.group.filter(|_| !clean) {
            signal(group, libc::SIGKILL);
        }
    }
}

fn signal(group: i32, signal: i32) {
    // SAFETY: plain system call. The group has the id of a child that hasn't been waited on, or of one whose keeper
    // was killed a moment ago.
    unsafe { libc::kill(-group, signal) };
}

pub(crate) fn is_keeper(arg: Option<&OsStr>) -> bool {
    arg == Some(OsStr::new(KEEP))
}

/// The whole life of a keeper. Its task comes in one line, and then what to do with the program. When nobody can say
/// any more, the program ends.
pub(crate) fn keep() {
    let tell = |said: &Said| {
        let _ = writeln!(io::stdout(), "{}", serde_json::to_string(said).expect("plain data"));
    };
    let mut task = String::new();
    let _ = io::stdin().read_line(&mut task);
    let Ok(task) = serde_json::from_str::<Task>(&task) else { return };
    let why = look_after(&task, tell).unwrap_or_else(|e| e);
    tell(&Said::Ended(why));
}

/// The file of a program by this name. One with a folder in front was looked up before.
pub(crate) fn find(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        return Some(name.into()).filter(|p: &PathBuf| p.is_file());
    }
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path).chain(PLACES.map(PathBuf::from)).map(|dir| dir.join(name)).find(|p| p.is_file())
}

/// Locks a server's data, which the program then holds as its stdin. If it's held already, that's by one whose keeper
/// was killed: its id is in the file, and it's ended first.
fn lock(data: &Path) -> io::Result<File> {
    let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(data.with_extension("lock"))?;
    let end = Instant::now() + GRACE;
    while !try_lock(&file)? {
        let mut left = String::new();
        file.rewind()?;
        file.read_to_string(&mut left)?;
        if let Some(group) = left.trim().parse().ok().filter(|group| *group > 1) {
            signal(group, libc::SIGKILL);
        }
        if Instant::now() > end {
            return Err(io::Error::other("another process is using this service's data"));
        }
        thread::sleep(Duration::from_millis(20));
    }
    Ok(file)
}

/// Runs the program until it ends or has to. Gives back why it doesn't run any more.
fn look_after(task: &Task, tell: impl Fn(&Said)) -> Result<String, String> {
    let name = &task.command[0];
    let Some(program) = find(name) else {
        let how = task.install.as_ref().map(|how| format!(". To install it: {how}")).unwrap_or_default();
        return Err(format!("{name} isn't installed{how}"));
    };
    let text = |e: io::Error| format!("{}: {e}", task.data.display());
    for folder in task.folders.iter().chain([&task.data]) {
        fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    }
    let mut lock = lock(&task.data).map_err(text)?;
    let mut command = Command::new(&program);
    command.args(&task.command[1..]).current_dir(&task.data).process_group(0);
    command.env_clear().envs(HANDED_ON.iter().filter_map(|name| Some((name, env::var_os(name)?)))).envs(&task.env);
    // This process's own stdout is for what it tells.
    let out = io::stderr();
    command.stdin(lock.try_clone().map_err(text)?).stdout(out);
    #[cfg(target_os = "linux")]
    // SAFETY: prctl is safe to call between fork and exec. If even the keeper is killed, the program goes with it.
    unsafe {
        command.pre_exec(|| if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 { Err(io::Error::last_os_error()) } else { Ok(()) });
    }
    let mut child = command.spawn().map_err(|e| match e.kind() {
        ErrorKind::PermissionDenied => format!("{} isn't a program that can run", program.display()),
        _ => format!("{}: {e}", program.display()),
    })?;
    let group = child.id() as i32;
    let noted = lock.set_len(0).and_then(|()| lock.rewind()).and_then(|()| write!(lock, "{group}"));
    drop(lock);
    tell(&Said::Runs(group));

    let (tx, orders) = mpsc::channel();
    thread::spawn(move || {
        for line in io::stdin().lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    let why = loop {
        if let Some(status) = child.try_wait().map_err(text)? {
            break match (status.code(), status.signal()) {
                (Some(code), _) => format!("{name} ended with code {code}"),
                (_, Some(signal)) => format!("{name} was ended by signal {signal}"),
                _ => format!("{name} ended"),
            };
        }
        if let Err(e) = &noted {
            signal(group, libc::SIGKILL);
            break text(io::Error::new(e.kind(), e.to_string()));
        }
        match orders.recv_timeout(Duration::from_millis(50)).as_deref() {
            Ok("hold") => {
                let still = hold(group as u32);
                if still {
                    signal(group, libc::SIGSTOP);
                }
                tell(&Said::Held(still));
            }
            Ok("release") => signal(group, libc::SIGCONT),
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                // In this order, so that it hears the second as soon as it goes on.
                signal(group, libc::SIGTERM);
                signal(group, libc::SIGCONT);
                exited_within(&mut child, GRACE);
                break "it was stopped".into();
            }
        }
    };
    // What it started and left behind goes too.
    signal(group, libc::SIGKILL);
    let _ = child.wait();
    Ok(why)
}

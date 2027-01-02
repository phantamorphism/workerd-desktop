//! Runs other programs, such as Git and Docker, that never outlive this one. Each one is run by this same program,
//! started again as its keeper: the keeper's stdin closes when this one ends, however that happens, or when
//! someone cancels, and then it kills all that it ran.

use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

type Answer<T> = Result<T, String>;

pub(crate) const TEND: &str = "--cell-host-tend";

/// How many of its last lines to keep, to say what went wrong.
const LAST: usize = 20;
/// How often to look whether it has ended, and how long what it printed last has to arrive after that.
const LOOK: Duration = Duration::from_millis(100);
const REST: Duration = Duration::from_secs(1);

/// Ends what runs with it, and whatever would run with it after that.
#[derive(Default)]
pub struct Cancel {
    told: AtomicBool,
    now: Mutex<Option<ChildStdin>>,
}

impl Cancel {
    pub fn cancel(&self) {
        self.told.store(true, Ordering::SeqCst);
        self.now.lock().unwrap().take();
    }

    pub fn told(&self) -> bool {
        self.told.load(Ordering::SeqCst)
    }

    pub fn check(&self) -> Answer<()> {
        if self.told() { Err("It was cancelled.".into()) } else { Ok(()) }
    }
}

pub struct Done {
    pub ok: bool,
    /// Everything it printed on stdout.
    pub out: String,
    /// The last lines that it printed on either.
    pub last: Vec<String>,
}

pub struct Errand<'a> {
    pub program: &'a str,
    pub args: Vec<OsString>,
    pub dir: &'a Path,
    pub env: &'a [(&'a str, &'a str)],
    pub limit: Duration,
}

impl<'a> Errand<'a> {
    pub fn new(program: &'a str, args: impl IntoIterator<Item = impl AsRef<OsStr>>, dir: &'a Path, limit: Duration) -> Self {
        Self { program, args: args.into_iter().map(|a| a.as_ref().to_owned()).collect(), dir, env: &[], limit }
    }

    /// Runs it to its end, and hands on each line that it prints.
    pub fn run(self, cancel: &Cancel, heard: &dyn Fn(&str)) -> io::Result<Done> {
        let program = std::env::current_exe()?;
        // By its name it could be another one by now, or none, when Cell was built again while it runs.
        let mut command = Command::new(if cfg!(target_os = "linux") { Path::new("/proc/self/exe") } else { &program });
        command.arg0(&program);
        command.arg(TEND).arg(self.program).args(&self.args).current_dir(self.dir);
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        // What the core was told, its token above all, is for the core.
        for (name, _) in std::env::vars_os().filter(|(n, _)| n.to_string_lossy().starts_with("CELL_")) {
            command.env_remove(name);
        }
        // A core that was started from a Git hook would have every Git here work on that repository.
        for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY", "GIT_NAMESPACE"] {
            command.env_remove(name);
        }
        command.envs(self.env.iter().copied());
        let mut keeper = command.spawn()?;
        {
            let mut now = cancel.now.lock().unwrap();
            // Cancelled already, its stdin closes here.
            *now = keeper.stdin.take().filter(|_| !cancel.told());
        }
        let (stdout, stderr) = (keeper.stdout.take().expect("piped"), keeper.stderr.take().expect("piped"));
        // Each line, and whether it came from stdout. What a step leaves running can hold these open for as long as it
        // likes, so nobody waits for the threads that read them.
        let (tell, told) = mpsc::channel::<(bool, Vec<u8>)>();
        for (out, from) in [(true, Box::new(stdout) as Box<dyn Read + Send>), (false, Box::new(stderr))] {
            let tell = tell.clone();
            thread::spawn(move || {
                let mut from = BufReader::new(from);
                let mut bytes = Vec::new();
                while matches!(from.read_until(b'\n', &mut bytes), Ok(n) if n > 0) && tell.send((out, std::mem::take(&mut bytes))).is_ok() {}
            });
        }
        drop(tell);
        let (mut out, mut last) = (String::new(), Vec::new());
        let (end, mut late, mut over) = (Instant::now() + self.limit, false, None);
        loop {
            match told.recv_timeout(LOOK) {
                Ok((from_out, bytes)) => {
                    let text = String::from_utf8_lossy(&bytes);
                    if from_out {
                        out.push_str(&text);
                    }
                    // A program that counts up on one line starts it over each time.
                    let line = scrub(&uncolored(text.trim_end().rsplit('\r').next().unwrap_or_default()));
                    if !line.is_empty() {
                        if last.len() == LAST {
                            last.remove(0);
                        }
                        last.push(line.clone());
                        heard(&line);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            if over.is_none() && keeper.try_wait()?.is_some() {
                over = Some(Instant::now());
            }
            if over.is_some_and(|at| at.elapsed() > REST) {
                break;
            }
            if !late && over.is_none() && Instant::now() > end {
                late = true;
                cancel.now.lock().unwrap().take();
            }
        }
        let status = keeper.wait()?;
        cancel.now.lock().unwrap().take();
        // A shell says the same about what it can't find, and then its own words are better.
        if status.code() == Some(i32::from(NOT_THERE)) && self.program != "sh" && !late {
            return Err(io::ErrorKind::NotFound.into());
        }
        if late {
            last.push(format!("It took longer than {} minutes, so it was stopped.", self.limit.as_secs().div_ceil(60)));
        }
        Ok(Done { ok: status.success() && !late, out, last })
    }
}

/// Takes out what only a terminal understands, such as colours. Some programs print that anywhere.
fn uncolored(line: &str) -> String {
    let mut parts = line.split("\u{1b}[");
    let first = parts.next().unwrap_or_default().to_owned();
    parts.fold(first, |all, part| all + part.trim_start_matches(|c: char| c.is_ascii_digit() || ";?".contains(c)).get(1..).unwrap_or_default())
}

/// Takes what could be a password or a token out of any address in a line. Someone's Git settings can put one there.
pub fn scrub(line: &str) -> String {
    let mut parts = line.split("://");
    let mut all = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let end = part.find(|c: char| c == '/' || c.is_whitespace() || c == '\'' || c == '"').unwrap_or(part.len());
        let start = part[..end].rfind('@').map_or(0, |at| at + 1);
        all.push_str("://");
        all.push_str(&part[start..]);
    }
    all
}

/// What the keeper ends with when there is no such program, as a shell does.
const NOT_THERE: u8 = 127;

/// The keeper. Nothing that it runs can ask for anything in a terminal, since it has none.
pub(crate) fn keep(mut args: impl Iterator<Item = OsString>) -> u8 {
    // SAFETY: plain system calls, with no other thread yet. The core holds signals back, and what runs from here
    // has to hear them.
    unsafe {
        libc::setsid();
        let mut none = std::mem::zeroed();
        libc::sigemptyset(&raw mut none);
        libc::pthread_sigmask(libc::SIG_SETMASK, &raw const none, std::ptr::null_mut());
        // What gets away from its parents comes to this process, rather than to the system's first one.
        #[cfg(target_os = "linux")]
        libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1);
    }
    let Some(program) = args.next() else { return 2 };
    let mut child = match Command::new(program).args(args).stdin(Stdio::null()).process_group(0).spawn() {
        Ok(child) => child,
        Err(e) => {
            eprintln!("{e}");
            return if e.kind() == io::ErrorKind::NotFound { NOT_THERE } else { 126 };
        }
    };
    let group = i32::try_from(child.id()).expect("a process id");
    // SAFETY: a plain system call, on the group that the child leads.
    let kill = move || unsafe { libc::kill(-group, libc::SIGKILL) };
    let ended = Arc::new(Mutex::new(false));
    let seen = ended.clone();
    thread::spawn(move || {
        let _ = io::stdin().read_to_end(&mut Vec::new());
        // Once it's been waited for, its number could be someone else's.
        if !*seen.lock().unwrap() {
            kill();
        }
    });
    // Waits without collecting it, so that the group keeps its number until what's left in it is gone too.
    // SAFETY: a plain system call that fills in a struct which lives here.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        while libc::waitid(libc::P_PID, child.id(), &raw mut info, libc::WEXITED | libc::WNOWAIT) < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {}
    }
    let mut ended = ended.lock().unwrap();
    kill();
    *ended = true;
    let status = child.wait();
    #[cfg(target_os = "linux")]
    end_strays();
    match status {
        // One that someone killed didn't do what it should.
        Ok(status) => status.code().and_then(|c| u8::try_from(c).ok()).unwrap_or(if status.signal().is_some() { 137 } else { 1 }),
        Err(_) => 1,
    }
}

/// Ends what left the group that the child led, such as a server that a build step put in the background.
#[cfg(target_os = "linux")]
fn end_strays() {
    let me = std::process::id();
    let parent = |pid: i32| -> Option<u32> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // Its name is in brackets, and can have anything in it.
        stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
    };
    for _ in 0..1000 {
        let mine: Vec<i32> = std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).filter(|pid| parent(*pid) == Some(me)).collect();
        if mine.is_empty() {
            return;
        }
        for pid in mine {
            // SAFETY: plain system calls on a child of this process that hasn't been waited for. What it started
            // comes here next.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
                libc::waitpid(pid, std::ptr::null_mut(), 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_taken_out() {
        assert_eq!(uncolored("\u{1b}[34m==>\u{1b}[0m \u{1b}[1;32mPouring\u{1b}[39m it"), "==> Pouring it");
        assert_eq!(uncolored("plain [34m"), "plain [34m");
        assert_eq!(uncolored("\u{1b}[34"), "");
    }

    #[test]
    fn no_password_is_passed_on() {
        assert_eq!(scrub("fatal: unable to access 'https://me:ghp_x@github.com/a/b.git/': 403"), "fatal: unable to access 'https://github.com/a/b.git/': 403");
        assert_eq!(scrub("https://ghp_x@h and ssh://git@h/a@b"), "https://h and ssh://h/a@b");
        assert_eq!(scrub("git@github.com: Permission denied"), "git@github.com: Permission denied");
    }
}

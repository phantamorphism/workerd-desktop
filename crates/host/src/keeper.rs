//! Holds a program that belongs to the whole of Cell and not to an app, such as a tunnel. As with a job, it has a
//! keeper: this same program in another role, which ends it when its host goes away for whatever reason.

use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead, BufReader, PipeReader, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use std::{env, thread};

use crate::jobs::{end, signal};

const HOLD: &str = "--cell-host-keeper";

/// Ends a held program, from any thread.
#[derive(Clone)]
pub struct Stop(Arc<Mutex<Option<ChildStdin>>>);

impl Stop {
    pub fn now(&self) {
        drop(self.0.lock().unwrap().take());
    }
}

/// What a program says, line by line. It ends when the program has, with everything that it started.
pub struct Lines(BufReader<PipeReader>);

impl Iterator for Lines {
    type Item = String;

    fn next(&mut self) -> Option<String> {
        let mut line = Vec::new();
        match self.0.read_until(b'\n', &mut line) {
            Ok(1..) => Some(String::from_utf8_lossy(&line).trim_end().to_owned()),
            _ => None,
        }
    }
}

/// Starts a program. What it prints, on stdout and stderr, comes in one stream.
pub fn start(program: &Path, args: &[String], vars: &[(&str, &str)]) -> Result<(Stop, Lines), String> {
    let (says, to) = io::pipe().map_err(|e| e.to_string())?;
    let mut keeper = Command::new(env::current_exe().map_err(|e| e.to_string())?)
        .arg(HOLD)
        .arg(program)
        .args(args)
        .envs(vars.iter().copied())
        // Ctrl-C in a terminal is for the host, which then ends this.
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::from(to.try_clone().map_err(|e| e.to_string())?))
        .stderr(Stdio::from(to))
        .spawn()
        .map_err(|e| e.to_string())?;
    let stop = Stop(Arc::new(Mutex::new(keeper.stdin.take())));
    let mut lines = Lines(BufReader::new(says));
    // The keeper's own first line says what it started.
    let first = lines.next().unwrap_or_default();
    let Some(group) = first.strip_prefix("started ").and_then(|n| n.parse::<i32>().ok()) else {
        let _ = keeper.wait();
        return Err(first);
    };
    thread::spawn(move || {
        // A keeper that was killed couldn't end its program, and as long as that lives its group has its id.
        if !keeper.wait().is_ok_and(|status| status.code().is_some()) {
            signal(group, libc::SIGKILL);
        }
    });
    Ok((stop, lines))
}

pub(crate) fn is_keeper(arg: Option<&OsStr>) -> bool {
    arg == Some(OsStr::new(HOLD))
}

/// The whole life of a keeper.
pub(crate) fn keep(mut args: impl Iterator<Item = OsString>) {
    let program = args.next().unwrap_or_default();
    let mut command = Command::new(&program);
    for (name, _) in env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("CELL_")) {
        command.env_remove(name);
    }
    command.args(args).stdin(Stdio::null()).process_group(0);
    #[cfg(target_os = "linux")]
    // SAFETY: prctl is safe to call between fork and exec. If even the keeper is killed, the program goes with it.
    unsafe {
        command.pre_exec(|| if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 { Err(io::Error::last_os_error()) } else { Ok(()) });
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => return println!("{}: {e}", program.display()),
    };
    let group = child.id() as i32;
    let _ = writeln!(io::stdout(), "started {group}");
    let (tx, gone) = mpsc::channel::<()>();
    thread::spawn(move || {
        let _tx = tx;
        let _ = io::copy(&mut io::stdin(), &mut io::sink());
    });
    while matches!(child.try_wait(), Ok(None)) {
        if let Err(mpsc::RecvTimeoutError::Disconnected) = gone.recv_timeout(Duration::from_millis(50)) {
            break;
        }
    }
    end(&mut child, group);
}

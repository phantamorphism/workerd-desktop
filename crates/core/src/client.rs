//! How other programs of this user's reach the core: over the socket that its data folder names.

use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use cell_host::KEPT;
use serde::{Deserialize, Serialize};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::serve::is_held;
use crate::update::{repo_of, settle};
use crate::{Answer, Event, Hello};

/// The file in the data folder that says where the core answers.
pub const FOUND: &str = "core.json";

#[derive(Serialize, Deserialize)]
pub(crate) struct Found {
    pub socket: PathBuf,
    pub pid: u32,
}

/// Tells one build of a program from another, so that an update takes the place of what still runs.
pub fn build_of(program: &Path) -> Answer<String> {
    let at = |e: io::Error| format!("{}: {e}", program.display());
    let file = fs::metadata(program).map_err(at)?;
    let made = file.modified().map_err(at)?.duration_since(UNIX_EPOCH).unwrap_or_default();
    Ok(format!("{}-{}", made.as_nanos(), file.len()))
}

#[derive(Debug, Clone)]
pub struct Client {
    socket: PathBuf,
}

/// An answer, and the last event that came before it.
pub struct Said {
    pub n: u64,
    pub json: bool,
    pub body: Vec<u8>,
}

impl Client {
    /// The core that runs with this data, if there is one.
    pub fn find(data: &Path) -> Option<Self> {
        let found: Found = serde_json::from_slice(&fs::read(data.join(FOUND)).ok()?).ok()?;
        UnixStream::connect(&found.socket).ok()?;
        Some(Self { socket: found.socket })
    }

    /// The core that runs with this data, or a new one that goes on by itself. One of another build gives way
    /// to `program`, and its apps start again. When that one is from another folder, `instead` is asked first.
    pub fn find_or_start(data: &Path, program: &Path, instead: impl FnOnce(&str) -> bool) -> Answer<Self> {
        let Some(running) = Self::find(data) else { return Self::start(data, program, &HashMap::new(), &[]) };
        let hello: Hello = running.ask("hello", json!({}))?;
        if hello.build == build_of(program)? {
            return Ok(running);
        }
        let folder = |p: &Path| p.parent().map(Path::to_owned).unwrap_or_default();
        // What a clone built and the versions that it keeps are one Cell.
        let home = |p: &Path| repo_of(p).unwrap_or_else(|| folder(p));
        if let Some(from) = hello.program.as_deref().filter(|p| home(p) != home(program)).map(folder) {
            let other = format!("Cell runs already, from {}. This one is in {}.", from.display(), folder(program).display());
            if !instead(&other) {
                return Err(format!("{other} To use this one, run `cell stop` first. To have both, give this one data of its own with --data."));
            }
        }
        // Before the one that works has to go.
        let mut check = Command::new(program);
        settle(&mut check, program);
        let checked = check.arg("check").env("CELL_DATA", data).output().map_err(|e| format!("{}: {e}", program.display()))?;
        if !checked.status.success() {
            return Err(format!("This Cell can't start, so the one that runs goes on. {}", String::from_utf8_lossy(&checked.stderr).trim()));
        }
        eprintln!("Cell has changed since its core started, so that starts again.");
        // The new one does what the old one did.
        let mut env = hello.hand_on();
        let apps = running.up()?;
        crate::patience::during(&running, false, false, || running.quit(data, false))?;
        let started = Self::start_after(data, program, &env, &apps).map(|(core, said)| {
            said.inspect(|said| eprintln!("{said}"));
            core
        });
        started.map_err(|problem| {
            // The old one is still there only when the new one is somewhere else.
            let Some(old) = hello.program.filter(|p| build_of(p).is_ok_and(|build| build == hello.build)) else { return problem };
            env.extend([("CELL_WORKERD", hello.workerd.to_string_lossy().into_owned()), ("CELL_ESBUILD", hello.esbuild.to_string_lossy().into_owned())]);
            match Self::start_after(data, &old, &env, &apps) {
                Ok(_) => format!("{problem} The one before runs again."),
                Err(_) => problem,
            }
        })
    }

    /// Ends it, and waits until it has let go of its data. Until then no other core can start with that.
    /// With `now` it waits for no app that's in the middle of something.
    pub fn quit(&self, data: &Path, now: bool) -> Answer<()> {
        let said = self.ask::<Value>("quit", json!({ "now": now }));
        if said.as_ref().is_err_and(|e| e == KEPT) {
            return said.map(drop);
        }
        // Any other error is from one that ended before it could answer, or that doesn't end at all.
        let end = Instant::now() + Duration::from_secs(60);
        while is_held(data) {
            if Instant::now() > end {
                return Err(said.err().unwrap_or_else(|| "Cell didn't stop".into()));
            }
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    /// The folders of the apps that run, or that are about to start again.
    pub(crate) fn up(&self) -> Answer<Vec<PathBuf>> {
        #[derive(Deserialize)]
        struct Listed {
            dir: PathBuf,
            status: Value,
        }
        let up = |status: &Value| matches!(status["state"].as_str(), Some("running" | "starting")) || status["again"].is_i64();
        Ok(self.ask::<Vec<Listed>>("apps", json!({}))?.into_iter().filter(|app| up(&app.status)).map(|app| app.dir).collect())
    }

    /// Starts one in place of another, as `start` does. Its address for a browser can be someone else's by now, and then it
    /// starts without one. That's better than none at all. Gives back what there is to say about it, too.
    pub(crate) fn start_after(data: &Path, program: &Path, env: &HashMap<&str, String>, apps: &[PathBuf]) -> Answer<(Self, Option<String>)> {
        let why = match Self::start(data, program, env, apps) {
            Ok(core) => return Ok((core, None)),
            Err(e) => e,
        };
        if !env.contains_key("CELL_PORT") {
            return Err(why);
        }
        // Empty, and not left out, since this process may have been started with them itself.
        let mut less = env.clone();
        less.extend(["CELL_PORT", "CELL_LISTEN"].map(|name| (name, String::new())));
        // The first error says more about one that can't start either way.
        Self::start(data, program, &less, apps).map(|core| (core, Some("It couldn't keep its address for a browser. Open in a browser gives it a new one.".into()))).map_err(|_| why)
    }

    pub(crate) fn start(data: &Path, program: &Path, env: &HashMap<&str, String>, apps: &[PathBuf]) -> Answer<Self> {
        let log = fs::create_dir_all(data).and_then(|()| fs::File::create(data.join("core.log"))).map_err(|e| format!("{}: {e}", data.display()))?;
        let mut start = Command::new(program);
        start.arg("serve-apart").args(apps).envs(env).current_dir("/").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(log);
        settle(&mut start, program);
        if std::env::var_os("CELL_DATA").is_some() {
            // It may have been named from this folder, and the core starts in another.
            start.env("CELL_DATA", data);
        }
        // A session of its own, so that neither a closed terminal nor Ctrl-C in it ends the core.
        // SAFETY: setsid is safe to call between fork and exec.
        unsafe { start.pre_exec(|| if libc::setsid() < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }) };
        let mut core = start.spawn().map_err(|e| format!("{}: {e}", program.display()))?;
        let mut first = String::new();
        BufReader::new(core.stdout.take().expect("piped")).read_line(&mut first).map_err(|e| e.to_string())?;
        match serde_json::from_str::<Answer<()>>(&first) {
            Ok(Ok(())) => {}
            // Two that start at once: the other one was first.
            Ok(Err(e)) => return Self::find(data).ok_or(e),
            Err(_) => return Err(format!("Cell's core ended before it was ready. {} says more.", data.join("core.log").display())),
        }
        Self::find(data).ok_or_else(|| "Cell's core doesn't answer".into())
    }

    fn send(&self, method: &str, path: &str, body: &[u8]) -> io::Result<(u16, HashMap<String, String>, BufReader<UnixStream>)> {
        let mut to = UnixStream::connect(&self.socket)?;
        write!(to, "{method} {path} HTTP/1.1\r\nHost: cell\r\nContent-Length: {}\r\n\r\n", body.len())?;
        to.write_all(body)?;
        let mut from = BufReader::new(to);
        let mut line = String::new();
        from.read_line(&mut line)?;
        let status = line.split(' ').nth(1).and_then(|s| s.parse().ok()).ok_or(io::ErrorKind::UnexpectedEof)?;
        let mut headers = HashMap::new();
        loop {
            line.clear();
            from.read_line(&mut line)?;
            match line.trim_end().split_once(": ") {
                Some((name, value)) => drop(headers.insert(name.to_ascii_lowercase(), value.to_owned())),
                None => return Ok((status, headers, from)),
            }
        }
    }

    /// Runs a command, and gives back what the core says as it is.
    pub fn say(&self, command: &str, args: &Value) -> Answer<Said> {
        let gone = |e: io::Error| format!("Cell's core doesn't answer: {e}");
        let (status, headers, mut from) = self.send("POST", &format!("/api/{command}"), args.to_string().as_bytes()).map_err(gone)?;
        let mut body = Vec::new();
        from.read_to_end(&mut body).map_err(gone)?;
        if status != 200 {
            return Err(serde_json::from_slice(&body).unwrap_or_else(|_| String::from_utf8_lossy(&body).into_owned()));
        }
        let n = headers.get("x-cell-event").and_then(|n| n.parse().ok()).unwrap_or(0);
        Ok(Said { n, json: headers.get("content-type").is_some_and(|t| t == "application/json"), body })
    }

    pub fn ask<T: DeserializeOwned>(&self, command: &str, args: Value) -> Answer<T> {
        serde_json::from_slice(&self.say(command, &args)?.body).map_err(|e| format!("{command}: {e}"))
    }

    /// What happens from now on. While someone hears this, the core doesn't end by itself.
    pub fn watch(&self) -> Answer<impl Iterator<Item = Event> + Send + use<>> {
        let (status, _, from) = self.send("GET", "/api/events", b"").map_err(|e| e.to_string())?;
        if status != 200 {
            return Err(format!("Cell's core says {status}"));
        }
        Ok(from.lines().map_while(Result::ok).filter_map(|line| serde_json::from_str(&line).ok()))
    }

    /// What happens from now on, for the desktop window. Nothing when there is one already.
    pub fn watch_as_window(&self) -> Answer<Option<impl Iterator<Item = Event> + Send + use<>>> {
        let (status, _, from) = self.send("GET", "/api/events?window", b"").map_err(|e| e.to_string())?;
        match status {
            200 => Ok(Some(from.lines().map_while(Result::ok).filter_map(|line| serde_json::from_str(&line).ok()))),
            409 => Ok(None),
            _ => Err(format!("Cell's core says {status}")),
        }
    }
}

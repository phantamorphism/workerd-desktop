//! How other programs of this user's reach the core: over the socket that its data folder names.

use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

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

    /// The core that runs with this data, or a new one that goes on by itself. One of another build gives
    /// way to `program`, and its apps start again.
    pub fn find_or_start(data: &Path, program: &Path) -> Answer<Self> {
        let mut env = HashMap::new();
        if let Some(client) = Self::find(data) {
            let hello: Hello = client.ask("hello", json!({}))?;
            if hello.build == build_of(program)? {
                return Ok(client);
            }
            eprintln!("Cell has changed since its core started, so that starts again.");
            // The new one does what the old one did.
            if let Some(at) = hello.listens {
                env.extend([("CELL_LISTEN", at.ip().to_string()), ("CELL_PORT", at.port().to_string())]);
            }
            if let Some(name) = hello.name {
                env.insert("CELL_NAME", name);
            }
            if hello.kept {
                env.insert("CELL_KEEP", "1".into());
            }
            client.ask::<Value>("quit", json!({}))?;
        }
        if std::env::var_os("CELL_DATA").is_some() {
            // It may have been named from this folder, and the core starts in another.
            env.insert("CELL_DATA", data.to_string_lossy().into_owned());
        }
        let log = fs::create_dir_all(data).and_then(|()| fs::File::create(data.join("core.log"))).map_err(|e| format!("{}: {e}", data.display()))?;
        let mut start = Command::new(program);
        start.arg("serve-apart").envs(env).current_dir("/").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(log);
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

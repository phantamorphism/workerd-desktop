//! The program that brings calls from the internet to a door: Tailscale's or Cloudflare's. It runs for as long as
//! something is shared, and never longer than Cell. Neither program's own settings are changed.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cell_host::keeper::{self, Lines, Stop};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Answer, replace};

/// The ports that Tailscale lets in from the internet.
pub const PORTS: [u16; 3] = [443, 8443, 10000];
const LONGEST_PAUSE: Duration = Duration::from_secs(5 * 60);
/// How long a tunnel has to stay up before its next fall counts as the first.
const STEADY: Duration = Duration::from_secs(60);
const PATIENCE: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Way {
    #[default]
    Tailscale,
    Cloudflare,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum State {
    Starting,
    Up,
    /// There is something to do first, at this address of the tunnel's own company.
    Asks { text: String, link: String },
    /// It tries again by itself, unless this is final.
    Failed { reason: String, last: bool },
}

/// Why a tunnel doesn't run.
struct Why {
    reason: String,
    /// Whether trying again is no use, or no good.
    last: bool,
}

impl<T: Into<String>> From<T> for Why {
    fn from(reason: T) -> Self {
        Self { reason: reason.into(), last: false }
    }
}

/// What a tunnel is to do. When that changes, another one takes its place.
#[derive(Debug, Clone, PartialEq)]
pub enum Task {
    /// One port of this computer's name at Tailscale, and the door behind it.
    Tailscale { port: u16, door: u16 },
    /// A tunnel that its owner made, and the door behind each name.
    Cloudflare { tunnel: String, names: Vec<(String, u16)>, config: PathBuf },
}

struct Now {
    state: State,
    /// This computer's name at Tailscale, once that's known.
    name: Option<String>,
    stop: Option<Stop>,
    over: bool,
}

struct Shared {
    now: Mutex<Now>,
    changed: Condvar,
    tell: Box<dyn Fn() + Send + Sync>,
}

/// Dropping it ends the program, and waits for that.
pub struct Tunnel {
    pub task: Task,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Tunnel {
    pub fn start(task: Task, tell: impl Fn() + Send + Sync + 'static) -> Self {
        let now = Now { state: State::Starting, name: None, stop: None, over: false };
        let shared = Arc::new(Shared { now: Mutex::new(now), changed: Condvar::new(), tell: Box::new(tell) });
        let (to, what) = (shared.clone(), task.clone());
        Self { task, shared, thread: Some(thread::spawn(move || to.live(&what))) }
    }

    pub fn state(&self) -> State {
        self.shared.now.lock().unwrap().state.clone()
    }

    pub fn name(&self) -> Option<String> {
        self.shared.now.lock().unwrap().name.clone()
    }

    /// Ends the program, without waiting.
    pub fn end(&self) {
        let mut now = self.shared.now.lock().unwrap();
        now.over = true;
        if let Some(stop) = &now.stop {
            stop.now();
        }
        self.shared.changed.notify_all();
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.end();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Shared {
    fn set(&self, state: State) {
        let mut now = self.now.lock().unwrap();
        if now.state != state {
            now.state = state;
            drop(now);
            (self.tell)();
        }
    }

    fn live(&self, task: &Task) {
        let mut falls = 0;
        loop {
            let began = Instant::now();
            let said = self.run(task);
            if self.now.lock().unwrap().over {
                return;
            }
            if began.elapsed() > STEADY {
                falls = 0;
            }
            // Something to do first stays on show until a later try goes through.
            let asks = matches!(self.now.lock().unwrap().state, State::Asks { .. });
            let last = match said {
                Err(Why { reason, last }) => {
                    self.set(State::Failed { reason, last });
                    last
                }
                Ok(()) => {
                    if !asks {
                        self.set(State::Failed { reason: "the tunnel's program ended".into(), last: false });
                    }
                    false
                }
            };
            let pause = if asks { PATIENCE } else { Duration::from_secs(5 << falls.min(6)).min(LONGEST_PAUSE) };
            falls += 1;
            let now = self.now.lock().unwrap();
            if last {
                drop(self.changed.wait_while(now, |now| !now.over).unwrap());
                return;
            }
            if self.changed.wait_timeout_while(now, pause, |now| !now.over).unwrap().0.over {
                return;
            }
        }
    }

    /// Starts a program that ends with this tunnel, however far it has come.
    fn keep(&self, program: &Path, args: &[String], vars: &[(&str, &str)]) -> Answer<(Stop, Lines)> {
        let (stop, lines) = keeper::start(program, args, vars)?;
        let mut now = self.now.lock().unwrap();
        if now.over {
            stop.now();
        }
        now.stop = Some(stop.clone());
        Ok((stop, lines))
    }

    /// What a program prints, unless it takes too long.
    fn ask(&self, program: &Path, args: &[&str]) -> Answer<String> {
        let args: Vec<_> = args.iter().map(|a| (*a).to_owned()).collect();
        let (stop, lines) = self.keep(program, &args, &[("TAILSCALE_BE_CLI", "1")])?;
        let (done, wait) = mpsc::channel::<()>();
        thread::spawn(move || {
            if wait.recv_timeout(PATIENCE) == Err(mpsc::RecvTimeoutError::Timeout) {
                stop.now();
            }
        });
        let said = lines.collect::<Vec<_>>().join("\n");
        drop(done);
        Ok(said)
    }

    /// Runs the program once, until it ends. An error is why it's of no use.
    fn run(&self, task: &Task) -> Result<(), Why> {
        let (program, args, vars) = match task {
            Task::Tailscale { port, door } => {
                let program = find("CELL_TAILSCALE", "tailscale", &["/Applications/Tailscale.app/Contents/MacOS/Tailscale"])
                    .ok_or("Tailscale isn't on this computer. Install it from tailscale.com and sign in")?;
                let name = tailscale_name(&self.ask(&program, &["status", "--json", "--peers=false"])?)?;
                self.now.lock().unwrap().name = Some(name);
                // Without --bg it's Tailscale's only for as long as this runs, and it can't take a port that's in use.
                (program, vec!["funnel".into(), format!("--https={port}"), format!("http://127.0.0.1:{door}")], vec![("TAILSCALE_BE_CLI", "1")])
            }
            Task::Cloudflare { tunnel, names, config } => {
                let program = find("CELL_CLOUDFLARED", "cloudflared", &[]).ok_or("cloudflared isn't on this computer. On a Mac: brew install cloudflared")?;
                // A token from someone's shell would have Cloudflare say where the tunnel leads, and not this file. What
                // it logs says when that happens anyway.
                replace(config, cloudflare(tunnel, names).to_string().as_bytes())?;
                (program, vec!["tunnel".into(), "--config".into(), config.to_string_lossy().into_owned(), "run".into()], vec![("TUNNEL_TOKEN", ""), ("TUNNEL_TOKEN_FILE", ""), ("TUNNEL_LOGLEVEL", "info")])
            }
        };
        let (stop, lines) = self.keep(&program, &args, &vars)?;
        let (mut last, mut before) = (VecDeque::new(), Vec::new());
        for line in lines {
            match task {
                Task::Tailscale { .. } => {
                    let word = line.trim();
                    if word.starts_with("Available on the internet") {
                        self.set(State::Up);
                    } else if word.starts_with("https://login.tailscale.com/") && !word.contains(char::is_whitespace) {
                        self.set(State::Asks { text: before.join(" "), link: word.into() });
                    } else if !word.is_empty() {
                        before.push(word.to_owned());
                    }
                }
                Task::Cloudflare { .. } => {
                    if line.contains("Registered tunnel connection") {
                        self.set(State::Up);
                    } else if line.contains("Updated to new configuration") {
                        // Where the tunnel leads is for this computer to say, or it could lead to anything on it.
                        stop.now();
                        return Err(Why {
                            reason: "Its settings at Cloudflare took the place of Cell's, so Cell stopped it. Make a tunnel with `cloudflared tunnel create`, and not in Cloudflare's dashboard.".into(),
                            last: true,
                        });
                    }
                }
            }
            if !line.trim().is_empty() {
                last.push_back(line);
                if last.len() > 4 {
                    last.pop_front();
                }
            }
        }
        let now = self.now.lock().unwrap();
        match now.state {
            State::Asks { .. } => Ok(()),
            _ if last.is_empty() => Ok(()),
            _ => Err(last.into_iter().collect::<Vec<_>>().join("\n").into()),
        }
    }
}

/// A program by its name, also where a Mac's login or the Dock doesn't look.
fn find(variable: &str, name: &str, more: &[&str]) -> Option<PathBuf> {
    if let Some(named) = std::env::var_os(variable).filter(|v| !v.is_empty()) {
        return Some(named.into());
    }
    let path = std::env::var_os("PATH").unwrap_or_else(OsString::new);
    let usual = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from);
    let mut all = std::env::split_paths(&path).filter(|dir| dir.is_absolute()).chain(usual).map(|dir| dir.join(name)).chain(more.iter().map(PathBuf::from));
    all.find(|p| p.is_file())
}

/// The JSON in what a program prints. It can have a warning before it or after it.
fn json_in(said: &str) -> Option<Value> {
    let from = if said.starts_with('{') { 0 } else { said.find("\n{")? + 1 };
    serde_json::Deserializer::from_str(&said[from..]).into_iter().next()?.ok()
}

/// This computer's name on the internet, if Tailscale is on.
fn tailscale_name(said: &str) -> Answer<String> {
    let Some(status) = json_in(said) else {
        return Err(if said.trim().is_empty() { "Tailscale doesn't answer".into() } else { said.trim().to_owned() });
    };
    match status["BackendState"].as_str() {
        Some("Running") => {}
        Some("NeedsLogin") => return Err("Tailscale is signed out. Sign in to it first".into()),
        Some("Stopped") => return Err("Tailscale is off. Turn it on first".into()),
        other => return Err(format!("Tailscale isn't ready: {}", other.unwrap_or("it doesn't say why"))),
    }
    let name = status["Self"]["DNSName"].as_str().unwrap_or("").trim_end_matches('.').to_ascii_lowercase();
    if is_host(&name) { Ok(name) } else { Err("this computer has no name at Tailscale. Turn on MagicDNS there".into()) }
}

/// A whole name on the internet, like `notes.example.com`.
pub fn is_host(name: &str) -> bool {
    name.len() <= 253 && name.contains('.') && name.split('.').all(|p| !p.is_empty() && p.len() <= 63 && !p.starts_with('-') && !p.ends_with('-') && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
}

/// A tunnel's name or id at Cloudflare.
pub fn is_tunnel(name: &str) -> bool {
    name.len() <= 100 && name.starts_with(|c: char| c.is_ascii_alphanumeric()) && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

/// cloudflared's settings. It reads YAML, and JSON is that too.
fn cloudflare(tunnel: &str, names: &[(String, u16)]) -> Value {
    let mut rules: Vec<_> = names.iter().map(|(name, door)| json!({ "hostname": name, "service": format!("http://127.0.0.1:{door}") })).collect();
    rules.push(json!({ "service": "http_status:404" }));
    json!({ "tunnel": tunnel, "no-autoupdate": true, "management-diagnostics": false, "ingress": rules })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_names_and_nothing_else() {
        for (name, yes) in [("notes.example.com", true), ("mac.tail1234.ts.net", true), ("localhost", false), ("a..b", false), ("-a.b", false), ("a.b/c", false), ("A.b", false), ("a.b:1", false), ("", false)] {
            assert_eq!(is_host(name), yes, "{name}");
        }
        assert!(is_tunnel("cell") && is_tunnel("6ff42ae2-765d-4adf-8112-31c55c1551ef") && !is_tunnel("--token") && !is_tunnel("a b") && !is_tunnel(""));
    }

    #[test]
    fn a_warning_doesn_t_hide_tailscale_s_name() {
        let status = r#"{ "BackendState": "Running", "Self": { "DNSName": "Mac.tail1234.ts.net." } }"#;
        for said in [status.to_owned(), format!("Warning: {{}} client version\n{status}\n# Health check:\n")] {
            assert_eq!(tailscale_name(&said).as_deref(), Ok("mac.tail1234.ts.net"));
        }
        assert_eq!(tailscale_name("failed to connect to local tailscaled").unwrap_err(), "failed to connect to local tailscaled");
        assert!(tailscale_name("").is_err() && tailscale_name("{").is_err());
    }

    #[test]
    fn a_cloudflare_tunnel_leads_to_the_doors_and_nowhere_else() {
        let rules = cloudflare("cell", &[("a.example.com".into(), 1), ("b.example.com".into(), 2)])["ingress"].clone();
        assert_eq!(rules, json!([{ "hostname": "a.example.com", "service": "http://127.0.0.1:1" }, { "hostname": "b.example.com", "service": "http://127.0.0.1:2" }, { "service": "http_status:404" }]));
    }
}

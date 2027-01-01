//! Gets the programs that an app needs, once someone agreed to how. Which way that is, `cell_host::programs` says.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use cell_host::config::FILE;
use cell_host::programs::{self, Found, Step};
use cell_host::{App, random_hex};
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig};

use crate::apps::{folder, plain};
use cell_host::tend::{Cancel, Errand};
use crate::{Answer, Core};

/// How long a command can take to install a program.
const INSTALL: Duration = Duration::from_secs(60 * 60);
/// The most that a download can be.
const LARGEST: u64 = 4 << 30;
/// How long a download can be silent.
const QUIET: Duration = Duration::from_secs(60);
/// What's on its way is in a folder that starts like this. One that's this old was left by something that was killed.
const NEW: &str = ".new-";
const OLD: Duration = Duration::from_secs(24 * 60 * 60);

/// A program that an app needs and that isn't on this computer yet.
#[derive(Debug, Serialize)]
pub struct Needed {
    pub program: String,
    /// What gets it.
    pub step: Option<Step>,
    /// Or why nothing does.
    pub why: Option<String>,
    /// Whether the app says how to get it, and so can't start without it.
    pub sure: bool,
}

pub fn needs(app: &App, dir: &Path) -> Vec<Needed> {
    let all = programs::look(app, dir).unwrap_or_default();
    all.into_iter().filter_map(|(program, found)| {
        let (step, why) = match found {
            Found::Here(_) => return None,
            Found::Get(step) => (Some(step), None),
            Found::No(why) => (None, Some(plain(&why))),
        };
        Some(Needed { sure: app.programs.contains_key(&program), program: plain(&program), step, why })
    }).collect()
}

/// A step in words, for a list of what an app does here.
pub fn words(step: &Step) -> String {
    match step {
        Step::Download { program, url, .. } => format!("It needs {program}, which Cell downloads from {url} and checks"),
        Step::Run { program, command } => format!("It needs {program}, and this installs it on your computer: {command}"),
    }
}

/// Whoever stays on the line hears how far it is, at most this often.
struct Told<'a> {
    tell: &'a dyn Fn(&str),
    total: Option<u64>,
    tenth: u64,
}

impl Told<'_> {
    fn at(&mut self, bytes: u64) {
        let (mb, each) = (|n: u64| n.div_ceil(1_000_000), self.total.map_or(20_000_000, |t| t.div_ceil(10)).max(1_000_000));
        if bytes / each > self.tenth {
            self.tenth = bytes / each;
            (self.tell)(&match self.total {
                Some(total) => format!("{} of {} MB", mb(bytes).min(mb(total)), mb(total)),
                None => format!("{} MB", mb(bytes)),
            });
        }
    }
}

fn fetch(url: &str, to: &Path, cancel: &Cancel, tell: &dyn Fn(&str)) -> Answer<String> {
    // As the system trusts them, so that a company's own ones count too.
    let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build();
    let agent: Agent = Agent::config_builder().tls_config(tls).timeout_connect(Some(Duration::from_secs(20))).timeout_recv_response(Some(Duration::from_secs(60))).build().into();
    let answer = agent.get(url).call().map_err(|e| format!("{url} can't be fetched: {e}"))?;
    let total = answer.headers().get("content-length").and_then(|l| l.to_str().ok()?.parse().ok());
    // Apart, so that a server that says nothing more doesn't keep anyone who wants to cancel.
    let (pass, pieces) = mpsc::sync_channel(16);
    let mut from = answer.into_body().into_reader().take(LARGEST);
    thread::spawn(move || loop {
        let mut piece = vec![0; 1 << 16];
        let got = from.read(&mut piece).map(|n| { piece.truncate(n); piece });
        let last = got.as_ref().map_or(true, Vec::is_empty);
        if pass.send(got).is_err() || last {
            return;
        }
    });
    let mut file = File::create(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let (mut sum, mut bytes, mut told, mut heard) = (Sha256::new(), 0, Told { tell, total, tenth: 0 }, Instant::now());
    loop {
        cancel.check()?;
        let piece = match pieces.recv_timeout(Duration::from_millis(100)) {
            Ok(piece) => piece.map_err(|e| format!("{url} stopped halfway: {e}"))?,
            Err(_) if heard.elapsed() > QUIET => return Err(format!("{url} stopped halfway.")),
            Err(_) => continue,
        };
        if piece.is_empty() {
            return Ok(sum.finalize().iter().map(|b| format!("{b:02x}")).collect());
        }
        heard = Instant::now();
        sum.update(&piece);
        file.write_all(&piece).map_err(|e| format!("{}: {e}", to.display()))?;
        bytes += piece.len() as u64;
        told.at(bytes);
    }
}

fn download(program: &str, url: &str, sha256: &str, file: Option<&str>, folder: &Path, cancel: &Cancel, tell: &dyn Fn(&str)) -> Answer<()> {
    let room = folder.join(format!("{NEW}{}", &random_hex()?[..12]));
    let (got, out) = (room.join("download"), room.join("out"));
    let at = |e: std::io::Error| format!("{}: {e}", room.display());
    fs::create_dir_all(&out).map_err(at)?;
    let done = (|| {
        tell(url);
        let sum = fetch(url, &got, cancel, tell)?;
        if sum != sha256 {
            return Err(format!("What came from {url} isn't what the app expects, so it was thrown away. Its checksum is {sum}, and {FILE} says {sha256}."));
        }
        let it = match file {
            None => {
                let it = out.join(program);
                fs::rename(&got, &it).map_err(at)?;
                it
            }
            Some(file) => {
                let unpacked = Errand::new("tar", ["--no-same-owner".as_ref(), "-xf".as_ref(), got.as_os_str(), "-C".as_ref(), out.as_os_str()], &room, INSTALL).run(cancel, &|_| {}).map_err(|e| format!("tar, which unpacks it: {e}"))?;
                cancel.check()?;
                if !unpacked.ok {
                    return Err(format!("{url} can't be unpacked.\n\n{}", unpacked.last.join("\n")));
                }
                out.join(file)
            }
        };
        if !it.is_file() {
            return Err(format!("There's no {} in {url}.", file.unwrap_or(program)));
        }
        fs::set_permissions(&it, fs::Permissions::from_mode(0o755)).map_err(at)?;
        let home = folder.join(sha256);
        // Another one may have been quicker, and it's the same.
        if programs::place(folder, sha256, file, program).is_file() {
            return Ok(());
        }
        let _ = fs::remove_dir_all(&home);
        fs::rename(&out, &home).map_err(at)
    })();
    let _ = fs::remove_dir_all(&room);
    done
}

/// Runs the command that installs a program. Nobody can type anything into it, and it gets no password.
fn run(app: &App, dir: &Path, program: &str, command: &str, folder: &Path, cancel: &Cancel, tell: &dyn Fn(&str)) -> Answer<()> {
    tell(command);
    let path = programs::path();
    let env = [("PATH", path.as_str()), ("NONINTERACTIVE", "1"), ("SUDO_ASKPASS", "/usr/bin/false")];
    let done = Errand { env: &env, ..Errand::new("sh", ["-c", command], dir, INSTALL) }.run(cancel, tell).map_err(|e| format!("{command}: {e}"))?;
    cancel.check()?;
    let said = done.last.join("\n");
    if !done.ok {
        let asks = ["sudo", "password"].iter().any(|w| said.to_lowercase().contains(w));
        let hint = if asks { " It seems to want an administrator's password, which Cell doesn't give to anything. If you trust it, run it in a terminal yourself, and try this again." } else { "" };
        return Err(format!("`{command}` didn't work, so {} isn't ready.{hint}\n\n{said}", app.name));
    }
    programs::note(folder, &app.id, Some((program, command)))
}

/// Does what an app needs before it can start. `agreed` is what someone saw and said yes to, and nothing else is done.
pub fn get(app: &App, dir: &Path, agreed: &[Step], cancel: &Cancel, tell: &dyn Fn(&str)) -> Answer<()> {
    let folder = programs::folder()?;
    for (name, found) in programs::look(app, dir)? {
        let Found::Get(step) = found else { continue };
        if !agreed.contains(&step) {
            return Err(format!("How {} gets {name} isn't what was shown. Look at it again.", app.name));
        }
        match &step {
            Step::Download { url, sha256, file, .. } => download(&name, url, sha256, file.as_deref(), &folder, cancel, tell)?,
            Step::Run { command, .. } => run(app, dir, &name, command, &folder, cancel, tell)?,
        }
        match programs::look(app, dir)?.into_iter().find(|(n, _)| *n == name) {
            Some((_, Found::Here(_))) => {}
            _ => return Err(format!("All of it went well, and there's still no {name} on this computer.")),
        }
    }
    Ok(())
}

/// Whether there's a way to all that an app says how to get. What it says nothing about, it may not need at once.
pub fn can(app: &App, dir: &Path) -> Answer<()> {
    match programs::look(app, dir)?.into_iter().find_map(|(name, found)| if let Found::No(why) = found { Some(why).filter(|_| app.programs.contains_key(&name)) } else { None }) {
        Some(why) => Err(format!("{} can't run here. {}.", app.name, plain(&why))),
        None => Ok(()),
    }
}

/// Takes away what was left halfway.
pub fn tidy() {
    let Ok(folder) = programs::folder() else { return };
    for left in fs::read_dir(folder).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(NEW)) {
        let old = left.metadata().and_then(|m| m.modified()).is_ok_and(|at| SystemTime::now().duration_since(at).is_ok_and(|age| age > OLD));
        if old {
            let _ = fs::remove_dir_all(left.path());
        }
    }
}

impl Core {
    /// Gets what the app in a folder needs, before it's added or started.
    pub fn get_programs(&self, job: &str, dir: &Path, agreed: &[Step]) -> Answer<()> {
        let dir = folder(dir)?;
        let app = App::load(&dir)?;
        let tell = |line: &str| self.events.tell("git", json!({ "job": job, "line": line }));
        can(&app, &dir)?;
        self.clones.work(job, |cancel, _| get(&app, &dir, agreed, cancel, &tell).map(|()| ((), None)))
    }

    /// Deletes what was fetched for an app, or for a version of it, unless one in the list needs it too.
    pub(crate) fn spare(&self, app: &App) {
        let Ok(folder) = programs::folder() else { return };
        let listed: Vec<PathBuf> = self.registry.all().into_iter().flat_map(|e| e.git.and_then(|g| g.before).map(|b| b.dir().to_owned()).into_iter().chain([e.dir])).collect();
        let others: Vec<App> = listed.iter().filter_map(|dir| App::load(dir).ok()).collect();
        for sum in programs::downloads(app).filter(|sum| !others.iter().any(|o| programs::downloads(o).any(|s| s == *sum))) {
            let _ = fs::remove_dir_all(folder.join(sum));
        }
    }
}

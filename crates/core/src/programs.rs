//! Gets the programs that an app needs, once someone agreed to how. Which way that is, `cell_host::programs` says.

use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use cell_host::config::FILE;
use cell_host::programs::{self, Found, Kind, Need, Step, size};
use cell_host::{App, packages, random_hex};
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
/// How often in a row a download can fail with nothing new of it, and how long the first pause is.
const TRIES: u32 = 4;
const PAUSE: Duration = Duration::from_secs(1);
/// How often to say how far it is.
const OFTEN: Duration = Duration::from_millis(250);
/// What's left alone of the disk.
const SPARE: u64 = 100_000_000;
/// How long a download can be silent.
const QUIET: Duration = Duration::from_secs(60);
/// What's being unpacked, what has come so far of a download, and who is at it. One that's this old has nobody who comes
/// back for it.
const NEW: &str = ".new-";
const PART: &str = ".part-";
const LOCK: &str = ".lock-";
const OLD: Duration = Duration::from_secs(24 * 60 * 60);

/// Something that an app needs and that isn't on this computer yet.
#[derive(Debug, Serialize)]
pub struct Needed {
    pub kind: Kind,
    pub name: String,
    /// What gets it.
    pub step: Option<Step>,
    /// Or why nothing does.
    pub why: Option<String>,
    /// Whether the app says how to get it, and so can't start without it.
    pub sure: bool,
}

pub fn needs(app: &App, dir: &Path) -> Vec<Needed> {
    let all = programs::look(app, dir).unwrap_or_default();
    all.into_iter().filter_map(|Need { kind, name, found, sure }| {
        let (step, why) = match found {
            Found::Here(_) => return None,
            Found::Get(step) => (Some(step), None),
            Found::No(why) => (None, Some(plain(&why))),
        };
        Some(Needed { kind, name: plain(&name), step, why, sure })
    }).collect()
}

fn and(all: &[String]) -> String {
    match all {
        [most @ .., last] if !most.is_empty() => format!("{} and {last}", most.join(", ")),
        _ => all.concat(),
    }
}

/// A step in words, for a list of what an app does here.
pub fn words(step: &Step) -> String {
    match step {
        Step::Download { name, url, bytes, unpacked, .. } => {
            let room = unpacked.map(|n| format!(", and {} once it's unpacked", size(n))).unwrap_or_default();
            format!("It needs {name}, which Cell downloads from {url} and checks. That's {}{room}", size(*bytes))
        }
        Step::Run { name, command } => format!("It needs {name}, and this installs it on your computer: {command}"),
        Step::Packages { names, count, from, scripts, run_scripts, old, .. } => {
            let all = count.filter(|n| *n > names.len()).map(|n| format!(", {n} packages with all that they need")).unwrap_or_default();
            let left = match scripts.is_empty() {
                true => "None of their install scripts run".into(),
                false if *run_scripts => format!("The install scripts of {} run too, and can do anything that you can", and(scripts)),
                false => format!("The install scripts of {} don't run", and(scripts)),
            };
            format!("It needs {}{}{all}, which npm gets from {}. {left}", if *old { "other versions of " } else { "" }, and(names), and(from))
        }
    }
}

/// What someone hears who waits.
#[derive(Debug, Clone, Copy)]
pub enum Heard<'a> {
    Line(&'a str),
    /// How far a download is, in bytes.
    Part { done: u64, total: u64 },
}

impl Heard<'_> {
    /// For the page, or for a command that waits for a core. `job` is what it's for.
    pub fn event(self, job: &str) -> serde_json::Value {
        match self {
            Self::Line(line) => json!({ "job": job, "line": line }),
            Self::Part { done, total } => json!({ "job": job, "done": done, "total": total }),
        }
    }
}

type Tell<'a> = &'a dyn Fn(Heard);

/// Why a piece of a download didn't come, and whether trying again can help.
enum Broke {
    Again(String),
    Never(String),
}

/// One request for what's still missing of a download. What comes goes to the end of `part`.
fn piece(agent: &Agent, url: &str, total: u64, part: &Path, cancel: &Cancel, tell: Tell) -> Result<(), Broke> {
    let disk = |e: std::io::Error| {
        if e.kind() == ErrorKind::StorageFull {
            let _ = fs::remove_file(part);
            return Broke::Never("There's no room left on the disk, so what came of it was deleted.".into());
        }
        Broke::Never(format!("{}: {e}", part.display()))
    };
    let mut file = OpenOptions::new().create(true).append(true).open(part).map_err(disk)?;
    let mut done = file.metadata().map_err(disk)?.len();
    let asked = agent.get(url).header("range", format!("bytes={done}-")).call().map_err(|e| Broke::Again(e.to_string()))?;
    let goes_on = asked.headers().get("content-range").is_some_and(|r| r.to_str().is_ok_and(|r| r.starts_with(&format!("bytes {done}-"))));
    match asked.status().as_u16() {
        206 if goes_on => {}
        // All of it, from a server that doesn't go on halfway.
        200 => {
            file.set_len(0).map_err(disk)?;
            done = 0;
        }
        206 | 416 => {
            file.set_len(0).map_err(disk)?;
            return Err(Broke::Again("the server doesn't know where it was".into()));
        }
        status @ (408 | 429 | 500..) => return Err(Broke::Again(format!("the server answers with {status}"))),
        status => return Err(Broke::Never(format!("The server answers with {status}."))),
    }
    // Apart, so that a server that says nothing more doesn't keep anyone who wants to cancel.
    let (pass, pieces) = mpsc::sync_channel(16);
    let mut from = asked.into_body().into_reader();
    thread::spawn(move || loop {
        let mut piece = vec![0; 1 << 16];
        let got = from.read(&mut piece).map(|n| { piece.truncate(n); piece });
        let last = got.as_ref().map_or(true, Vec::is_empty);
        if pass.send(got).is_err() || last {
            return;
        }
    });
    let (mut heard, mut told) = (Instant::now(), None::<Instant>);
    loop {
        if cancel.told() {
            return Err(Broke::Never(String::new()));
        }
        let piece = match pieces.recv_timeout(Duration::from_millis(100)) {
            Ok(piece) => piece.map_err(|e| Broke::Again(e.to_string()))?,
            Err(_) if heard.elapsed() > QUIET => return Err(Broke::Again("nothing came any more".into())),
            Err(_) => continue,
        };
        if piece.is_empty() {
            tell(Heard::Part { done, total });
            return if done == total { Ok(()) } else { Err(Broke::Again("it ended too soon".into())) };
        }
        heard = Instant::now();
        done += piece.len() as u64;
        if done > total {
            let _ = fs::remove_file(part);
            return Err(Broke::Never(format!("More comes than the {total} bytes that {FILE} says, so it was thrown away.")));
        }
        file.write_all(&piece).map_err(disk)?;
        if told.is_none_or(|at| at.elapsed() > OFTEN) {
            told = Some(Instant::now());
            tell(Heard::Part { done, total });
        }
    }
}

/// Gets all of a download into `part`. What's there of it from before counts, since its checksum is looked at afterwards.
fn fetch(url: &str, total: u64, part: &Path, cancel: &Cancel, tell: Tell) -> Answer<()> {
    // As the system trusts them, so that a company's own ones count too.
    let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build();
    let agent: Agent = Agent::config_builder().tls_config(tls).http_status_as_error(false).timeout_connect(Some(Duration::from_secs(20))).timeout_recv_response(Some(Duration::from_secs(60))).build().into();
    let has = || fs::metadata(part).map_or(0, |m| m.len());
    let mut failed = 0;
    loop {
        let before = has();
        if before == total {
            return Ok(());
        }
        let why = match piece(&agent, url, total, part, cancel, tell) {
            Ok(()) => return Ok(()),
            Err(Broke::Again(why)) => why,
            Err(Broke::Never(why)) => {
                if cancel.told() {
                    let _ = fs::remove_file(part);
                }
                cancel.check()?;
                return Err(format!("{url} can't be fetched. {why}"));
            }
        };
        failed = if has() > before { 1 } else { failed + 1 };
        if failed > TRIES {
            let kept = if has() > 0 { format!(" {} of {} are here, and trying again within a day goes on from there.", size(has()), size(total)) } else { String::new() };
            return Err(format!("{url} can't be fetched: {why}.{kept}"));
        }
        tell(Heard::Line(&format!("It broke off: {why}. Trying again")));
        let end = Instant::now() + PAUSE * 2u32.pow(failed - 1);
        while Instant::now() < end && !cancel.told() {
            thread::sleep(Duration::from_millis(50));
        }
    }
}

fn checksum(of: &Path, cancel: &Cancel) -> Answer<String> {
    let at = |e: std::io::Error| format!("{}: {e}", of.display());
    let (mut file, mut sum, mut piece) = (File::open(of).map_err(at)?, Sha256::new(), vec![0; 1 << 20]);
    loop {
        cancel.check()?;
        match file.read(&mut piece).map_err(at)? {
            0 => return Ok(sum.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => sum.update(&piece[..n]),
        }
    }
}

/// How much room there is for this user on the disk that has a folder.
fn room_on(folder: &Path) -> Option<u64> {
    let path = CString::new(folder.as_os_str().as_bytes()).ok()?;
    // SAFETY: a plain system call that fills in a struct which lives here, with a string that ends.
    unsafe {
        let mut it = std::mem::zeroed::<libc::statvfs>();
        #[allow(clippy::unnecessary_cast)]
        (libc::statvfs(path.as_ptr(), &raw mut it) == 0).then(|| it.f_bavail as u64 * it.f_frsize as u64)
    }
}

/// What's to be fetched, as app.json says.
struct Wanted<'a> {
    name: &'a str,
    url: &'a str,
    sha256: &'a str,
    bytes: u64,
    unpacked: Option<u64>,
    file: Option<&'a str>,
}

fn download(it: &Wanted, program: bool, folder: &Path, cancel: &Cancel, tell: Tell) -> Answer<()> {
    let Wanted { name, url, sha256, bytes, unpacked, file } = *it;
    let at = |e: std::io::Error| format!("{}: {e}", folder.display());
    fs::create_dir_all(folder).map_err(at)?;
    tell(Heard::Line(url));
    // One at a time, in whichever process. Whoever waited finds it there.
    let lock = File::create(folder.join(format!("{LOCK}{sha256}"))).map_err(at)?;
    while lock.try_lock().is_err() {
        cancel.check()?;
        thread::sleep(Duration::from_millis(200));
    }
    let (place, home) = (programs::place(folder, sha256, file, name), programs::home(folder, sha256, file.is_some()));
    if place.exists() {
        return Ok(());
    }
    if home.exists() {
        // Another app has it by another name, or looks for something else in the same archive.
        let other = fs::read_dir(&home).ok().and_then(|mut d| d.next()?.ok()).filter(|_| file.is_none());
        return match other {
            Some(other) => fs::hard_link(other.path(), &place).map_err(at),
            None => Err(format!("There's no {} in {url}.", file.unwrap_or(name))),
        };
    }
    let part = folder.join(format!("{PART}{sha256}"));
    let had = fs::metadata(&part).map_or(0, |m| m.len());
    if had > bytes {
        let _ = fs::remove_file(&part);
    }
    let takes = bytes.saturating_sub(had) + unpacked.unwrap_or(0);
    if let Some(free) = room_on(folder).filter(|free| *free < takes.saturating_add(SPARE)) {
        return Err(format!("{name} doesn't fit. It takes {} on the way, and the disk has {} left.", size(takes), size(free)));
    }
    fetch(url, bytes, &part, cancel, tell).inspect_err(|_| {
        // Nothing to go on from.
        if fs::metadata(&part).is_ok_and(|m| m.len() == 0) {
            let _ = fs::remove_file(&part);
        }
    })?;
    let sum = checksum(&part, cancel).inspect_err(|_| drop(fs::remove_file(&part)))?;
    if sum != sha256 {
        let _ = fs::remove_file(&part);
        return Err(format!("What came from {url} isn't what the app expects, so it was thrown away. Its checksum is {sum}, and {FILE} says {sha256}."));
    }
    let room = folder.join(format!("{NEW}{}", &random_hex()?[..12]));
    let out = room.join("out");
    let done = (|| {
        fs::create_dir_all(&out).map_err(at)?;
        if file.is_none() {
            fs::rename(&part, out.join(name)).map_err(at)?;
        } else {
            let unpack = Errand::new("tar", ["--no-same-owner".as_ref(), "-xf".as_ref(), part.as_os_str(), "-C".as_ref(), out.as_os_str()], &room, INSTALL);
            let unpacked = unpack.run(cancel, &|_| {}).map_err(|e| format!("tar, which unpacks it: {e}"))?;
            cancel.check()?;
            if !unpacked.ok {
                return Err(format!("{url} can't be unpacked.\n\n{}", unpacked.last.join("\n")));
            }
        }
        let it = match file {
            Some(".") => out.clone(),
            _ => out.join(file.unwrap_or(name)),
        };
        if !(if program { it.is_file() } else { it.exists() }) {
            return Err(format!("There's no {} in {url}.", file.unwrap_or(name)));
        }
        if program {
            fs::set_permissions(&it, fs::Permissions::from_mode(0o755)).map_err(at)?;
        }
        fs::rename(&out, &home).map_err(at)
    })();
    let _ = fs::remove_dir_all(&room);
    let _ = fs::remove_file(&part);
    done
}

/// Runs the command that installs a program. Nobody can type anything into it, and it gets no password.
fn run(app: &App, dir: &Path, program: &str, command: &str, folder: &Path, cancel: &Cancel, tell: Tell) -> Answer<()> {
    tell(Heard::Line(command));
    let path = programs::path();
    let env = [("PATH", path.as_str()), ("NONINTERACTIVE", "1"), ("SUDO_ASKPASS", "/usr/bin/false")];
    let done = Errand { env: &env, ..Errand::new("sh", ["-c", command], dir, INSTALL) }.run(cancel, &|line| tell(Heard::Line(line))).map_err(|e| format!("{command}: {e}"))?;
    cancel.check()?;
    let said = done.last.join("\n");
    if !done.ok {
        let asks = ["sudo", "password"].iter().any(|w| said.to_lowercase().contains(w));
        let hint = if asks { " It seems to want an administrator's password, which Cell doesn't give to anything. If you trust it, run it in a terminal yourself, and try this again." } else { "" };
        return Err(format!("`{command}` didn't work, so {} isn't ready.{hint}\n\n{said}", app.name));
    }
    programs::note(folder, &app.id, Some((program, command)))
}

/// Has npm get an app's packages. Their own scripts run only if someone agreed to that too.
fn npm(app: &App, command: &str, folder: &Path, run_scripts: bool, cancel: &Cancel, tell: Tell) -> Answer<()> {
    tell(Heard::Line(&format!("{command}{}", if run_scripts { "" } else { " --ignore-scripts" })));
    let path = programs::path();
    let env: Vec<_> = packages::SETTINGS.into_iter().chain([("PATH", &*path)]).collect();
    let nothing = programs::find("true").ok_or("there is no program `true` on this computer")?;
    let args = command.split(' ').skip(1).map(str::to_owned).chain(packages::flags(run_scripts, &nothing));
    let done = Errand { env: &env, ..Errand::new("npm", args, folder, INSTALL) }.run(cancel, &|line| tell(Heard::Line(line))).map_err(|e| format!("npm: {e}"))?;
    cancel.check()?;
    if done.ok { Ok(()) } else { Err(format!("npm couldn't get the packages of {}.\n\n{}", app.name, done.last.join("\n"))) }
}

/// Does what an app needs before it can start. `agreed` is what someone saw and said yes to, and nothing else is done.
pub fn get(app: &App, dir: &Path, agreed: &[Step], cancel: &Cancel, tell: Tell) -> Answer<()> {
    let folder = programs::folder()?;
    for Need { kind, name, found, .. } in programs::look(app, dir)? {
        let Found::Get(step) = found else { continue };
        let Some(step) = step.agreed(agreed) else {
            return Err(format!("How {} gets {name} isn't what was shown. Look at it again.", app.name));
        };
        match &step {
            Step::Download { url, sha256, bytes, unpacked, file, .. } => {
                let wanted = Wanted { name: &name, url, sha256, bytes: *bytes, unpacked: *unpacked, file: file.as_deref() };
                download(&wanted, kind == Kind::Program, &folder, cancel, tell)?;
            }
            Step::Run { command, .. } => run(app, dir, &name, command, &folder, cancel, tell)?,
            Step::Packages { command, folder, run_scripts, .. } => npm(app, command, folder, *run_scripts, cancel, tell)?,
        }
        match programs::look(app, dir)?.into_iter().find(|n| n.kind == kind && n.name == name) {
            Some(Need { found: Found::Here(_), .. }) => {}
            None if kind == Kind::Packages => {}
            _ => return Err(format!("All of it went well, and there's still no {name} on this computer.")),
        }
    }
    Ok(())
}

/// Whether there's a way to all that an app says how to get. What it says nothing about, it may not need at once.
pub fn can(app: &App, dir: &Path) -> Answer<()> {
    match programs::look(app, dir)?.into_iter().find_map(|need| if let Found::No(why) = need.found { Some((need.kind, why)).filter(|_| need.sure) } else { None }) {
        Some((Kind::Packages, why)) => Err(format!("{} needs its npm packages first. {}.", app.name, plain(&why))),
        Some((_, why)) => Err(format!("{} can't run here. {}.", app.name, plain(&why))),
        None => Ok(()),
    }
}

/// Takes away what was left halfway, unless someone could still come back for it.
pub fn tidy() {
    let Ok(folder) = programs::folder() else { return };
    for left in fs::read_dir(folder).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with('.')) {
        let old = left.metadata().and_then(|m| m.modified()).is_ok_and(|at| SystemTime::now().duration_since(at).is_ok_and(|age| age > OLD));
        if old {
            let _ = if left.path().is_dir() { fs::remove_dir_all(left.path()) } else { fs::remove_file(left.path()) };
        }
    }
}

impl Core {
    /// Gets what the app in a folder needs, before it's added or started.
    pub fn get_programs(&self, job: &str, dir: &Path, agreed: &[Step]) -> Answer<()> {
        let dir = folder(dir)?;
        let app = App::load(&dir)?;
        let tell = |heard: Heard| self.events.tell("git", heard.event(job));
        can(&app, &dir)?;
        self.clones.work(job, |cancel, _| get(&app, &dir, agreed, cancel, &tell).map(|()| ((), None)))
    }

    /// Deletes what was fetched for an app, or for a version of it, unless one in the list needs it too.
    pub(crate) fn spare(&self, app: &App) {
        let Ok(folder) = programs::folder() else { return };
        let listed: Vec<PathBuf> = self.registry.all().into_iter().flat_map(|e| e.git.and_then(|g| g.before).map(|b| b.dir().to_owned()).into_iter().chain([e.dir])).collect();
        let others: Vec<App> = listed.iter().filter_map(|dir| App::load(dir).ok()).collect();
        for sum in programs::downloads(app).filter(|sum| !others.iter().any(|o| programs::downloads(o).any(|s| s == *sum))) {
            for archive in [true, false] {
                let _ = fs::remove_dir_all(programs::home(&folder, sum, archive));
            }
        }
    }
}

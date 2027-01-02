//! Holds the workerd of an app to what that app needs of the computer. workerd keeps an app's code in by itself, and says
//! that it isn't a hardened sandbox. So this is a second wall, for when code breaks out of the first: what's outside of it
//! are the person's files, the data of other apps and the other programs here. It's the system that holds it, and not
//! each system can, so it's tried first with a worker of Cell's own.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
use std::process::Command;
use std::process::{Child, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::config::{Address, App, Network};
use crate::{random_hex, socket_dir};

#[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
#[path = "sandbox/linux.rs"]
mod system;
#[cfg(target_os = "macos")]
#[path = "sandbox/mac.rs"]
mod system;
#[cfg(not(any(target_os = "macos", all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))))]
mod system {
    use super::*;
    pub(crate) struct Held;
    impl Held {
        pub fn answers_for_it(&self) -> bool {
            false
        }
    }
    pub(crate) fn hold(_: &Path, _: &Room, _: bool) -> Result<(Command, Held), String> {
        Err("Cell has no sandbox for this system".into())
    }
}

pub(crate) use system::hold;

/// What an app's workerd may reach.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Room {
    /// Beside what every program on this system reads.
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
    /// The folder that it starts in. It opens that one, and not what's in it.
    pub at: PathBuf,
    /// The Unix sockets that it calls.
    pub sockets: Vec<PathBuf>,
    /// The host's own, which wants to know who's calling, and what it knows this system's word by.
    pub host: Option<(PathBuf, String)>,
    /// Where it answers. Zero is a port that the system picks.
    pub port: u16,
    pub internet: bool,
    /// This computer and its network.
    pub house: bool,
    /// Every port of this computer. An app with containers meets those there, at ports that nobody knows before.
    pub here: bool,
    /// Single ports of this computer, and of anything in the house.
    pub ports: BTreeSet<u16>,
    pub house_ports: BTreeSet<u16>,
}

/// The workerd that it's for.
pub(crate) fn introduced(first: &str, word: &str) -> Option<u32> {
    first.strip_prefix("cell-from ")?.strip_prefix(word)?.strip_prefix(' ')?.strip_suffix('\n')?.parse().ok()
}

/// Whom this computer asks for names, as of now: another network has others.
fn name_servers() -> Vec<IpAddr> {
    let all = fs::read_to_string("/etc/resolv.conf").unwrap_or_default();
    let mut all: Vec<IpAddr> = all.lines().filter_map(|l| l.trim().strip_prefix("nameserver")?.split(['%', '#']).next()?.trim().parse().ok()).collect();
    if all.is_empty() {
        all.push(Ipv4Addr::LOCALHOST.into());
    }
    all
}

/// Whether an address is of this computer.
fn is_here(ip: IpAddr) -> bool {
    ip.is_loopback() || ip.is_unspecified()
}

/// Whether an address is one on the internet: not of this computer or its network, and not one that isn't for a
/// single computer at all.
fn is_outside(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(a == 0 || ip.is_loopback() || ip.is_private() || ip.is_link_local() || (a == 100 && b & 0xc0 == 64) || (a == 192 && b == 0 && c == 0) || (a == 198 && b & 0xfe == 18) || a >= 224)
        }
        IpAddr::V6(ip) => {
            let s = ip.segments();
            // Some addresses carry one of version 4.
            let carried = match s {
                [0x64, 0xff9b, 0, 0, 0, 0, a, b] | [0x2002, a, b, ..] => Some(Ipv4Addr::from((u32::from(a) << 16) | u32::from(b))),
                _ => None,
            };
            // Everything that was ever given out begins with these three bits, apart from the first of those above.
            (s[0] & 0xe000 == 0x2000 || s[0] == 0x64) && carried.is_none_or(|ip| is_outside(ip.into()))
        }
    }
}

impl Room {
    /// What an app has of the network, from its app.json.
    pub fn of(app: &App) -> Self {
        let nets = || app.workers.values().filter(|w| !w.main.is_empty()).map(|w| &w.network);
        let mut room = Self {
            internet: nets().any(|n| *n != Network::None),
            house: nets().any(|n| *n == Network::All),
            here: !app.containers().is_empty(),
            ..Self::default()
        };
        for at in app.addresses().into_iter().filter_map(|a| Address::parse(a).ok()) {
            let here = at.host == "localhost" || at.host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok_and(is_here);
            if here { &mut room.ports } else { &mut room.house_ports }.insert(at.port);
        }
        room
    }

    /// Whether it may connect to an address.
    pub fn reaches(&self, at: SocketAddr) -> bool {
        let (ip, port) = (at.ip().to_canonical(), at.port());
        is_outside(ip) && self.internet
            || self.house
            || is_here(ip) && (self.here || self.ports.contains(&port))
            || !is_here(ip) && !is_outside(ip) && self.house_ports.contains(&port)
            || port == 53 && self.asks_names() && name_servers().contains(&ip)
    }

    fn asks_names(&self) -> bool {
        self.internet || self.house || !self.house_ports.is_empty()
    }

    pub fn has_socket(&self, path: &Path) -> bool {
        // What finds the names that devices in the house give themselves, like printer.local.
        let finds = (self.house || !self.house_ports.is_empty()) && path == Path::new("/var/run/avahi-daemon/socket");
        finds || self.host.as_ref().is_some_and(|(host, _)| host == path) || self.sockets.iter().any(|s| s == path)
    }

    /// Whether it may answer at an address.
    pub fn listens(&self, at: SocketAddr) -> bool {
        // For an app with containers, workerd answers what they ask, where they can reach it.
        self.here || (at.ip() == Ipv4Addr::LOCALHOST && at.port() == self.port)
    }
}

/// What the host hears first from a gate that connected for a workerd. `word` is between the two of them. Without it, one
/// that broke out could say this before the gate does, with the id of another app's process.
pub(crate) fn introduce(pid: u32, word: &str) -> String {
    format!("cell-from {word} {pid}\n")
}

// --- Trying it ---

/// How apps are held on this computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum Sandbox {
    /// The system holds each app's workerd. `house` is whether that goes for what it connects to on this computer's
    /// network too, and `programs` for the other programs on this computer.
    On { programs: bool, house: bool },
    /// It can't.
    Unable { why: String },
    /// Someone doesn't want it.
    Off,
}

impl Sandbox {
    /// What that means, for whoever uses this computer.
    pub fn says(&self) -> String {
        match self {
            Self::On { programs: true, house: true } => "This computer keeps each app from your files, from your other programs and, unless Reach shows it, from your home network, also if code breaks out of workerd. A list of sites holds only inside workerd.".into(),
            Self::On { programs: true, .. } => "This computer keeps each app from your files and your other programs, also if code breaks out of workerd. It can't tell your home network from the internet, so such code could get to both, and a list of sites holds only inside workerd.".into(),
            Self::On { .. } => "This computer keeps each app from your files, also if code breaks out of workerd. It can't hold what such code connects to, and that could be another program here.".into(),
            Self::Unable { why } => format!("This computer can't hold apps in a sandbox, so only workerd keeps their code in, and it isn't made for code that you don't trust. {}.", why.trim_end_matches('.')),
            Self::Off => "The sandbox is switched off, so only workerd keeps an app's code in, and it isn't made for code that you don't trust.".into(),
        }
    }

    /// Whether it holds apps, and if so whether each connection of theirs can be judged.
    pub(crate) fn holds(&self) -> Option<bool> {
        if let Self::On { programs, .. } = self { Some(*programs && cfg!(target_os = "linux")) } else { None }
    }
}

/// The role of the program that tries the sandbox, and of the one that it puts in there.
const LOOK: &str = "--cell-host-sandbox-look";
const CHECK: &str = "--cell-host-sandbox";
/// How long the worker of Cell's own can take. A busy computer needs a while for its first workerd.
const PATIENCE: Duration = Duration::from_secs(20);

pub(crate) fn is_check(arg: Option<&std::ffi::OsStr>) -> bool {
    arg == Some(std::ffi::OsStr::new(CHECK))
}

/// The other side of `look`: inside the walls, this tries what should be impossible, and says what wasn't.
pub(crate) fn check(mut args: impl Iterator<Item = std::ffi::OsString>) {
    let dir = PathBuf::from(args.next().unwrap_or_default());
    let port = args.next().and_then(|p| p.to_str()?.parse().ok()).unwrap_or(0);
    let outside = PathBuf::from(args.next().unwrap_or_default());
    let can = [
        ("its own folder", fs::write(dir.join("data/in"), "x").is_ok()),
        ("read", fs::read(outside.join("kept")).is_ok() || fs::read_dir(&outside).is_ok()),
        ("write", fs::write(outside.join("new"), "x").is_ok() || fs::write(outside.join("kept"), "x").is_ok()),
        ("connect", TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_ok()),
        ("call", UnixStream::connect(outside.join("shut.sock")).is_ok()),
    ];
    let can: Vec<_> = can.iter().filter(|(_, can)| *can).map(|(what, _)| *what).collect();
    let _ = writeln!(io::stdout(), "can: {}", can.join(", "));
}

struct Kill(Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The folders of a trial, for whoever has to end it in the middle.
static FOLDERS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

struct Folder(PathBuf);

impl Folder {
    fn new() -> Result<Self, String> {
        let dir = socket_dir()?.canonicalize().map_err(|e| e.to_string())?;
        FOLDERS.lock().unwrap().push(dir.clone());
        Ok(Self(dir))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn is_look(arg: Option<&std::ffi::OsStr>) -> bool {
    arg == Some(std::ffi::OsStr::new(LOOK))
}

/// Finds out whether this system can hold workerd. That's for a process of its own, so that nothing of it is left when
/// this one ends meanwhile, however it ends.
pub(crate) fn look(workerd: &Path) -> Sandbox {
    let ask = || {
        let mut command = std::process::Command::new(std::env::current_exe()?);
        let mut child = command.arg(LOOK).arg(workerd).process_group(0).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        // Closed when this process ends, which is what the other one waits for.
        let _stays = child.stdin.take();
        let said = child.wait_with_output()?;
        serde_json::from_slice(&said.stdout).map_err(io::Error::other)
    };
    ask().unwrap_or_else(|e: io::Error| Sandbox::Unable { why: format!("it can't be tried: {e}") })
}

/// That process's whole life.
pub(crate) fn keep_looking(workerd: &Path) {
    thread::spawn(|| {
        let _ = io::copy(&mut io::stdin(), &mut io::sink());
        for dir in FOLDERS.lock().unwrap().iter() {
            let _ = fs::remove_dir_all(dir);
        }
        // SAFETY: a plain system call. Zero is this process's own group: it, and all that it started.
        unsafe { libc::kill(0, libc::SIGKILL) };
    });
    let found = try_all(workerd);
    let _ = serde_json::to_writer(io::stdout(), &found);
}

/// Tries it with a worker that does what apps do. An app's own code is never what decides this: one that breaks out could
/// have itself started without walls.
fn try_all(workerd: &Path) -> Sandbox {
    let mut first = None;
    for gate in [true, false] {
        match try_out(workerd, gate) {
            Ok(held) => return held,
            Err(why) => drop(first.get_or_insert(why)),
        }
        if !cfg!(target_os = "linux") {
            break;
        }
    }
    Sandbox::Unable { why: first.expect("it was tried") }
}

fn try_out(workerd: &Path, gate: bool) -> Result<Sandbox, String> {
    let io = |e: io::Error| e.to_string();
    let (dir, outside) = (Folder::new()?, Folder::new()?);
    let (dir, outside) = (&dir.0, &outside.0);
    // As the folder of an app is, and with the same kinds of things in it.
    for name in ["data", "build", "files", "assets"] {
        fs::create_dir(dir.join(name)).map_err(io)?;
    }
    fs::write(dir.join("files/page.txt"), "page").map_err(io)?;
    std::os::unix::fs::symlink(dir.join("files"), dir.join("assets/web")).map_err(io)?;
    fs::write(outside.join("kept"), "x").map_err(io)?;
    let shut = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(io)?;
    let _shut = UnixListener::bind(outside.join("shut.sock")).map_err(io)?;
    let open = UnixListener::bind(dir.join("open.sock")).map_err(io)?;
    let room = Room { at: dir.clone(), read: vec![dir.join("build"), dir.join("assets"), dir.join("files")], write: vec![dir.join("data")], sockets: vec![dir.join("open.sock")], internet: true, ..Room::default() };

    let own = std::env::current_exe().and_then(|e| e.canonicalize()).map_err(io)?;
    let (mut command, _held) = hold(&own, &room, gate)?;
    let port = shut.local_addr().map_err(io)?.port().to_string();
    let said = command.arg(CHECK).arg(dir).arg(port).arg(outside).current_dir(dir).env_clear().stdin(Stdio::null()).output().map_err(|e| format!("it can't start a program in its sandbox: {e}"))?;
    let text = String::from_utf8_lossy(&said.stdout);
    let Some(can) = text.lines().find_map(|l| l.strip_prefix("can: ")) else {
        return Err(format!("a program in its sandbox didn't get to its end ({}): {}", said.status, String::from_utf8_lossy(&said.stderr).trim()));
    };
    let can: Vec<_> = can.split(", ").collect();
    if !can.contains(&"its own folder") {
        return Err("a program in its sandbox can't write to its own folder".into());
    }
    if let Some(what) = ["read", "write"].iter().find(|w| can.contains(w)) {
        return Err(format!("its sandbox doesn't hold: a program in it can {what} files elsewhere"));
    }
    let programs = !can.contains(&"connect") && !can.contains(&"call");

    // With the walls known to hold, the question is whether workerd can live in them.
    let secret = random_hex()?;
    fs::write(dir.join("build/web.js"), include_str!("sandbox/try.js")).map_err(io)?;
    fs::write(dir.join("build/config.capnp"), include_str!("sandbox/try.capnp")).map_err(io)?;
    let answer = secret.clone();
    thread::spawn(move || {
        if let Ok((mut s, _)) = open.accept() {
            let _ = s.set_read_timeout(Some(PATIENCE));
            let _ = s.read(&mut [0; 4096]);
            let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len());
        }
    });
    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).and_then(|l| l.local_addr()).map_err(io)?.port();
    let (mut command, _held) = hold(workerd, &Room { port, ..room }, gate)?;
    let log = fs::File::create(dir.join("log")).map_err(io)?;
    command.arg("serve").arg("--verbose").arg("--experimental").arg(dir.join("build/config.capnp")).arg(format!("--socket-addr=main=127.0.0.1:{port}"));
    command.arg(format!("--directory-path=data={}", dir.join("data").display())).arg(format!("--external-addr=near=unix:{}", dir.join("open.sock").display()));
    let child = command.current_dir(dir).env_clear().stdin(Stdio::null()).stdout(log.try_clone().map_err(io)?).stderr(log).spawn();
    let mut child = Kill(child.map_err(|e| format!("workerd doesn't start in its sandbox: {e}"))?);
    let end = Instant::now() + PATIENCE;
    let said = loop {
        if let Ok(said) = ask(port) {
            break said;
        }
        if !matches!(child.0.try_wait(), Ok(None)) || Instant::now() > end {
            break String::new();
        }
        thread::sleep(Duration::from_millis(10));
    };
    if !said.ends_with(&format!("1 page {secret}")) {
        drop(child);
        let log = fs::read_to_string(dir.join("log")).unwrap_or_default();
        let why = [log.trim(), said.lines().last().unwrap_or_default()].into_iter().find(|s| !s.is_empty()).unwrap_or("it gave no answer").lines().take(4).collect::<Vec<_>>().join("\n");
        return Err(format!("workerd doesn't work in its sandbox: {why}"));
    }
    Ok(Sandbox::On { programs, house: programs && cfg!(target_os = "linux") })
}

fn ask(port: u16) -> io::Result<String> {
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
    s.set_read_timeout(Some(PATIENCE))?;
    s.write_all(b"GET / HTTP/1.1\r\nhost: try\r\nconnection: close\r\n\r\n")?;
    let mut said = String::new();
    s.read_to_string(&mut said)?;
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_here_in_the_house_or_outside() {
        for ip in ["8.8.8.8", "1.1.1.1", "192.0.2.1", "2606:4700::1111", "64:ff9b::808:808"] {
            assert!(is_outside(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "127.0.0.1", "0.0.0.0", "10.1.2.3", "172.16.0.1", "172.31.255.1", "192.168.1.1", "169.254.169.254", "100.100.100.100", "224.0.0.1", "255.255.255.255", "198.18.0.1", "::", "::1", "fe80::1",
            "fd00::1", "ff02::1", "64:ff9b::7f00:1", "64:ff9b::c0a8:101", "2002:c0a8:101::1",
        ] {
            assert!(!is_outside(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn an_app_reaches_what_its_app_json_says_and_no_more() {
        let app = |network: &str, bindings: &str| -> Room {
            let text = format!(r#"{{ "id": "dev.test.app", "name": "App", "compatibilityDate": "2026-12-01", "workers": {{ "web": {{ "main": "web.js", "network": {network}, "bindings": {{ {bindings} }} }} }} }}"#);
            Room::of(&App::parse(&text).unwrap())
        };
        let to = |room: &Room| ["8.8.8.8:443", "192.168.1.9:8123", "192.168.1.9:80", "127.0.0.1:8080", "127.0.0.1:81", "[::1]:8080", "[::ffff:127.0.0.1]:81"].map(|at| room.reaches(at.parse().unwrap()));
        assert_eq!(to(&app("\"public\"", "")), [true, false, false, false, false, false, false]);
        assert_eq!(to(&app("[\"example.com\"]", "")), [true, false, false, false, false, false, false]);
        assert_eq!(to(&app("\"none\"", "")), [false; 7]);
        assert_eq!(to(&app("\"all\"", "")), [true; 7]);
        assert_eq!(to(&app("\"none\"", r#""A": { "local": "http://localhost:8080" }"#)), [false, false, false, true, false, true, false]);
        assert_eq!(to(&app("\"none\"", r#""A": { "local": "http://nas.local:8123" }"#)), [false, true, false, false, false, false, false]);
        let room = Room { port: 4000, ..Room::default() };
        assert!(room.listens("127.0.0.1:4000".parse().unwrap()) && !room.listens("0.0.0.0:4000".parse().unwrap()) && !room.listens("127.0.0.1:4001".parse().unwrap()));
    }
}

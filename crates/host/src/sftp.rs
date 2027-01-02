//! Files on another computer, over SSH. This starts the system's own `ssh`, which signs in with the keys, the settings and the
//! known hosts that are there already, and speaks SFTP with it (version 3, draft-ietf-secsh-filexfer-02). Nothing here
//! ever sees a password or a key, and an `ssh` that would have to ask for one fails instead.

use std::collections::{HashMap, VecDeque};
use std::io::{self, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::thread;
use std::time::{Duration, Instant};

/// How long an answer can take, and the first one, for which `ssh` has to sign in.
const PATIENCE: (Duration, Duration) = (Duration::from_secs(30), Duration::from_secs(25));
/// A line that nobody uses ends after this.
const IDLE: Duration = Duration::from_secs(300);
/// A failure holds for a moment, so that an app that asks all the time doesn't knock all the time.
const AGAIN: Duration = Duration::from_secs(5);
/// What every server takes in one go, and how many of those are under way at once.
const PIECE: usize = 32 * 1024;
const AHEAD: usize = 32;
/// More than any answer has.
const LONGEST: usize = 4 * 1024 * 1024;

const SYNC: &str = "fsync@openssh.com";
const REPLACE: &str = "posix-rename@openssh.com";

pub(crate) const READ: u32 = 1;
/// To write, and only if it makes the file.
pub(crate) const MAKE: u32 = 2 | 8 | 32;

/// Why something didn't work.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Fault {
    /// There's nothing there.
    None,
    /// The other computer said no, and why if it says.
    No(String),
    /// It can't be reached, or not any more.
    Lost(String),
}

impl Fault {
    pub fn say(self, what: &str) -> String {
        match self {
            Self::None => format!("{what}: there is no such file"),
            Self::No(why) => format!("{what}: {why}"),
            Self::Lost(why) => why,
        }
    }
}

type Told<T> = Result<T, Fault>;

/// What the other computer says of a file.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct About {
    pub size: Option<u64>,
    pub mode: Option<u32>,
    pub modified: Option<u32>,
}

// --- What's sent and what comes ---

struct Packet(Vec<u8>);

impl Packet {
    /// The kind comes first, and then the number that the answer has as well.
    fn new(kind: u8) -> Self {
        Self(vec![0, 0, 0, 0, kind, 0, 0, 0, 0])
    }
    fn u32(mut self, n: u32) -> Self {
        self.0.extend(n.to_be_bytes());
        self
    }
    fn u64(mut self, n: u64) -> Self {
        self.0.extend(n.to_be_bytes());
        self
    }
    fn bytes(self, b: &[u8]) -> Self {
        let mut it = self.u32(b.len() as u32);
        it.0.extend(b);
        it
    }
    fn text(self, s: &str) -> Self {
        self.bytes(s.as_bytes())
    }
    /// What a new file or folder is, or what one should become.
    fn mode(self, mode: Option<u32>) -> Self {
        match mode {
            Some(mode) => self.u32(4).u32(mode),
            None => self.u32(0),
        }
    }
    fn done(mut self, id: u32) -> Vec<u8> {
        let length = self.0.len() as u32 - 4;
        self.0[..4].copy_from_slice(&length.to_be_bytes());
        self.0[5..9].copy_from_slice(&id.to_be_bytes());
        self.0
    }
}

/// An answer, read from its start. What's too short or makes no sense is nothing.
struct Answer {
    kind: u8,
    rest: VecDeque<u8>,
}

impl Answer {
    fn take(&mut self, n: usize) -> Option<Vec<u8>> {
        (n <= self.rest.len()).then(|| self.rest.drain(..n).collect())
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_be_bytes(self.take(8)?.try_into().ok()?))
    }
    fn bytes(&mut self) -> Option<Vec<u8>> {
        let n = self.u32()?;
        self.take(n as usize)
    }
    fn about(&mut self) -> Option<About> {
        let has = self.u32()?;
        let mut it = About::default();
        if has & 1 != 0 {
            it.size = Some(self.u64()?);
        }
        if has & 2 != 0 {
            self.u64()?;
        }
        if has & 4 != 0 {
            it.mode = Some(self.u32()?);
        }
        if has & 8 != 0 {
            self.u32()?;
            it.modified = Some(self.u32()?);
        }
        if has & 0x8000_0000 != 0 {
            for _ in 0..self.u32()? {
                self.bytes()?;
                self.bytes()?;
            }
        }
        Some(it)
    }

    /// The answer if it's of this kind, and otherwise what went wrong.
    fn of(mut self, kind: u8) -> Told<Self> {
        if self.kind == kind {
            return Ok(self);
        }
        if self.kind != 101 {
            return Err(odd());
        }
        let code = self.u32().ok_or_else(odd)?;
        let said = self.bytes().map(|b| String::from_utf8_lossy(&b).chars().filter(|c| !c.is_control()).take(200).collect::<String>()).unwrap_or_default();
        Err(match code {
            2 => Fault::None,
            3 => Fault::No("the other computer doesn't let you".into()),
            8 => Fault::No("the other computer can't do that".into()),
            // Servers that say more than this are rare, and it's all that there is.
            _ if said.is_empty() || said == "Failure" => Fault::No("it didn't work on the other computer".into()),
            _ => Fault::No(said),
        })
    }

    /// For what has nothing to answer but that it's done.
    fn done(mut self) -> Told<()> {
        if self.kind == 101 && self.rest.len() >= 4 && self.rest.iter().take(4).all(|b| *b == 0) {
            self.rest.clear();
            return Ok(());
        }
        self.of(0).map(drop)
    }

    /// Whether this says that there's no more.
    fn is_end(&self) -> bool {
        self.kind == 101 && self.rest.iter().take(4).eq([0, 0, 0, 1].iter())
    }
}

/// An app hears this too, so it doesn't name the computer.
fn lost() -> Fault {
    Fault::Lost("the computer with the folder doesn't answer any more".into())
}

fn odd() -> Fault {
    Fault::Lost("the other computer answered something that isn't SFTP".into())
}

fn receive(from: &mut impl Read) -> io::Result<(u8, Vec<u8>)> {
    let mut head = [0; 5];
    from.read_exact(&mut head)?;
    let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
    if !(1..=LONGEST).contains(&length) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut rest = vec![0; length - 1];
    from.read_exact(&mut rest)?;
    Ok((head[4], rest))
}

// --- A line to another computer ---

/// Who waits for which answer. Nothing once the line is gone.
type Waits = Arc<Mutex<Option<HashMap<u32, Sender<Answer>>>>>;

/// One running `ssh`. It ends with this, and also when Cell does, since its input ends then.
pub(crate) struct Line {
    to: Mutex<Option<ChildStdin>>,
    /// Its number, until it ends by itself. After that the number may be another's.
    process: Arc<Mutex<Option<i32>>>,
    waits: Waits,
    next: AtomicU32,
    used: Mutex<Instant>,
    /// What the server can do apart from the usual.
    more: Vec<String>,
}

/// An answer that's on its way.
struct Coming<'a>(&'a Line, Receiver<Answer>);

impl Coming<'_> {
    fn wait(self) -> Told<Answer> {
        self.1.recv_timeout(PATIENCE.0).map_err(|e| {
            if e == RecvTimeoutError::Timeout {
                self.0.end();
            }
            lost()
        })
    }
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Who and where, as someone would write it for `ssh`: `name`, `me@name` or `me@name:2222`. Gives back the port apart.
/// Anything that `ssh` could take for an option, or a shell for more than a name, isn't one.
pub(crate) fn host(written: &str) -> Result<(&str, Option<u16>), String> {
    let (at, port) = match written.split_once(':') {
        Some((at, port)) => (at, Some(port.parse::<u16>().ok().filter(|p| *p > 0))),
        None => (written, None),
    };
    let (user, name) = at.split_once('@').map_or((None, at), |(u, n)| (Some(u), n));
    let fine = |s: &str| !s.is_empty() && s.len() < 254 && !s.starts_with(['-', '.']) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    if !fine(name) || !user.is_none_or(fine) || port == Some(None) {
        return Err(format!("\"{}\" isn't a computer's name. Write it as for ssh, such as me@studio.local", written.chars().filter(|c| !c.is_control()).take(100).collect::<String>()));
    }
    Ok((at, port.flatten()))
}

/// What `ssh` said, for someone who has to do something about it.
fn why(host: &str, said: &str) -> String {
    let (at, port) = self::host(host).unwrap_or((host, None));
    let by_hand = port.map_or_else(|| format!("ssh {at}"), |p| format!("ssh -p {p} {at}"));
    let last = || said.lines().map(str::trim).rfind(|l| !l.is_empty()).map(|l| l.chars().filter(|c| !c.is_control()).take(300).collect::<String>());
    if said.contains("HOST IDENTIFICATION HAS CHANGED") {
        format!("{host} isn't the computer that it was: its key has changed. Find out why before you go on, and then see what `{by_hand}` says in a terminal")
    } else if said.contains("Host key verification failed") || said.contains("host key is known for") {
        format!("This computer doesn't know {host} yet. Run `{by_hand}` in a terminal once, and check there that it's the right one")
    } else if said.contains("Permission denied") || said.contains("Too many authentication failures") {
        format!("{host} doesn't let you in by itself. `{by_hand}` has to work in a terminal without asking for anything, so with a key that's ready to use")
    } else if said.contains("subsystem request failed") {
        format!("{host} doesn't offer its files over SSH. It needs SFTP, which is usually on")
    } else {
        last().map_or_else(|| format!("{host} can't be reached"), |l| format!("{host} can't be reached: {l}"))
    }
}

impl Line {
    fn open(host: &str) -> Result<Arc<Self>, String> {
        let (at, port) = self::host(host)?;
        let mut ssh = Command::new("ssh");
        // Nothing may ask, nothing may be agreed to here, and it's for files alone, whatever the settings of `ssh` say.
        for option in ["BatchMode=yes", "StrictHostKeyChecking=yes", "UpdateHostKeys=no", "ConnectTimeout=10", "ServerAliveInterval=15", "ServerAliveCountMax=3", "ClearAllForwardings=yes", "ForwardAgent=no", "ForwardX11=no", "Tunnel=no",
            "PermitLocalCommand=no", "RemoteCommand=none", "ControlMaster=no", "ControlPath=none", "LogLevel=ERROR"] {
            ssh.args(["-o", option]);
        }
        if let Some(port) = port {
            ssh.args(["-p", &port.to_string()]);
        }
        ssh.args(["-T", "-s", "--", at, "sftp"]).env("LC_ALL", "C").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = ssh.spawn().map_err(|e| if e.kind() == io::ErrorKind::NotFound { "ssh isn't installed on this computer".into() } else { format!("ssh: {e}") })?;
        let (mut to, mut from, mut errors) = (child.stdin.take().expect("piped"), BufReader::with_capacity(1 << 16, child.stdout.take().expect("piped")), child.stderr.take().expect("piped"));
        let (said, process) = (Arc::new(Mutex::new(String::new())), Arc::new(Mutex::new(Some(child.id() as i32))));
        let (heard, runs) = (said.clone(), process.clone());
        let listens = thread::spawn(move || {
            let mut piece = [0; 1024];
            while let Ok(n @ 1..) = errors.read(&mut piece) {
                let mut said = lock(&heard);
                if said.len() < 16 * 1024 {
                    said.push_str(&String::from_utf8_lossy(&piece[..n]));
                }
            }
        });
        let waits: Waits = Arc::new(Mutex::new(Some(HashMap::new())));
        let (first, hello) = channel();
        let answers = waits.clone();
        thread::spawn(move || {
            if let Ok(version) = receive(&mut from) {
                let _ = first.send(version);
                while let Ok((kind, mut rest)) = receive(&mut from) {
                    if rest.len() < 4 {
                        break;
                    }
                    let id = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]);
                    rest.drain(..4);
                    // Nobody may wait for it any more, such as for a file that was closed.
                    if let Some(wait) = lock(&answers).as_mut().and_then(|w| w.remove(&id)) {
                        let _ = wait.send(Answer { kind, rest: rest.into() });
                    }
                }
            }
            // Its errors are read before anyone hears that it's over.
            lock(&runs).take();
            over(&mut child);
            let _ = listens.join();
            drop(first);
            lock(&answers).take();
        });
        let quit = |mut to: Option<ChildStdin>| {
            drop(to.take());
            end(&process);
            why(host, &lock(&said))
        };
        // Version 3, which is what everyone speaks.
        if to.write_all(&[0, 0, 0, 5, 1, 0, 0, 0, 3]).is_err() {
            // What it says comes with its end.
            let _ = hello.recv_timeout(PATIENCE.1);
            return Err(quit(Some(to)));
        }
        let more = match hello.recv_timeout(PATIENCE.1) {
            Ok((2, rest)) => {
                let mut rest = Answer { kind: 2, rest: rest.into() };
                let _ = rest.u32();
                let mut more = Vec::new();
                while let (Some(name), Some(_)) = (rest.bytes(), rest.bytes()) {
                    more.push(String::from_utf8_lossy(&name).into_owned());
                }
                more
            }
            _ => return Err(quit(Some(to))),
        };
        let line = Arc::new(Self { to: Mutex::new(Some(to)), process: process.clone(), waits, next: AtomicU32::new(1), used: Mutex::new(Instant::now()), more });
        watch(Arc::downgrade(&line));
        Ok(line)
    }

    fn lives(&self) -> bool {
        lock(&self.waits).is_some()
    }

    fn end(&self) {
        lock(&self.waits).take();
        lock(&self.to).take();
        end(&self.process);
    }

    fn send(&self, packet: Packet) -> Told<Coming<'_>> {
        let (tell, hear) = channel();
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        lock(&self.waits).as_mut().ok_or_else(|| lost())?.insert(id, tell);
        *lock(&self.used) = Instant::now();
        let sent = lock(&self.to).as_mut().is_some_and(|to| to.write_all(&packet.done(id)).is_ok());
        if sent { Ok(Coming(self, hear)) } else { Err(lost()) }
    }

    fn ask(&self, packet: Packet) -> Told<Answer> {
        self.send(packet)?.wait()
    }

    /// Where a path really is, with no link left in it.
    pub fn real(&self, path: &str) -> Told<String> {
        let mut said = self.ask(Packet::new(16).text(path))?.of(104)?;
        said.u32();
        String::from_utf8(said.bytes().ok_or_else(odd)?).map_err(|_| Fault::No("its path isn't text".into()))
    }

    /// What's at each of these paths itself, links included, all asked at once.
    pub fn look(&self, paths: &[String]) -> Told<Vec<Option<About>>> {
        let coming: Vec<_> = paths.iter().map(|p| self.send(Packet::new(7).text(p))).collect::<Result<_, _>>()?;
        coming.into_iter().map(|c| match c.wait()?.of(105) {
            Ok(mut said) => said.about().map(Some).ok_or_else(odd),
            Err(Fault::None) => Ok(None),
            Err(e) => Err(e),
        }).collect()
    }

    pub fn open_file(self: &Arc<Self>, path: &str, how: u32, mode: Option<u32>) -> Told<Handle> {
        self.handle(Packet::new(3).text(path).u32(how).mode(mode))
    }

    fn handle(self: &Arc<Self>, ask: Packet) -> Told<Handle> {
        let id = self.ask(ask)?.of(102)?.bytes().ok_or_else(odd)?;
        Ok(Handle { line: self.clone(), id })
    }

    /// What's in a folder, apart from what has a name that isn't text.
    pub fn list(self: &Arc<Self>, path: &str) -> Told<Vec<(String, About)>> {
        let folder = self.handle(Packet::new(11).text(path))?;
        let mut all = Vec::new();
        loop {
            let said = self.ask(Packet::new(12).bytes(&folder.id))?;
            if said.is_end() {
                return Ok(all);
            }
            let mut said = said.of(104)?;
            for _ in 0..said.u32().ok_or_else(odd)? {
                let (name, _, about) = (said.bytes().ok_or_else(odd)?, said.bytes().ok_or_else(odd)?, said.about().ok_or_else(odd)?);
                // A name with a / in it would be another path.
                if let Ok(name) = String::from_utf8(name) && !matches!(&*name, "" | "." | "..") && !name.contains('/') {
                    all.push((name, about));
                }
            }
        }
    }

    pub fn make_folder(&self, path: &str) -> Told<()> {
        self.ask(Packet::new(14).text(path).mode(None))?.done()
    }

    pub fn remove(&self, path: &str, folder: bool) -> Told<()> {
        self.ask(Packet::new(if folder { 15 } else { 13 }).text(path))?.done()
    }

    /// Gives a file another name, in place of what has that name.
    pub fn rename(&self, from: &str, to: &str) -> Told<()> {
        if self.more.iter().any(|m| m == REPLACE) {
            return self.ask(Packet::new(200).text(REPLACE).text(from).text(to))?.done();
        }
        // Without that, a server may say no where there's a file already. Taking that away first could lose both.
        self.ask(Packet::new(18).text(from).text(to))?.done()
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        self.end();
    }
}

fn end(process: &Mutex<Option<i32>>) {
    if let Some(number) = lock(process).take() {
        // Nobody waited for it yet, so this is its number still.
        unsafe { libc::kill(number, libc::SIGTERM) };
    }
}

/// Waits for a process whose output has ended, and no longer than a moment.
fn over(child: &mut Child) {
    for _ in 0..100 {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Ends a line that nobody uses.
fn watch(line: Weak<Line>) {
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(20));
        let Some(line) = line.upgrade().filter(|l| l.lives()) else { return };
        if lock(&line.used).elapsed() > IDLE {
            return line.end();
        }
    });
}

// --- An open file ---

pub(crate) struct Handle {
    line: Arc<Line>,
    id: Vec<u8>,
}

impl Handle {
    pub fn about(&self) -> Told<About> {
        self.line.ask(Packet::new(8).bytes(&self.id))?.of(105)?.about().ok_or_else(odd)
    }

    pub fn set_mode(&self, mode: u32) -> Told<()> {
        self.line.ask(Packet::new(10).bytes(&self.id).mode(Some(mode)))?.done()
    }

    /// Has the other computer put it on its disk, if it can be asked to.
    pub fn sync(&self) -> Told<()> {
        if !self.line.more.iter().any(|m| m == SYNC) {
            return Ok(());
        }
        self.line.ask(Packet::new(200).text(SYNC).bytes(&self.id))?.done()
    }

    /// Reads it from `at` on, and no more than `length`.
    pub fn reader(self, at: u64, length: u64) -> Reader {
        Reader { file: self, at, end: at.saturating_add(length), coming: VecDeque::new(), have: VecDeque::new() }
    }

    pub fn writer(&self) -> Writer<'_> {
        Writer { file: self, at: 0, coming: VecDeque::new() }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.line.send(Packet::new(4).bytes(&std::mem::take(&mut self.id)));
    }
}

fn failed(e: Fault) -> io::Error {
    io::Error::other(match e {
        Fault::None => "it isn't there any more".into(),
        Fault::No(why) | Fault::Lost(why) => why,
    })
}

/// An open file that's asked for some way ahead, since each answer takes a while to come.
pub(crate) struct Reader {
    file: Handle,
    /// What to ask for next, and where that ends.
    at: u64,
    end: u64,
    coming: VecDeque<(u64, usize, Receiver<Answer>)>,
    have: VecDeque<u8>,
}

impl Reader {
    fn ask(&self, at: u64, length: usize) -> io::Result<Receiver<Answer>> {
        Ok(self.file.line.send(Packet::new(5).bytes(&self.file.id).u64(at).u32(length as u32)).map_err(failed)?.1)
    }
}

impl Read for Reader {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        while self.have.is_empty() {
            while self.coming.len() < AHEAD && self.at < self.end {
                let length = PIECE.min((self.end - self.at) as usize);
                let coming = self.ask(self.at, length)?;
                self.coming.push_back((self.at, length, coming));
                self.at += length as u64;
            }
            let Some((at, length, coming)) = self.coming.pop_front() else { return Ok(0) };
            let said = Coming(&self.file.line, coming).wait().map_err(failed)?;
            if said.is_end() {
                // It became shorter meanwhile.
                self.coming.clear();
                self.at = self.end;
                return Ok(0);
            }
            let data = said.of(103).and_then(|mut d| d.bytes().filter(|d| !d.is_empty() && d.len() <= length).ok_or_else(odd)).map_err(failed)?;
            if data.len() < length {
                // A server can give less than it was asked for. The rest comes before what's asked for already.
                let (at, length) = (at + data.len() as u64, length - data.len());
                let coming = self.ask(at, length)?;
                self.coming.push_front((at, length, coming));
            }
            self.have = data.into();
        }
        self.have.read(into)
    }
}

/// Writes an open file from its start, with several pieces under way.
pub(crate) struct Writer<'a> {
    file: &'a Handle,
    at: u64,
    coming: VecDeque<Receiver<Answer>>,
}

impl Writer<'_> {
    fn settle(&mut self, leave: usize) -> io::Result<()> {
        while self.coming.len() > leave {
            let coming = self.coming.pop_front().expect("there's one");
            Coming(&self.file.line, coming).wait().and_then(Answer::done).map_err(failed)?;
        }
        Ok(())
    }
}

impl Write for Writer<'_> {
    fn write(&mut self, all: &[u8]) -> io::Result<usize> {
        self.settle(AHEAD - 1)?;
        let piece = &all[..all.len().min(PIECE)];
        let sent = self.file.line.send(Packet::new(6).bytes(&self.file.id).u64(self.at).bytes(piece)).map_err(failed)?;
        self.coming.push_back(sent.1);
        self.at += piece.len() as u64;
        Ok(piece.len())
    }

    /// Waits until the other computer has all of it.
    fn flush(&mut self) -> io::Result<()> {
        self.settle(0)
    }
}

// --- All lines ---

#[derive(Default)]
struct Slot {
    line: Option<Arc<Line>>,
    failed: Option<(Instant, String)>,
}

/// The lines that are open, one for each computer, for all apps.
#[derive(Default)]
pub(crate) struct Lines(Mutex<HashMap<String, Arc<Mutex<Slot>>>>);

impl Lines {
    /// The line to this computer, which opens if it has to.
    pub fn to(&self, host: &str) -> Result<Arc<Line>, String> {
        let slot = lock(&self.0).entry(host.to_owned()).or_default().clone();
        // Who comes while it opens waits for the same one.
        let mut slot = lock(&slot);
        if let Some(line) = slot.line.as_ref().filter(|l| l.lives()) {
            return Ok(line.clone());
        }
        slot.line = None;
        if let Some((_, why)) = slot.failed.as_ref().filter(|(when, _)| when.elapsed() < AGAIN) {
            return Err(why.clone());
        }
        let line = Line::open(host);
        slot.failed = line.as_ref().err().map(|e| (Instant::now(), e.clone()));
        slot.line = line.as_ref().ok().cloned();
        line
    }

    /// Ends the lines to all other computers, and forgets what failed, so that the next try is a real one.
    pub fn keep(&self, hosts: &[String]) {
        let gone: Vec<_> = {
            let mut all = lock(&self.0);
            let gone = all.iter().filter(|(h, _)| !hosts.contains(h)).map(|(_, s)| s.clone()).collect();
            all.retain(|h, _| hosts.contains(h));
            gone
        };
        for slot in gone {
            // One that's opening ends by itself, once nobody has it.
            if let Ok(mut slot) = slot.try_lock() && let Some(line) = slot.line.take() {
                line.end();
            }
        }
    }

    pub fn retry(&self, host: &str) {
        let slot = lock(&self.0).get(host).cloned();
        if let Some(slot) = slot {
            lock(&slot).failed = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_name_is_a_computer() {
        for (written, is) in [("studio", ("studio", None)), ("me@studio.local", ("me@studio.local", None)), ("me@10.0.0.2:2222", ("me@10.0.0.2", Some(2222)))] {
            assert_eq!(host(written), Ok(is));
        }
        for written in ["", "-oProxyCommand=x", "me@-oX", "-l@studio", "a b", "a;b", "$(id)", "`id`", "a@b@c", "me@", "@studio", "studio:", "studio:0", "studio:70000", "a:1:2", "../x", "a/b", "a%h", "a\nb", "st\u{fc}dio"] {
            assert!(host(written).is_err(), "{written}");
        }
    }

    #[test]
    fn what_makes_no_sense_is_an_error() {
        let answer = |kind, rest: &[u8]| Answer { kind, rest: rest.to_vec().into() };
        assert_eq!(answer(101, &[0, 0, 0, 0]).done(), Ok(()));
        assert_eq!(answer(101, &[0, 0, 0, 2]).done(), Err(Fault::None));
        assert!(matches!(answer(101, &[0, 0, 0, 3, 0, 0, 0, 0]).done(), Err(Fault::No(_))));
        assert!(answer(101, &[0, 0, 0, 1]).is_end() && !answer(101, &[0, 0]).is_end() && !answer(103, &[0, 0, 0, 1]).is_end());
        assert!(matches!(answer(101, &[0]).done(), Err(Fault::Lost(_))) && matches!(answer(103, &[]).done(), Err(Fault::Lost(_))));
        // More is announced than there is.
        assert_eq!(answer(103, &[0xff, 0xff, 0xff, 0xff, 1]).bytes(), None);
        assert_eq!(answer(105, &[0x80, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]).about(), None);
        assert_eq!(answer(105, &[0, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0, 9, 0, 0, 0x81, 0xa4]).about(), Some(About { size: Some(9), mode: Some(0o100_644), modified: None }));
        for length in [0_u32, 0xffff_ffff] {
            assert!(receive(&mut [&length.to_be_bytes()[..], &[1; 64]].concat().as_slice()).is_err());
        }
    }

    #[test]
    fn what_ssh_says_becomes_something_to_do() {
        for (said, means) in [("Host key verification failed.\n", "in a terminal once"), ("me@x: Permission denied (publickey).", "without asking for anything"), ("@@@\nWARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!\nHost key verification failed.", "its key has changed"), ("subsystem request failed on channel 0", "needs SFTP"), ("", "x:22 can't be reached"), ("a\nno route\n\n", "can't be reached: no route")] {
            assert!(why("x:22", said).contains(means), "{said}: {}", why("x:22", said));
        }
        assert!(why("me@x:2222", "Host key verification failed").contains("`ssh -p 2222 me@x`"));
    }
}

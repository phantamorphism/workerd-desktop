//! Folders that someone chose for an app, on this computer or on another one. The app asks for one by its name in `app.json` and never
//! learns where it is, and each call here looks up afresh what was chosen, so taking a folder away counts at once.
//!
//! A path is walked one name at a time, each from the folder that's open already, and no link is followed. So there's
//! no way out of the folder, also when something in it is swapped for a link while this looks.
//!
//! On another computer that can't be had: SFTP knows only whole paths, and follows links in them. So there this looks at
//! each part before and after it opens something, and again before something gets its name. Whoever can change files there
//! at the right moment could still get between, so this keeps an app in and not someone who's on that computer.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, Stat, fchmod, fstat, mkdirat, open, openat, renameat, statat, unlinkat};
use rustix::io::Errno;
use serde::Serialize;
use serde_json::{Value, json};

use crate::config::Folder;
use crate::http::{Head, Stream, answer};
use crate::sftp::{self, Fault, Line, Lines};
use crate::{clock, decode, random_hex};

/// Where a folder is. Its path has no links on the way.
#[derive(Debug, Clone, PartialEq)]
pub enum FolderAt {
    Here(PathBuf),
    /// On another computer, by the name that `ssh` knows it by.
    There { host: String, path: String },
}

/// What someone chose.
#[derive(Debug, Clone, PartialEq)]
pub struct Chosen {
    pub place: FolderAt,
    /// Whether the app may change and delete what's in it. It also has to ask for that.
    pub write: bool,
    /// Why the app can't have it after all, such as that Cell's own data is in there by now.
    pub refused: Option<String>,
}

const INSIDE: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY).union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);
/// What a file is called until all of it is there.
const PART: &str = ".cell-write-";
const DAY: i64 = 86_400_000;
/// How many entries a list has, and can have.
const ENTRIES: (usize, usize) = (1000, 10_000);

#[derive(Debug, Serialize)]
struct Entry {
    name: String,
    kind: &'static str,
    /// For files only.
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<u64>,
    /// In milliseconds since 1970.
    modified: i64,
    /// Another one once the file has changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    etag: Option<String>,
}

/// The fields of Stat have other types on each system.
#[allow(clippy::unnecessary_cast)]
fn about(name: &str, s: &Stat) -> Entry {
    let kind = match FileType::from_raw_mode(s.st_mode) {
        FileType::RegularFile => "file",
        FileType::Directory => "folder",
        FileType::Symlink => "link",
        _ => "other",
    };
    let (seconds, nanos) = (s.st_mtime as i64, s.st_mtime_nsec as i64);
    let file = kind == "file";
    Entry {
        name: name.to_owned(),
        kind,
        size: file.then_some(s.st_size as u64),
        modified: seconds * 1000 + nanos / 1_000_000,
        etag: file.then(|| format!("\"{:x}-{:x}-{:x}\"", s.st_ino as u64, s.st_size as u64, i128::from(seconds) * 1_000_000_000 + i128::from(nanos))),
    }
}

/// The names in a path. An empty one is the folder itself.
fn names(path: &str) -> Result<Vec<&str>, String> {
    let all: Vec<_> = if path.is_empty() { Vec::new() } else { path.split('/').collect() };
    if all.iter().any(|n| matches!(*n, "" | "." | "..") || n.contains('\0')) {
        return Err(format!("\"{path}\" isn't a path in the folder. Give the names with a / between them, such as 2026/cat.jpg"));
    }
    Ok(all)
}

fn why(what: &str, e: Errno) -> String {
    match e {
        Errno::ACCESS | Errno::PERM if cfg!(target_os = "macos") => format!("{what}: macOS doesn't let Cell in there. Allow it in System Settings, under Privacy & Security, Files and Folders"),
        Errno::ACCESS | Errno::PERM => format!("{what}: the system doesn't let Cell do that there"),
        e => format!("{what}: {}", io::Error::from(e)),
    }
}

fn is_link(at: &OwnedFd, name: &str) -> bool {
    statat(at, name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|s| FileType::from_raw_mode(s.st_mode) == FileType::Symlink)
}

fn link(path: &str) -> String {
    format!("{path} is a link, and Cell doesn't follow those in a folder that someone chose")
}

/// Goes down through these folders, and makes those that are missing if `make` says so. Nothing if one isn't there.
fn walk(root: OwnedFd, folders: &[&str], make: bool) -> Result<Option<OwnedFd>, String> {
    let mut at = root;
    for (i, name) in folders.iter().enumerate() {
        let path = || folders[..=i].join("/");
        if make {
            match mkdirat(&at, *name, Mode::from_raw_mode(0o777)) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(e) => return Err(why(&path(), e)),
            }
        }
        at = match openat(&at, *name, INSIDE, Mode::empty()) {
            Ok(next) => next,
            Err(Errno::NOENT) => return Ok(None),
            Err(Errno::NOTDIR | Errno::LOOP) if is_link(&at, name) => return Err(link(&path())),
            Err(Errno::NOTDIR) if make => return Err(format!("{} is a file, so nothing can be in it", path())),
            Err(Errno::NOTDIR) => return Ok(None),
            Err(e) => return Err(why(&path(), e)),
        };
    }
    Ok(Some(at))
}

/// What's at a path, by the folder that it's in and its own name there.
struct Spot<'a> {
    folder: OwnedFd,
    name: &'a str,
    path: &'a str,
}

impl<'a> Spot<'a> {
    fn find(root: OwnedFd, path: &'a str, make: bool) -> Result<Option<Self>, String> {
        let names = names(path)?;
        let Some((name, folders)) = names.split_last() else { return Err("that's the folder itself. Name something in it".into()) };
        Ok(walk(root, folders, make)?.map(|folder| Self { folder, name, path }))
    }

    fn look(&self) -> Result<Option<Stat>, String> {
        match statat(&self.folder, self.name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(s) => Ok(Some(s)),
            Err(Errno::NOENT) => Ok(None),
            Err(e) => Err(why(self.path, e)),
        }
    }

    /// What a file says of itself. Anything else there is a mistake.
    fn file(&self) -> Result<Option<Stat>, String> {
        let Some(s) = self.look()? else { return Ok(None) };
        match FileType::from_raw_mode(s.st_mode) {
            FileType::RegularFile => Ok(Some(s)),
            FileType::Directory => Err(format!("{} is a folder", self.path)),
            FileType::Symlink => Err(link(self.path)),
            _ => Err(format!("{} isn't an ordinary file", self.path)),
        }
    }

    fn open(&self) -> Result<Option<(File, Entry)>, String> {
        if self.file()?.is_none() {
            return Ok(None);
        }
        // It may be something else by now, and then this doesn't wait for it to answer.
        let file = match openat(&self.folder, self.name, OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC, Mode::empty()) {
            Ok(file) => file,
            Err(Errno::NOENT) => return Ok(None),
            Err(Errno::LOOP) => return Err(link(self.path)),
            Err(e) => return Err(why(self.path, e)),
        };
        let about = about(self.name, &fstat(&file).map_err(|e| why(self.path, e))?);
        if about.kind == "file" { Ok(Some((file.into(), about))) } else { Err(format!("{} isn't an ordinary file", self.path)) }
    }
}

/// A file that isn't whole yet. It goes again unless it gets its name.
struct Part<'a> {
    spot: &'a Spot<'a>,
    name: String,
    done: bool,
}

impl Drop for Part<'_> {
    fn drop(&mut self) {
        if !self.done {
            let _ = unlinkat(&self.spot.folder, self.name.as_str(), AtFlags::empty());
        }
    }
}

/// The part of a file that a `Range` header means: where it starts and how long it is. Nothing means all of it.
fn part_of(range: Option<&str>, size: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some((from, to)) = range.and_then(|r| r.trim().strip_prefix("bytes=")).filter(|r| !r.contains(',')).and_then(|r| r.split_once('-')) else { return Ok(None) };
    let (from, to) = match (from.trim().parse::<u64>(), to.trim().parse::<u64>()) {
        (Ok(from), Ok(to)) if to >= from => (from, to.min(size.saturating_sub(1))),
        (Ok(from), Err(_)) if to.trim().is_empty() => (from, size.saturating_sub(1)),
        // The last so many.
        (Err(_), Ok(last)) if from.trim().is_empty() => (if last == 0 { size } else { size.saturating_sub(last) }, size.saturating_sub(1)),
        // What can't be read counts as not being there.
        _ => return Ok(None),
    };
    if from >= size { Err(()) } else { Ok(Some((from, to - from + 1))) }
}

/// Passes bytes on for as long as `goes_on` says. An error at either side ends it.
fn pass(mut from: impl Read, mut to: impl Write, goes_on: impl Fn() -> bool) -> io::Result<()> {
    let mut piece = vec![0; 1 << 18];
    loop {
        let n = match from.read(&mut piece) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if !goes_on() {
            return Err(io::Error::other("the folder was taken away"));
        }
        to.write_all(&piece[..n])?;
    }
}

/// Takes away what writes left.
fn sweep(folder: &OwnedFd) {
    for e in Dir::read_from(folder).into_iter().flatten().flatten() {
        let Ok(name) = e.file_name().to_str() else { continue };
        if name.starts_with(PART) && statat(folder, name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|s| is_left(&about(name, &s))) {
            let _ = unlinkat(folder, name, AtFlags::empty());
        }
    }
}

/// A file that's open to be read.
enum Opened {
    Here(File),
    There(sftp::Handle),
}

/// A chosen folder on another computer.
struct Far {
    line: Arc<Line>,
    root: String,
}

/// What another computer says of something there. It has no number of its own for a file, and times only in seconds.
fn about_far(name: &str, a: &sftp::About) -> Entry {
    let kind = match a.mode.map(|m| m & 0o170_000) {
        Some(0o100_000) => "file",
        Some(0o040_000) => "folder",
        Some(0o120_000) => "link",
        _ => "other",
    };
    let (size, modified) = (a.size.unwrap_or(0), a.modified.unwrap_or(0));
    let file = kind == "file";
    Entry { name: name.to_owned(), kind, size: file.then_some(size), modified: i64::from(modified) * 1000, etag: file.then(|| format!("\"{size:x}-{modified:x}\"")) }
}

impl Far {
    /// The whole path of something in here.
    fn at(&self, names: &[&str]) -> String {
        names.iter().fold(self.root.clone(), |at, name| at + "/" + name)
    }

    /// Looks at each folder on the way and at what's at its end, which is nothing if it isn't there. `None` means that one of
    /// the folders isn't there. None of them may be a link.
    fn look(&self, names: &[&str]) -> Result<Option<Option<Entry>>, String> {
        let paths: Vec<_> = (1..=names.len()).map(|n| self.at(&names[..n])).collect();
        let found = self.line.look(&paths).map_err(|e| e.say(&names.join("/")))?;
        let last = names.len() - 1;
        for (i, found) in found.iter().enumerate() {
            let entry = found.as_ref().map(|a| about_far(names[i], a));
            if i == last {
                return Ok(Some(entry));
            }
            match entry.as_ref().map(|e| e.kind) {
                Some("folder") => {}
                Some("link") => return Err(link(&names[..=i].join("/"))),
                _ => return Ok(None),
            }
        }
        Ok(None)
    }

    /// The same for a folder, which has to be one. An empty path is the chosen one.
    fn is_folder(&self, names: &[&str]) -> Result<bool, String> {
        if names.is_empty() {
            return Ok(true);
        }
        match self.look(names)?.flatten().map(|e| e.kind) {
            Some("folder") => Ok(true),
            Some("link") => Err(link(&names.join("/"))),
            _ => Ok(false),
        }
    }

    /// An ordinary file, or nothing. Anything else is a mistake.
    fn file(&self, names: &[&str]) -> Result<Option<Entry>, String> {
        let path = names.join("/");
        match self.look(names)?.flatten() {
            Some(e) if e.kind == "file" => Ok(Some(e)),
            Some(e) if e.kind == "folder" => Err(format!("{path} is a folder")),
            Some(e) if e.kind == "link" => Err(link(&path)),
            Some(_) => Err(format!("{path} isn't an ordinary file")),
            None => Ok(None),
        }
    }

    /// Whether the other computer still finds this in the folder. It follows every link for that in one go, so this also
    /// tells when something on the way became one between two looks.
    fn within(&self, names: &[&str]) -> Result<bool, String> {
        match self.line.real(&self.at(names)) {
            Ok(real) => Ok(real.strip_prefix(&*self.root).is_some_and(|r| names.is_empty() || r.starts_with('/'))),
            Err(Fault::None) => Ok(false),
            Err(e) => Err(e.say(&names.join("/"))),
        }
    }

    fn list(&self, names: &[&str], sweeps: bool) -> Result<Option<Vec<Entry>>, String> {
        let (at, what) = (self.at(names), if names.is_empty() { "the folder".to_owned() } else { names.join("/") });
        if !self.is_folder(names)? {
            return Ok(None);
        }
        let all = match self.line.list(&at) {
            Ok(all) => all,
            Err(Fault::None) => return Ok(None),
            Err(e) => return Err(e.say(&what)),
        };
        // It may have become a link in between.
        if !self.is_folder(names)? || !self.within(names)? {
            return Ok(None);
        }
        let all: Vec<_> = all.iter().map(|(name, a)| about_far(name, a)).collect();
        if sweeps {
            all.iter().filter(|e| is_left(e)).for_each(|e| drop(self.line.remove(&format!("{at}/{}", e.name), false)));
        }
        Ok(Some(all))
    }

    fn stat(&self, names: &[&str]) -> Result<Option<Entry>, String> {
        if names.is_empty() {
            let it = self.line.look(std::slice::from_ref(&self.root)).map_err(|e| e.say("the folder"))?;
            return Ok(it.first().and_then(|a| a.as_ref()).map(|a| about_far("", a)));
        }
        Ok(self.look(names)?.flatten())
    }

    fn open(&self, path: &str) -> Result<Option<(sftp::Handle, Entry)>, String> {
        let names = named(path)?;
        if self.file(&names)?.is_none() {
            return Ok(None);
        }
        let file = match self.line.open_file(&self.at(&names), sftp::READ, None) {
            Ok(file) => file,
            Err(Fault::None) => return Ok(None),
            Err(e) => return Err(e.say(path)),
        };
        // What was opened has to be what's there, with no link on the way, both before and after.
        let (opened, there) = (about_far(names[names.len() - 1], &file.about().map_err(|e| e.say(path))?), self.file(&names)?);
        match there {
            Some(there) if opened.kind == "file" && there.etag == opened.etag && self.within(&names)? => Ok(Some((file, opened))),
            Some(_) => Err(format!("{path} changed while it was opened. Try again")),
            None => Ok(None),
        }
    }

    fn write(&self, path: &str, body: &mut impl Read, goes_on: impl Fn() -> bool) -> Result<Value, String> {
        let names = named(path)?;
        let (name, folders) = names.split_last().expect("it has a name");
        for n in 1..=folders.len() {
            if !self.is_folder(&folders[..n])? {
                let made = self.line.make_folder(&self.at(&folders[..n]));
                if !self.is_folder(&folders[..n])? {
                    let at = folders[..n].join("/");
                    return Err(match self.look(&folders[..n])?.flatten() {
                        Some(_) => format!("{at} is a file, so nothing can be in it"),
                        None => made.err().unwrap_or(Fault::None).say(&at),
                    });
                }
            }
        }
        let before = self.line.look(&[self.at(&names)]).map_err(|e| e.say(path))?.pop().flatten();
        self.file(&names)?;
        let part = self.at(folders) + "/" + PART + &random_hex()?[..16];
        // What takes the place of a file that others can't read is for nobody else meanwhile either.
        let file = self.line.open_file(&part, sftp::MAKE, before.as_ref().map(|_| 0o600)).map_err(|e| e.say(path))?;
        let all = (|| {
            if !self.is_folder(folders)? || !self.within(folders)? {
                return Err(format!("{path}: its folder was taken away meanwhile"));
            }
            let mut to = file.writer();
            pass(body, &mut to, &goes_on).and_then(|()| to.flush()).map_err(|e| format!("{path}: {e}"))?;
            if let Some(mode) = before.and_then(|b| b.mode) {
                // Who can read it, and whether it's a program, stays.
                let _ = file.set_mode(mode & 0o777);
            }
            file.sync().map_err(|e| e.say(path))?;
            let after = about_far(name, &file.about().map_err(|e| e.say(path))?);
            drop(file);
            // Nothing else may have taken the place meanwhile.
            self.file(&names)?;
            if !self.within(folders)? {
                return Err(format!("{path}: its folder was taken away meanwhile"));
            }
            if !goes_on() {
                return Err(format!("{path}: the folder was taken away"));
            }
            self.line.rename(&part, &self.at(&names)).map_err(|e| e.say(path))?;
            Ok(json!(after))
        })();
        if all.is_err() {
            let _ = self.line.remove(&part, false);
        }
        all
    }

    fn delete(&self, path: &str) -> Result<bool, String> {
        let names = named(path)?;
        let Some(it) = self.look(&names)?.flatten() else { return Ok(false) };
        let (at, folder) = (self.at(&names), it.kind == "folder");
        match self.line.remove(&at, folder) {
            Ok(()) => Ok(true),
            Err(Fault::None) => Ok(false),
            Err(e) if folder => {
                // All that SFTP says is that it didn't work.
                let left = self.list(&names, true)?.unwrap_or_default();
                if left.iter().any(|e| !is_left(e)) {
                    return Err(format!("{path} has something in it. Delete that first"));
                }
                if left.is_empty() { Err(e.say(path)) } else { self.line.remove(&at, true).map(|()| true).map_err(|e| e.say(path)) }
            }
            Err(e) => Err(e.say(path)),
        }
    }
}

/// The names in the path of something in the folder, and not of the folder itself.
fn named(path: &str) -> Result<Vec<&str>, String> {
    names(path).and_then(|n| if n.is_empty() { Err("that's the folder itself. Name something in it".into()) } else { Ok(n) })
}

/// Whether this is what a write left that was cut off together with Cell. One that's under way is never this old.
fn is_left(e: &Entry) -> bool {
    e.kind == "file" && clock::now() - e.modified > DAY && e.name.strip_prefix(PART).is_some_and(|r| r.len() == 16 && r.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Looks for a folder on another computer. Gives back where it really is, and the home folder there.
pub(crate) fn look_there(lines: &Lines, host: &str, path: &str) -> Result<(String, String), String> {
    lines.retry(host);
    let line = lines.to(host)?;
    // A path that starts nowhere starts at home there, and that's also what people mean by ~.
    let path = match path.trim() { "" | "~" => ".", p => p.strip_prefix("~/").unwrap_or(p) };
    let real = line.real(path).map_err(|e| if e == Fault::None { format!("there is no {path} on {host}") } else { e.say(path) })?;
    let it = line.look(std::slice::from_ref(&real)).map_err(|e| e.say(&real))?.pop().flatten();
    match it.map(|a| about_far("", &a).kind) {
        Some("folder") if real.starts_with('/') => Ok((real, line.real(".").map_err(|e| e.say("the home folder"))?)),
        Some(_) => Err(format!("{real} isn't a folder on {host}")),
        None => Err(format!("there is no {path} on {host}")),
    }
}

/// One call of an app about one of its folders.
pub(crate) struct Call<'a> {
    /// The folder's name in `app.json`, and what that says.
    pub name: &'a str,
    pub asks: &'a Folder,
    /// Looks up what's chosen now.
    pub chosen: &'a dyn Fn() -> Option<Chosen>,
    pub lines: &'a Lines,
}

/// The chosen folder, ready to use.
enum Root {
    Here(OwnedFd),
    There(Far),
}

impl Call<'_> {
    fn open(&self, chosen: &Chosen) -> Result<Root, String> {
        if let Some(why) = &chosen.refused {
            return Err(format!("the folder for {} can't be used: {why}", self.name));
        }
        let gone = || format!("the folder that was chosen for {} isn't there now", self.name);
        match &chosen.place {
            FolderAt::Here(path) => open(path, INSIDE, Mode::empty()).map(Root::Here).map_err(|e| match e {
                Errno::NOENT | Errno::NOTDIR | Errno::LOOP => gone(),
                e => why(&format!("the folder for {}", self.name), e),
            }),
            FolderAt::There { host, path } => {
                // An app isn't told which computer that is.
                let line = self.lines.to(host).map_err(|_| format!("the computer with the folder for {} can't be reached now. Cell's settings of this app say why", self.name))?;
                // A server may also say where something would be that isn't there.
                match line.real(path).and_then(|real| Ok((real == *path, line.look(std::slice::from_ref(&real))?.pop().flatten()))) {
                    Ok((true, Some(a))) if about_far("", &a).kind == "folder" => Ok(Root::There(Far { line, root: path.clone() })),
                    Ok(_) | Err(Fault::None) => Err(gone()),
                    Err(e) => Err(e.say(&format!("the folder for {}", self.name))),
                }
            }
        }
    }

    /// The chosen folder, open, to read or to write in.
    fn root(&self, write: bool) -> Result<(Chosen, Root), String> {
        let chosen = (self.chosen)().ok_or_else(|| format!("no folder is chosen for {}. Someone can do that in Cell, in this app's settings", self.name))?;
        if write && !self.asks.write {
            return Err(format!("the folder for {} is only to read. Writing needs \"write\": true in app.json", self.name));
        }
        if write && !chosen.write {
            return Err(format!("the folder for {} is only to read, until someone allows changes in this app's settings", self.name));
        }
        let root = self.open(&chosen)?;
        Ok((chosen, root))
    }

    /// Whether what was chosen when a call began still is.
    fn still(&self, then: &Chosen) -> bool {
        (self.chosen)().as_ref() == Some(then)
    }

    fn info(&self) -> Value {
        let Some(chosen) = (self.chosen)() else { return Value::Null };
        // Its own name, and not where it is, which has the name of a computer's user in it.
        let path = match &chosen.place { FolderAt::Here(path) => path, FolderAt::There { path, .. } => Path::new(path) };
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        json!({ "name": name, "write": self.asks.write && chosen.write, "available": self.open(&chosen).is_ok() })
    }

    fn list(&self, path: &str, limit: usize, cursor: Option<&str>) -> Result<Value, String> {
        let (chosen, root) = self.root(false)?;
        let (names, sweeps) = (names(path)?, self.asks.write && chosen.write);
        let wanted = |name: &str| !matches!(name, "." | "..") && !name.starts_with(PART) && cursor.is_none_or(|c| name > c);
        let root = match root {
            Root::Here(root) => root,
            Root::There(far) => {
                let Some(all) = far.list(&names, sweeps)? else { return Ok(Value::Null) };
                let mut all: Vec<_> = all.into_iter().filter(|e| wanted(&e.name)).collect();
                all.sort_unstable_by(|a, b| a.name.cmp(&b.name));
                let more = all.len() > limit;
                all.truncate(limit);
                let next = all.last().filter(|_| more).map(|e| e.name.clone());
                return Ok(json!({ "entries": all, "cursor": next }));
            }
        };
        let Some(folder) = walk(root, &names, false)? else { return Ok(Value::Null) };
        let mut left = false;
        let at = |e| why(if path.is_empty() { "the folder" } else { path }, e);
        let mut all = Vec::new();
        for e in Dir::read_from(&folder).map_err(at)? {
            let e = e.map_err(at)?;
            // One that isn't text can't be asked for either.
            let Ok(name) = e.file_name().to_str() else { continue };
            left |= name.starts_with(PART);
            if wanted(name) {
                all.push(name.to_owned());
            }
        }
        if left && sweeps {
            sweep(&folder);
        }
        all.sort_unstable();
        let more = all.len() > limit;
        all.truncate(limit);
        let next = all.last().filter(|_| more).cloned();
        let entries: Vec<_> = all.iter().filter_map(|name| Some(about(name, &statat(&folder, name.as_str(), AtFlags::SYMLINK_NOFOLLOW).ok()?))).collect();
        Ok(json!({ "entries": entries, "cursor": next }))
    }

    fn stat(&self, path: &str) -> Result<Value, String> {
        let root = match self.root(false)?.1 {
            Root::Here(root) => root,
            Root::There(far) => return Ok(json!(far.stat(&names(path)?)?)),
        };
        if path.is_empty() {
            return Ok(json!(about("", &fstat(&root).map_err(|e| why("the folder", e))?)));
        }
        let Some(spot) = Spot::find(root, path, false)? else { return Ok(Value::Null) };
        Ok(json!(spot.look()?.map(|s| about(spot.name, &s))))
    }

    fn read(&self, path: &str, range: Option<&str>, mut to: &Stream) -> Result<io::Result<()>, String> {
        let (chosen, root) = self.root(false)?;
        let found = match root {
            Root::Here(root) => Spot::find(root, path, false)?.map(|s| s.open()).transpose()?.flatten().map(|(file, about)| (Opened::Here(file), about)),
            Root::There(far) => far.open(path)?.map(|(file, about)| (Opened::There(file), about)),
        };
        let Some((file, about)) = found else {
            return Ok(answer(to, 404, &[], b"there is no such file"));
        };
        let size = about.size.unwrap_or(0);
        let Ok(part) = part_of(range, size) else {
            return Ok(answer(to, 416, &[("Content-Range", &format!("bytes */{size}"))], b""));
        };
        let (from, length) = part.unwrap_or((0, size));
        let mut head = format!("HTTP/1.1 {} \r\nContent-Length: {length}\r\nContent-Type: application/octet-stream\r\nAccept-Ranges: bytes\r\n", if part.is_some() { 206 } else { 200 });
        if part.is_some() {
            head += &format!("Content-Range: bytes {from}-{}/{size}\r\n", from + length - 1);
        }
        head += &format!("ETag: {}\r\nConnection: close\r\n\r\n", about.etag.unwrap_or_default());
        Ok((|| {
            to.write_all(head.as_bytes())?;
            match file {
                Opened::Here(mut file) => {
                    file.seek(SeekFrom::Start(from))?;
                    pass(file.take(length), to, || self.still(&chosen))
                }
                Opened::There(file) => pass(file.reader(from, length), to, || self.still(&chosen)),
            }
        })())
    }

    fn write(&self, path: &str, body: &mut impl Read) -> Result<Value, String> {
        let (chosen, root) = self.root(true)?;
        let root = match root {
            Root::Here(root) => root,
            Root::There(far) => return far.write(path, body, || self.still(&chosen)),
        };
        let spot = Spot::find(root, path, true)?.ok_or_else(|| format!("{path}: its folder was taken away meanwhile"))?;
        let before = spot.file()?;
        let mut part = Part { spot: &spot, name: format!("{PART}{}", &random_hex()?[..16]), done: false };
        let at = |e| why(path, e);
        // What takes the place of a file that others can't read is for nobody else meanwhile either.
        let mode = Mode::from_raw_mode(if before.is_some() { 0o600 } else { 0o666 });
        let fd = openat(&spot.folder, part.name.as_str(), OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC, mode).map_err(at)?;
        let mut file = File::from(fd);
        pass(body, &mut file, || self.still(&chosen)).map_err(|e| format!("{path}: {e}"))?;
        if let Some(before) = before {
            // Who can read it, and whether it's a program, stays. Not every disk knows of that.
            let _ = fchmod(&file, Mode::from_raw_mode(before.st_mode & 0o777));
        }
        file.sync_all().map_err(|e| format!("{path}: {e}"))?;
        let after = about(spot.name, &fstat(&file).map_err(at)?);
        // Nothing else may have taken the place meanwhile. A rename would replace a link, and not what it leads to.
        spot.file()?;
        if !self.still(&chosen) {
            return Err(format!("{path}: the folder was taken away"));
        }
        renameat(&spot.folder, part.name.as_str(), &spot.folder, spot.name).map_err(at)?;
        part.done = true;
        Ok(json!(after))
    }

    /// Takes away a file, a link, or a folder with nothing in it. Says whether there was one.
    fn delete(&self, path: &str) -> Result<Value, String> {
        let root = match self.root(true)?.1 {
            Root::Here(root) => root,
            Root::There(far) => return far.delete(path).map(Value::from),
        };
        let Some(spot) = Spot::find(root, path, false)? else { return Ok(false.into()) };
        let Some(s) = spot.look()? else { return Ok(false.into()) };
        let how = if FileType::from_raw_mode(s.st_mode) == FileType::Directory { AtFlags::REMOVEDIR } else { AtFlags::empty() };
        let mut done = unlinkat(&spot.folder, spot.name, how);
        if matches!(done, Err(Errno::NOTEMPTY | Errno::EXIST)) && let Ok(folder) = openat(&spot.folder, spot.name, INSIDE, Mode::empty()) {
            sweep(&folder);
            done = unlinkat(&spot.folder, spot.name, how);
        }
        match done {
            Ok(()) => Ok(true.into()),
            Err(Errno::NOENT) => Ok(false.into()),
            Err(Errno::NOTEMPTY | Errno::EXIST) => Err(format!("{path} has something in it. Delete that first")),
            Err(e) => Err(why(path, e)),
        }
    }

    /// Answers `/folders/<name>/<call>?path=...`.
    pub fn answer(&self, head: &Head, from: BufReader<&Stream>) -> io::Result<()> {
        self.carry_out(None, head, from)
    }

    /// The same for one file in the folder, and nothing else there, whatever the call says.
    pub fn answer_one(&self, file: &str, head: &Head, from: BufReader<&Stream>) -> io::Result<()> {
        self.carry_out(Some(file), head, from)
    }

    fn carry_out(&self, only: Option<&str>, head: &Head, from: BufReader<&Stream>) -> io::Result<()> {
        let to = *from.get_ref();
        // Files can be large, and come from somewhere slow.
        to.patience(None)?;
        let (path, query) = head.target.split_once('?').unwrap_or((&head.target, ""));
        // Decoded once, here. What's encoded twice is a name with a % in it.
        let asked = |name: &str| query.split('&').filter_map(|p| p.split_once('=')).find(|(n, _)| *n == name).map(|(_, v)| decode(&v.replace('+', " ")));
        let at = only.map(str::to_owned).or_else(|| asked("path")).unwrap_or_default();
        let mut body = head.stream(from);
        let said = match (head.method.as_str(), path.rsplit('/').next().unwrap_or("")) {
            (_, "info" | "list") | ("DELETE", _) if only.is_some() => Err("no such call".into()),
            ("GET", "info") => Ok(self.info()),
            ("GET", "list") => self.list(&at, asked("limit").and_then(|l| l.parse().ok()).unwrap_or(ENTRIES.0).clamp(1, ENTRIES.1), asked("cursor").as_deref()),
            ("GET", "stat") => self.stat(&at),
            ("GET", "file") => match self.read(&at, head.get("range"), to) {
                Ok(done) => return done,
                Err(e) => Err(e),
            },
            ("PUT", "file") => head.whole(&mut body).and_then(|mut all| self.write(&at, &mut all)),
            ("DELETE", "file") => self.delete(&at),
            _ => Err("no such call".into()),
        };
        match said {
            Ok(value) => answer(to, 200, &[("Content-Type", "application/json")], value.to_string().as_bytes()),
            Err(e) => {
                answer(to, 400, &[], e.as_bytes())?;
                // Closing with some of the body unread would cut off the answer.
                io::copy(&mut body, &mut io::sink()).map(drop)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::Path;

    struct Temp(PathBuf);
    impl Temp {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("wdt-folders-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("in/sub")).unwrap();
            fs::write(dir.join("in/a.txt"), "inside").unwrap();
            fs::write(dir.join("secret.txt"), "outside").unwrap();
            Self(dir.canonicalize().unwrap())
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn with<T>(root: &Path, write: (bool, bool), f: impl FnOnce(&Call) -> T) -> T {
        let chosen = Chosen { place: FolderAt::Here(root.to_owned()), write: write.1, refused: None };
        f(&Call { name: "files", asks: &Folder { about: "x".into(), write: write.0 }, chosen: &|| Some(chosen.clone()), lines: &Lines::default() })
    }

    fn text(call: &Call, path: &str) -> Result<Option<String>, String> {
        let Root::Here(root) = call.root(false)?.1 else { unreachable!() };
        Ok(Spot::find(root, path, false)?.map(|s| s.open()).transpose()?.flatten().map(|(f, _)| io::read_to_string(f).unwrap()))
    }

    #[test]
    fn no_path_leads_out() {
        let temp = Temp::new("paths");
        with(&temp.0.join("in"), (true, true), |c| {
            assert_eq!(text(c, "a.txt"), Ok(Some("inside".into())));
            for path in ["../secret.txt", "sub/../../secret.txt", "sub/../a.txt", "./a.txt", "/etc/passwd", "//a.txt", "a.txt/", "sub//x", "..", ".", "a\0b"] {
                let refused = |e: String| e.contains("isn't a path in the folder");
                assert!(text(c, path).is_err_and(refused), "read {path}");
                assert!(c.stat(path).is_err_and(refused), "stat {path}");
                assert!(c.list(path, 10, None).is_err_and(refused), "list {path}");
                assert!(c.write(path, &mut "x".as_bytes()).is_err_and(refused), "write {path}");
                assert!(c.delete(path).is_err_and(refused), "delete {path}");
            }
            // Those are names like any other here, and nothing has them.
            for path in ["%2e%2e/secret.txt", "..%2fsecret.txt", "..\\secret.txt", "\u{ff0e}\u{ff0e}/secret.txt"] {
                assert_eq!(text(c, path), Ok(None), "{path}");
            }
            c.write("..%2fsecret.txt", &mut "mine".as_bytes()).unwrap();
            assert_eq!(fs::read_to_string(temp.0.join("in/..%2fsecret.txt")).unwrap(), "mine");
            assert!(c.delete("").is_err() && c.write("", &mut "x".as_bytes()).is_err());
        });
        assert_eq!(fs::read_to_string(temp.0.join("secret.txt")).unwrap(), "outside");
    }

    #[test]
    fn no_link_is_followed() {
        let temp = Temp::new("links");
        let root = temp.0.join("in");
        symlink("../secret.txt", root.join("file")).unwrap();
        symlink("..", root.join("up")).unwrap();
        symlink("a.txt", root.join("near")).unwrap();
        symlink("../new.txt", root.join("dangling")).unwrap();
        with(&root, (true, true), |c| {
            let refused = |e: String| e.contains("is a link");
            for path in ["file", "up/secret.txt", "near", "dangling", "up"] {
                assert!(text(c, path).is_err_and(refused), "read {path}");
                assert!(c.write(path, &mut "x".as_bytes()).is_err_and(refused), "write {path}");
            }
            assert!(c.list("up", 10, None).is_err_and(refused) && c.write("up/new/x", &mut "x".as_bytes()).is_err_and(refused) && c.delete("up/secret.txt").is_err_and(refused));
            assert_eq!(c.stat("file").unwrap()["kind"], "link");
            // Deleting one takes the link, and not what it leads to.
            assert_eq!(c.delete("file"), Ok(true.into()));
        });
        assert_eq!(fs::read_to_string(temp.0.join("secret.txt")).unwrap(), "outside");
        assert!(!temp.0.join("new.txt").exists() && !temp.0.join("new").exists());
        // The folder itself may have become one since it was chosen.
        symlink(&root, temp.0.join("moved")).unwrap();
        with(&temp.0.join("moved"), (true, true), |c| {
            assert!(text(c, "a.txt").is_err_and(|e| e.contains("isn't there now")));
            assert_eq!(c.info()["available"], false);
        });
    }

    #[test]
    fn a_link_that_comes_and_goes_never_lets_anything_out() {
        let temp = Temp::new("race");
        let root = temp.0.join("in");
        fs::create_dir(temp.0.join("other")).unwrap();
        fs::write(temp.0.join("other/a.txt"), "outside").unwrap();
        fs::write(root.join("sub/a.txt"), "inside").unwrap();
        symlink(temp.0.join("other"), root.join("link")).unwrap();
        let stop = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                // Swaps the two, again and again.
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    let _ = fs::rename(root.join("sub"), root.join("aside"));
                    let _ = fs::rename(root.join("link"), root.join("sub"));
                    let _ = fs::rename(root.join("sub"), root.join("link"));
                    let _ = fs::rename(root.join("aside"), root.join("sub"));
                }
            });
            let mut seen = [0; 3];
            with(&root, (true, true), |c| {
                for _ in 0..20_000 {
                    match text(c, "sub/a.txt") {
                        Ok(Some(text)) => { assert_eq!(text, "inside"); seen[0] += 1 }
                        Ok(None) => seen[1] += 1,
                        Err(_) => seen[2] += 1,
                    }
                }
            });
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            // Otherwise this tried nothing.
            assert!(seen.iter().all(|n| *n > 0), "{seen:?}");
        });
    }

    #[test]
    fn it_writes_only_where_both_say_so_and_whole_or_not_at_all() {
        let temp = Temp::new("write");
        let root = temp.0.join("in");
        for (write, says) in [((false, true), "\"write\": true"), ((true, false), "until someone allows")] {
            with(&root, write, |c| {
                assert!(c.write("a.txt", &mut "x".as_bytes()).is_err_and(|e| e.contains(says)) && c.delete("a.txt").is_err_and(|e| e.contains(says)));
                assert_eq!(c.info()["write"], false);
            });
        }
        fs::set_permissions(root.join("a.txt"), fs::Permissions::from_mode(0o750)).unwrap();
        with(&root, (true, true), |c| {
            let made = c.write("a.txt", &mut "longer than before".as_bytes()).unwrap();
            assert_eq!((&made["size"], made == c.stat("a.txt").unwrap()), (&18.into(), true));
            assert_eq!(fs::metadata(root.join("a.txt")).unwrap().permissions().mode() & 0o777, 0o750);
            c.write("new/deep/b.txt", &mut "b".as_bytes()).unwrap();
            assert!(c.write("a.txt/x", &mut "x".as_bytes()).is_err() && c.write("sub", &mut "x".as_bytes()).is_err());
            struct Cut(bool);
            impl Read for Cut {
                fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
                    if std::mem::replace(&mut self.0, true) { return Err(io::ErrorKind::UnexpectedEof.into()) }
                    into[0] = b'x';
                    Ok(1)
                }
            }
            assert!(c.write("a.txt", &mut Cut(false)).is_err());
            assert_eq!(text(c, "a.txt"), Ok(Some("longer than before".into())));
            assert!(c.delete("new").is_err_and(|e| e.contains("has something in it")) && c.delete("new/deep/b.txt") == Ok(true.into()) && c.delete("new/deep") == Ok(true.into()) && c.delete("new/deep") == Ok(false.into()));
        });
        assert!(fs::read_dir(&root).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with(PART)));
    }

    #[test]
    fn what_a_killed_write_left_goes_after_a_day() {
        let temp = Temp::new("left");
        let root = temp.0.join("in");
        let (old, new, theirs) = (root.join(format!("sub/{PART}0123456789abcdef")), root.join(format!("{PART}0123456789abcdef")), root.join(format!("{PART}notes")));
        for (file, age) in [(&old, 2), (&new, 0), (&theirs, 2)] {
            File::create(file).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(age * 86_400)).unwrap();
        }
        with(&root, (true, false), |c| drop(c.list("sub", 10, None).unwrap()));
        assert!(old.exists(), "only where it may write");
        with(&root, (true, true), |c| {
            c.list("", 10, None).unwrap();
            assert_eq!(c.delete("sub"), Ok(true.into()));
        });
        assert!(new.exists() && theirs.exists());
    }

    #[test]
    fn a_list_comes_in_parts() {
        let temp = Temp::new("list");
        let root = temp.0.join("list");
        fs::create_dir(&root).unwrap();
        (0..25).for_each(|n| fs::write(root.join(format!("{n:02}")), "").unwrap());
        fs::write(root.join(format!("{PART}x")), "").unwrap();
        with(&root, (false, false), |c| {
            let (mut all, mut cursor) = (Vec::new(), None::<String>);
            loop {
                let said = c.list("", 10, cursor.as_deref()).unwrap();
                all.extend(said["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_owned()));
                let Some(next) = said["cursor"].as_str() else { break };
                cursor = Some(next.to_owned());
            }
            assert_eq!(all, (0..25).map(|n| format!("{n:02}")).collect::<Vec<_>>());
            assert_eq!(c.list("nowhere", 10, None), Ok(Value::Null));
        });
    }

    #[test]
    fn ranges() {
        for (range, part) in [("bytes=0-3", Ok(Some((0, 4)))), ("bytes=5-", Ok(Some((5, 5)))), ("bytes=-3", Ok(Some((7, 3)))), ("bytes=-30", Ok(Some((0, 10)))), ("bytes=8-99", Ok(Some((8, 2)))), ("bytes=10-", Err(())), ("bytes=-0", Err(())), ("bytes=3-1", Ok(None)), ("bytes=0-1,3-4", Ok(None)), ("lines=1-2", Ok(None))] {
            assert_eq!(part_of(Some(range), 10), part, "{range}");
        }
        assert_eq!((part_of(None, 10), part_of(Some("bytes=0-"), 0)), (Ok(None), Err(())));
    }
}

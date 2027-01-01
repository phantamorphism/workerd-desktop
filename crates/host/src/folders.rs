//! Folders on this computer that someone chose for an app. The app asks for one by its name in `app.json` and never
//! learns where it is, and each call here looks up afresh what was chosen, so taking a folder away counts at once.
//!
//! A path is walked one name at a time, each from the folder that's open already, and no link is followed. So there's
//! no way out of the folder, also when something in it is swapped for a link while this looks.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::os::fd::OwnedFd;
use std::path::PathBuf;

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, Stat, fchmod, fstat, mkdirat, open, openat, renameat, statat, unlinkat};
use rustix::io::Errno;
use serde::Serialize;
use serde_json::{Value, json};

use crate::config::Folder;
use crate::http::{Head, Stream, answer};
use crate::{clock, decode, random_hex};

/// What someone chose.
#[derive(Debug, Clone, PartialEq)]
pub struct Chosen {
    pub path: PathBuf,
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

/// A body that ends with a certain word. Without that it was cut off, and that's an error.
struct Whole<R> {
    from: R,
    end: Vec<u8>,
    /// What came, with what may be the start of the end.
    held: Vec<u8>,
    over: bool,
}

impl<R: Read> Read for Whole<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        while !self.over && self.held.len() <= self.end.len() {
            let mut piece = vec![0; 1 << 18];
            match self.from.read(&mut piece)? {
                0 if self.held == self.end => self.over = true,
                0 => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "what was to be written broke off")),
                n => self.held.extend_from_slice(&piece[..n]),
            }
        }
        if self.over {
            return Ok(0);
        }
        let n = into.len().min(self.held.len() - self.end.len());
        into[..n].copy_from_slice(&self.held[..n]);
        self.held.drain(..n);
        Ok(n)
    }
}

/// Takes away what a write left that was cut off together with Cell. One that's under way is never this old.
fn sweep(folder: &OwnedFd) {
    let now = clock::now();
    for e in Dir::read_from(folder).into_iter().flatten().flatten() {
        let ours = e.file_name().to_str().is_ok_and(|n| n.strip_prefix(PART).is_some_and(|r| r.len() == 16 && r.bytes().all(|b| b.is_ascii_hexdigit())));
        let old = || statat(folder, e.file_name(), AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|s| { let a = about("", &s); a.kind == "file" && now - a.modified > DAY });
        if ours && old() {
            let _ = unlinkat(folder, e.file_name(), AtFlags::empty());
        }
    }
}

/// One call of an app about one of its folders.
pub(crate) struct Call<'a> {
    /// The folder's name in `app.json`, and what that says.
    pub name: &'a str,
    pub asks: &'a Folder,
    /// Looks up what's chosen now.
    pub chosen: &'a dyn Fn() -> Option<Chosen>,
}

impl Call<'_> {
    fn open(&self, chosen: &Chosen) -> Result<OwnedFd, String> {
        if let Some(why) = &chosen.refused {
            return Err(format!("the folder for {} can't be used: {why}", self.name));
        }
        open(&chosen.path, INSIDE, Mode::empty()).map_err(|e| match e {
            Errno::NOENT | Errno::NOTDIR | Errno::LOOP => format!("the folder that was chosen for {} isn't there now", self.name),
            e => why(&format!("the folder for {}", self.name), e),
        })
    }

    /// The chosen folder, open, to read or to write in.
    fn root(&self, write: bool) -> Result<(Chosen, OwnedFd), String> {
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
        // Its own name, and not where it is, which has the name of this computer's user in it.
        let name = chosen.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        json!({ "name": name, "write": self.asks.write && chosen.write, "available": self.open(&chosen).is_ok() })
    }

    fn list(&self, path: &str, limit: usize, cursor: Option<&str>) -> Result<Value, String> {
        let (chosen, root) = self.root(false)?;
        let Some(folder) = walk(root, &names(path)?, false)? else { return Ok(Value::Null) };
        let mut left = false;
        let at = |e| why(if path.is_empty() { "the folder" } else { path }, e);
        let mut all = Vec::new();
        for e in Dir::read_from(&folder).map_err(at)? {
            let e = e.map_err(at)?;
            // One that isn't text can't be asked for either.
            let Ok(name) = e.file_name().to_str() else { continue };
            left |= name.starts_with(PART);
            if !matches!(name, "." | "..") && !name.starts_with(PART) && cursor.is_none_or(|c| name > c) {
                all.push(name.to_owned());
            }
        }
        if left && self.asks.write && chosen.write {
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
        let (_, root) = self.root(false)?;
        if path.is_empty() {
            return Ok(json!(about("", &fstat(&root).map_err(|e| why("the folder", e))?)));
        }
        let Some(spot) = Spot::find(root, path, false)? else { return Ok(Value::Null) };
        Ok(json!(spot.look()?.map(|s| about(spot.name, &s))))
    }

    fn read(&self, path: &str, range: Option<&str>, mut to: &Stream) -> Result<io::Result<()>, String> {
        let (chosen, root) = self.root(false)?;
        let Some((mut file, about)) = Spot::find(root, path, false)?.map(|s| s.open()).transpose()?.flatten() else {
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
            file.seek(SeekFrom::Start(from))?;
            to.write_all(head.as_bytes())?;
            pass(file.take(length), to, || self.still(&chosen))
        })())
    }

    fn write(&self, path: &str, body: &mut impl Read) -> Result<Value, String> {
        let (chosen, root) = self.root(true)?;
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
        let (_, root) = self.root(true)?;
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
        let to = *from.get_ref();
        // Files can be large, and come from somewhere slow.
        to.patience(None)?;
        let (path, query) = head.target.split_once('?').unwrap_or((&head.target, ""));
        // Decoded once, here. What's encoded twice is a name with a % in it.
        let asked = |name: &str| query.split('&').filter_map(|p| p.split_once('=')).find(|(n, _)| *n == name).map(|(_, v)| decode(&v.replace('+', " ")));
        let at = asked("path").unwrap_or_default();
        let mut body = head.stream(from);
        let said = match (head.method.as_str(), path.rsplit('/').next().unwrap_or("")) {
            ("GET", "info") => Ok(self.info()),
            ("GET", "list") => self.list(&at, asked("limit").and_then(|l| l.parse().ok()).unwrap_or(ENTRIES.0).clamp(1, ENTRIES.1), asked("cursor").as_deref()),
            ("GET", "stat") => self.stat(&at),
            ("GET", "file") => match self.read(&at, head.get("range"), to) {
                Ok(done) => return done,
                Err(e) => Err(e),
            },
            ("PUT", "file") => match head.get("cell-end").filter(|e| !e.is_empty()) {
                Some(end) => self.write(&at, &mut Whole { from: &mut body, end: end.into(), held: Vec::new(), over: false }),
                None => Err("no such call".into()),
            },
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
        let chosen = Chosen { path: root.to_owned(), write: write.1, refused: None };
        f(&Call { name: "files", asks: &Folder { about: "x".into(), write: write.0 }, chosen: &|| Some(chosen.clone()) })
    }

    fn text(call: &Call, path: &str) -> Result<Option<String>, String> {
        let (_, root) = call.root(false)?;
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
    fn a_body_without_its_end_is_not_whole() {
        /// Comes in pieces of this many bytes.
        struct Slow<'a>(&'a [u8], usize);
        impl Read for Slow<'_> {
            fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
                let n = self.1.min(self.0.len()).min(into.len());
                into[..n].copy_from_slice(&self.0[..n]);
                self.0 = &self.0[n..];
                Ok(n)
            }
        }
        for piece in [1, 2, 3, 7, 100] {
            let read = |text: &str| io::read_to_string(Whole { from: Slow(text.as_bytes(), piece), end: b"END".into(), held: Vec::new(), over: false }).map_err(|e| e.kind());
            assert_eq!((read("helloEND"), read("END"), read("ENDEND"), read("ENEND")), (Ok("hello".into()), Ok(String::new()), Ok("END".into()), Ok("EN".into())), "{piece}");
            for cut in ["", "hello", "helloEN", "ENDx"] {
                assert_eq!(read(cut), Err(io::ErrorKind::UnexpectedEof), "{cut} {piece}");
            }
        }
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

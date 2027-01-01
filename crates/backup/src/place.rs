//! Where copies go: anything that keeps bytes under a name.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{Answer, at};

/// Names are parts with a slash between them. A name that ends in one stands for all that start with it.
pub trait Place: Send + Sync {
    /// The names under this one, without it, and how long each is.
    fn list(&self, under: &str) -> Answer<Vec<(String, u64)>>;
    /// The first parts of the names under this one.
    fn folders(&self, under: &str) -> Answer<Vec<String>>;
    fn get(&self, name: &str) -> Answer<Option<Vec<u8>>>;
    /// Keeps it whole or not at all. What had the name before is gone. `last` is for what says that all the others
    /// are there: when this returns, it and they would survive a power cut.
    fn put(&self, name: &str, bytes: &[u8], last: bool) -> Answer<()>;
    /// It's no error when it isn't there.
    fn delete(&self, name: &str) -> Answer<()>;
    /// How many of these are worth doing at once.
    fn at_once(&self) -> usize;
}

/// Says that a folder is one for copies, so that a disk that isn't connected doesn't look like one with no copies.
const MARK: &str = "cell-backup.json";

/// A folder on this computer, or on a disk or a server that it sees as one.
#[derive(Debug)]
pub struct Folder {
    root: PathBuf,
    count: AtomicU64,
}

impl Folder {
    /// Takes a folder that exists into use. Files that are in it already stay as they are.
    pub fn begin(root: &Path) -> Answer<Self> {
        if !root.is_absolute() {
            return Err("give the whole path of the folder".into());
        }
        if !root.is_dir() {
            return Err(format!("{}: there is no such folder", root.display()));
        }
        let place = Self { root: root.to_owned(), count: AtomicU64::new(0) };
        if !root.join(MARK).exists() {
            place.put(MARK, b"{ \"about\": \"Copies of the data of apps in Cell. Cell reads and tidies this folder itself.\", \"format\": 1 }\n", true)?;
        }
        Ok(place)
    }

    /// One that's in use.
    pub fn open(root: &Path) -> Answer<Self> {
        if !root.join(MARK).is_file() {
            return Err(format!("the folder for backups, {}, isn't there. If it's on another disk, connect that", root.display()));
        }
        Ok(Self { root: root.to_owned(), count: AtomicU64::new(0) })
    }

    fn walk(&self, folder: &Path, under: &str, all: &mut Vec<(String, u64)>) -> Answer<()> {
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(at(folder)(e)),
        };
        for entry in entries {
            let entry = entry.map_err(at(folder))?;
            let name = format!("{under}{}", entry.file_name().to_string_lossy());
            let about = match entry.metadata() {
                Ok(about) => about,
                // Someone else tidies up.
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => return Err(at(&entry.path())(e)),
            };
            if about.is_dir() {
                self.walk(&entry.path(), &format!("{name}/"), all)?;
            } else if !name.ends_with(PART) {
                all.push((name, about.len()));
            }
        }
        Ok(())
    }
}

/// How a file ends that isn't whole yet.
const PART: &str = ".part";

impl Place for Folder {
    fn list(&self, under: &str) -> Answer<Vec<(String, u64)>> {
        let mut all = Vec::new();
        self.walk(&self.root.join(under), "", &mut all)?;
        Ok(all)
    }

    fn folders(&self, under: &str) -> Answer<Vec<String>> {
        let folder = self.root.join(under);
        match fs::read_dir(&folder) {
            Ok(all) => Ok(all.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(at(&folder)(e)),
        }
    }

    fn get(&self, name: &str) -> Answer<Option<Vec<u8>>> {
        let file = self.root.join(name);
        match fs::read(&file) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(at(&file)(e)),
        }
    }

    fn put(&self, name: &str, bytes: &[u8], last: bool) -> Answer<()> {
        let file = self.root.join(name);
        let folder = file.parent().expect("inside the root");
        // The root itself has to be there. Making it would fill the folder under a disk that isn't connected.
        if !self.root.is_dir() {
            return Err(format!("{}: there is no such folder", self.root.display()));
        }
        // What apps keep is for this user only, whatever the folder around it says.
        fs::DirBuilder::new().recursive(true).mode(0o700).create(folder).map_err(at(folder))?;
        let part = folder.join(format!("{}-{}{PART}", std::process::id(), self.count.fetch_add(1, Ordering::Relaxed)));
        let write = || -> std::io::Result<()> {
            let mut to = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&part)?;
            to.write_all(bytes)?;
            if last { to.sync_all()? } else { flush(&to)? }
            fs::rename(&part, &file)?;
            if last { File::open(folder)?.sync_all() } else { Ok(()) }
        };
        write().map_err(|e| {
            let _ = fs::remove_file(&part);
            at(&file)(e)
        })
    }

    fn delete(&self, name: &str) -> Answer<()> {
        let file = self.root.join(name);
        match fs::remove_file(&file) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(at(&file)(e)),
            _ => Ok(()),
        }
    }

    fn at_once(&self) -> usize {
        4
    }
}

/// Hands a file to the disk. On a Mac this leaves out the wait for the disk's own cache, which takes long for every
/// small file. `File::sync_all` has that, and is for the last one.
pub(crate) fn flush(file: &File) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: the file is open for as long as this runs.
    if unsafe { libc::fsync(file.as_raw_fd()) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

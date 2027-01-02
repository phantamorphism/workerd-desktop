//! Puts other data in the place of an app's own, in a way that an interruption at any point leaves one or the other,
//! whole. The new data is made ready beside the old, and then two renames swap them. What was there before is kept
//! until someone takes it away.

use std::fs::{self, File};
use std::path::{Path, PathBuf};

/// In the folder with every app's data. An app's id has no dot at its start, so this is no app's.
const FOLDER: &str = ".restore";
const READY: &str = "new";
const BEFORE: &str = "old-";
/// What's in an app's folder and belongs to this computer, not to the data. It stays when the data goes: the port, who
/// gets in, what someone filled in for its settings, and on Linux what the app's pages keep in the webview.
pub const STAYS: [&str; 4] = ["port", "access.json", "webview", crate::settings::FILE];

/// Data that other data took the place of.
#[derive(Debug, Clone, PartialEq)]
pub struct Replaced {
    pub app: String,
    pub folder: PathBuf,
    /// When, in milliseconds since 1970.
    pub at: i64,
}

pub(crate) fn room(state: &Path, id: &str) -> PathBuf {
    state.join(FOLDER).join(id)
}

fn at(path: &Path) -> impl FnOnce(std::io::Error) -> String {
    move |e| format!("{}: {e}", path.display())
}

/// Has the disk remember what was renamed in a folder.
fn settle(folder: &Path) -> Result<(), String> {
    File::open(folder).and_then(|f| f.sync_all()).map_err(at(folder))
}

pub(crate) fn swap(state: &Path, id: &str, now: i64, mend: impl FnOnce(&Path, &Path) -> Result<(), String>) -> Result<Option<PathBuf>, String> {
    let (room, live) = (room(state, id), state.join(id));
    let new = room.join(READY);
    if !new.is_dir() {
        return Err(format!("{}: there is no data ready here", new.display()));
    }
    if !live.exists() {
        fs::rename(&new, &live).map_err(at(&live))?;
        settle(state)?;
        return Ok(None);
    }
    mend(&live, &new)?;
    let old = (now..).map(|n| room.join(format!("{BEFORE}{n}"))).find(|p| !p.exists()).expect("some number is free");
    // From here on it's done, even if this program ends right after: `recover` does the rest.
    fs::rename(&live, &old).map_err(at(&live))?;
    if let Err(e) = fs::rename(&new, &live) {
        let back = fs::rename(&old, &live);
        return Err(format!("{}: {e}{}", new.display(), back.err().map_or(String::new(), |e| format!(". What was there before is in {}: {e}", old.display()))));
    }
    bring(&old, &live)?;
    settle(&room)?;
    settle(state)?;
    Ok(Some(old))
}

/// Moves what stays from the data that was there to the data that's there now.
fn bring(old: &Path, live: &Path) -> Result<(), String> {
    for name in STAYS {
        let (from, to) = (old.join(name), live.join(name));
        if from.symlink_metadata().is_ok() && to.symlink_metadata().is_err() {
            fs::rename(&from, &to).map_err(at(&to))?;
        }
    }
    Ok(())
}

/// Finishes what was interrupted, before any app starts.
pub(crate) fn recover(state: &Path) -> Result<(), String> {
    for id in names(&state.join(FOLDER)) {
        let (room, live) = (room(state, &id), state.join(&id));
        let new = room.join(READY);
        if !live.exists() {
            let last = of(&room, &id).pop().map(|r| r.folder);
            if let Some(from) = Some(new).filter(|n| n.exists()).or(last) {
                fs::rename(&from, &live).map_err(at(&live))?;
                settle(state)?;
            }
        }
        for old in of(&room, &id).iter().rev() {
            bring(&old.folder, &live)?;
        }
        // What's left apart from old data never got to where it counted.
        for name in names(&room).into_iter().filter(|n| !n.starts_with(BEFORE)) {
            fs::remove_dir_all(room.join(name)).map_err(at(&room))?;
        }
        let _ = fs::remove_dir(&room);
    }
    let _ = fs::remove_dir(state.join(FOLDER));
    Ok(())
}

fn names(folder: &Path) -> Vec<String> {
    let all = fs::read_dir(folder).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()));
    all.map(|e| e.file_name().to_string_lossy().into_owned()).collect()
}

fn of(room: &Path, id: &str) -> Vec<Replaced> {
    let old = |name: String| Some(Replaced { app: id.to_owned(), at: name.strip_prefix(BEFORE)?.parse().ok()?, folder: room.join(&name) });
    let mut all: Vec<_> = names(room).into_iter().filter_map(old).collect();
    all.sort_by_key(|r| r.at);
    all
}

pub(crate) fn replaced(state: &Path) -> Vec<Replaced> {
    let folder = state.join(FOLDER);
    let mut all: Vec<_> = names(&folder).iter().flat_map(|id| of(&folder.join(id), id)).collect();
    all.sort_by_key(|r| r.at);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn temp(name: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("wdt-swap-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
    fn put(folder: PathBuf, what: &str) {
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("data"), what).unwrap();
    }
    fn has(folder: &Path) -> Option<String> {
        fs::read_to_string(folder.join("data")).ok()
    }

    #[test]
    fn the_data_is_swapped_and_what_was_there_is_kept() {
        let t = temp("swap");
        assert!(swap(&t.0, "a", 5, |_, _| Ok(())).is_err());
        put(room(&t.0, "a").join("new"), "one");
        assert_eq!(swap(&t.0, "a", 5, |_, _| Ok(())), Ok(None));
        fs::write(t.0.join("a/port"), "4000").unwrap();
        put(t.0.join("a/webview"), "cookies");
        for (what, before) in [("two", "one"), ("three", "two")] {
            put(room(&t.0, "a").join("new"), what);
            let old = swap(&t.0, "a", 5, |_, _| Ok(())).unwrap().unwrap();
            assert_eq!((has(&t.0.join("a")), has(&old)), (Some(what.into()), Some(before.into())));
            assert_eq!((fs::read_to_string(t.0.join("a/port")).unwrap().as_str(), has(&t.0.join("a/webview"))), ("4000", Some("cookies".into())));
        }
        assert_eq!(replaced(&t.0).iter().map(|r| (r.app.as_str(), r.at)).collect::<Vec<_>>(), [("a", 5), ("a", 6)]);
        recover(&t.0).unwrap();
        assert_eq!(replaced(&t.0).len(), 2);
    }

    #[test]
    fn an_interruption_leaves_one_or_the_other() {
        // Before the first rename: nothing has happened yet.
        let t = temp("before");
        put(t.0.join("a"), "old");
        put(room(&t.0, "a").join("new"), "new");
        put(room(&t.0, "a").join("part"), "half");
        recover(&t.0).unwrap();
        assert_eq!((has(&t.0.join("a")), t.0.join(FOLDER).exists()), (Some("old".into()), false));
        // Between the two.
        let t = temp("between");
        put(room(&t.0, "a").join("old-7"), "old");
        put(room(&t.0, "a").join("old-7/webview"), "cookies");
        put(room(&t.0, "a").join("new"), "new");
        recover(&t.0).unwrap();
        assert_eq!((has(&t.0.join("a")), has(&t.0.join("a/webview")), replaced(&t.0).len()), (Some("new".into()), Some("cookies".into()), 1));
        // The second rename failed, and so did going back.
        let t = temp("back");
        put(room(&t.0, "a").join("old-7"), "older");
        put(room(&t.0, "a").join("old-9"), "old");
        put(room(&t.0, "a").join("part"), "half");
        recover(&t.0).unwrap();
        assert_eq!((has(&t.0.join("a")), replaced(&t.0).len()), (Some("old".into()), 1));
    }
}

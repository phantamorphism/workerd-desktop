//! Copies of made-up data, to a folder and back, and what can go wrong on the way.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use cell_backup::{About, Answer, Copies, Copy, Folder, Place, Saved, Seen, What, Why, Work, count_on, take};
use rusqlite::Connection;

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Temp {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("wdt-copies-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("place")).unwrap();
        Self(dir)
    }
    fn data(&self) -> PathBuf {
        self.0.join("data")
    }
    fn copies(&self) -> Copies {
        self.of(Arc::new(Folder::begin(&self.0.join("place")).unwrap()), "me")
    }
    fn of(&self, place: Arc<dyn Place>, by: &str) -> Copies {
        Copies::new(place, "app", by, self.0.join("cache"))
    }
    fn save(&self, copies: &Copies, seen: &mut Seen, made: i64) -> Answer<Option<Saved>> {
        copies.check(seen)?;
        let Some(taken) = take(&self.data(), &self.0.join("stage"), seen, &Work::default(), || Ok(()), |()| Ok(()))? else { return Ok(None) };
        let saved = copies.save(&about(), Why::Asked, made, &taken, &Work::default())?;
        *seen = saved.seen.clone();
        Ok(Some(saved))
    }
}

fn about() -> About {
    About { app: "app".into(), name: "App".into(), version: None, workerd: "1".into(), secrets: vec!["KEY".into()] }
}

fn put(file: PathBuf, bytes: impl AsRef<[u8]>) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, bytes).unwrap();
}

/// A database as workerd leaves it when it's killed: with its log, and nothing closed.
fn database(file: &Path, rows: std::ops::Range<i64>) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let db = Connection::open(file).unwrap();
    db.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(())).unwrap();
    db.execute("CREATE TABLE IF NOT EXISTS t (n INTEGER PRIMARY KEY, pad BLOB)", []).unwrap();
    for n in rows {
        db.execute("INSERT INTO t VALUES (?1, zeroblob(3000))", [n]).unwrap();
    }
    std::mem::forget(db);
}

fn rows(file: &Path) -> i64 {
    Connection::open(file).unwrap().query_row("SELECT count(*) FROM t", [], |r| r.get(0)).unwrap()
}

/// What's in a folder, by path.
fn all(folder: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(at: &Path, under: &str, all: &mut BTreeMap<String, Vec<u8>>) {
        for e in fs::read_dir(at).unwrap().flatten() {
            let (path, kind) = (format!("{under}{}", e.file_name().to_string_lossy()), e.file_type().unwrap());
            if kind.is_dir() {
                all.insert(format!("{path}/"), Vec::new());
                walk(&e.path(), &format!("{path}/"), all);
            } else if kind.is_symlink() {
                all.insert(path, format!("-> {}", fs::read_link(e.path()).unwrap().display()).into());
            } else {
                all.insert(path, fs::read(e.path()).unwrap());
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(folder, "", &mut found);
    found
}

fn noise(length: usize, mut seed: u64) -> Vec<u8> {
    (0..length).map(|_| { seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1); (seed >> 33) as u8 }).collect()
}

#[test]
fn everything_comes_back_and_only_changes_are_sent() {
    let t = Temp::new("back");
    let (data, copies, mut seen) = (t.data(), t.copies(), Seen::default());
    let object = data.join("objects/web.A/1.sqlite");
    database(&object, 0..50);
    put(data.join("objects/web.A/metadata.sqlite"), "");
    let large = noise(3 * 1024 * 1024 + 17, 1);
    put(data.join("buckets/files/blobs/aa"), &large);
    put(data.join("buckets/files/objects/bb"), "about aa");
    put(data.join("jobs/work/1/run.json"), "{}");
    put(data.join("jobs/work/1/files/go.sh"), "#!/bin/sh");
    fs::set_permissions(data.join("jobs/work/1/files/go.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("go.sh", data.join("jobs/work/1/files/link")).unwrap();
    fs::create_dir_all(data.join("jobs/work/2/files")).unwrap();
    put(data.join("schedules.json"), "{}");
    put(data.join("something-new/later"), "a kind of data that this doesn't know");
    for passing in ["lock", "port", "build/web.js", "access.json", "schedules.json.tmp", "buckets/files/lock", "buckets/files/tmp/x"] {
        put(data.join(passing), "x");
    }
    thread::sleep(Duration::from_millis(150));
    let before = all(&data);

    let first = t.save(&copies, &mut seen, 1000).unwrap().unwrap();
    assert!(!first.same && first.copy.damaged == 0 && first.sent > large.len() as u64, "{first:?}");
    assert_eq!(all(&data), before, "the app's own files are as they were");
    assert!(!t.0.join("stage").exists());
    assert!(t.save(&copies, &mut seen, 2000).unwrap().is_none(), "nothing changed");
    // Also without having seen it before.
    let again = t.save(&copies, &mut Seen::default(), 3000).unwrap().unwrap();
    assert!(again.same && again.sent == 0 && again.copy == first.copy, "{again:?}");

    database(&object, 50..60);
    fs::remove_file(data.join("buckets/files/objects/bb")).unwrap();
    let second = t.save(&copies, &mut seen, 4000).unwrap().unwrap();
    assert!(!second.same && second.sent < 20_000, "{} bytes sent", second.sent);

    let manifest = copies.read(&first.copy).unwrap();
    assert_eq!(manifest.about.secrets, ["KEY"]);
    let back = t.0.join("first");
    copies.fill(&first.copy, &manifest, &back, &Work::default()).unwrap();
    let got = all(&back);
    for path in ["buckets/files/blobs/aa", "buckets/files/objects/bb", "jobs/work/1/files/go.sh", "jobs/work/1/files/link", "jobs/work/2/files/", "schedules.json", "something-new/later", "objects/web.A/metadata.sqlite"] {
        assert_eq!(got.get(path), before.get(path), "{path}");
    }
    assert_eq!(got.len(), 22, "{:?}", got.keys());
    assert_eq!(fs::metadata(back.join("jobs/work/1/files/go.sh")).unwrap().permissions().mode() & 0o777, 0o755);
    assert_eq!(rows(&back.join("objects/web.A/1.sqlite")), 50);
    copies.fill(&second.copy, &copies.read(&second.copy).unwrap(), &t.0.join("second"), &Work::default()).unwrap();
    assert_eq!(rows(&t.0.join("second/objects/web.A/1.sqlite")), 60);
    assert!(!t.0.join("second/buckets/files/objects/bb").exists());

    // Only this user can read them, and taking one away leaves what the other needs.
    let place = t.0.join("place/app");
    assert_eq!(fs::metadata(&place).unwrap().permissions().mode() & 0o777, 0o700);
    copies.delete(std::slice::from_ref(&first.copy)).unwrap();
    assert_eq!(copies.all().unwrap(), std::slice::from_ref(&second.copy));
    copies.fill(&second.copy, &copies.read(&second.copy).unwrap(), &t.0.join("third"), &Work::default()).unwrap();
    copies.delete(&[second.copy]).unwrap();
    assert!(all(&place).values().all(Vec::is_empty), "no pieces are left");
}

#[test]
fn what_changes_during_a_copy_is_read_again_while_the_app_is_still() {
    let t = Temp::new("race");
    let (data, copies) = (t.data(), t.copies());
    let (one, two) = (data.join("objects/web.A/1.sqlite"), data.join("objects/web.A/2.sqlite"));
    database(&one, 0..5);
    database(&two, 0..5);
    put(data.join("buckets/b/blobs/gone"), "gone");
    thread::sleep(Duration::from_millis(150));
    let hold = || {
        // The last moment before it's still.
        database(&one, 5..9);
        fs::remove_file(data.join("buckets/b/blobs/gone")).unwrap();
        put(data.join("buckets/b/blobs/new"), "new");
        Ok(())
    };
    let taken = take(&data, &t.0.join("stage"), &Seen::default(), &Work::default(), hold, |()| {
        database(&two, 5..9);
        Ok(())
    }).unwrap().unwrap();
    assert!(taken.held.is_some());
    let saved = copies.save(&about(), Why::Time, 1, &taken, &Work::default()).unwrap();
    drop(taken);
    let back = t.0.join("back");
    copies.fill(&saved.copy, &copies.read(&saved.copy).unwrap(), &back, &Work::default()).unwrap();
    assert_eq!((rows(&back.join("objects/web.A/1.sqlite")), rows(&back.join("objects/web.A/2.sqlite"))), (9, 5));
    assert!(!back.join("buckets/b/blobs/gone").exists() && back.join("buckets/b/blobs/new").exists());

    // If it went on too soon, there is no copy, and nothing stays behind.
    database(&one, 9..10);
    let broken = take(&data, &t.0.join("stage"), &Seen::default(), &Work::default(), || Ok(()), |()| Err("too soon".into()));
    assert_eq!(broken.err().as_deref(), Some("too soon"));
    assert!(!t.0.join("stage").exists());
}

#[test]
fn a_damaged_database_is_kept_and_said() {
    let t = Temp::new("damaged");
    let (data, copies, mut seen) = (t.data(), t.copies(), Seen::default());
    let (good, bad) = (data.join("objects/web.A/good.sqlite"), data.join("objects/web.A/bad.sqlite"));
    database(&good, 0..5);
    database(&bad, 0..200);
    Connection::open(&bad).unwrap().query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).unwrap();
    let mut bytes = fs::read(&bad).unwrap();
    bytes[8192..200_000].fill(7);
    fs::write(&bad, &bytes).unwrap();
    let saved = t.save(&copies, &mut seen, 1).unwrap().unwrap();
    assert_eq!(saved.copy.damaged, 1);
    let manifest = copies.read(&saved.copy).unwrap();
    assert!(manifest.items.iter().all(|i| i.damaged.is_some() == i.path.contains("bad.sqlite")), "{:?}", manifest.items);
    copies.fill(&saved.copy, &manifest, &t.0.join("back"), &Work::default()).unwrap();
    assert_eq!(rows(&t.0.join("back/objects/web.A/good.sqlite")), 5);
}

#[test]
fn a_broken_copy_is_noticed_before_anything_is_made_of_it() {
    let t = Temp::new("broken");
    let (copies, mut seen) = (t.copies(), Seen::default());
    put(t.data().join("buckets/b/blobs/a"), noise(2_500_000, 3));
    put(t.data().join("buckets/b/blobs/c"), "c");
    thread::sleep(Duration::from_millis(150));
    let saved = t.save(&copies, &mut seen, 1).unwrap().unwrap();
    let pieces: Vec<_> = all(&t.0.join("place/app/me/data")).into_iter().filter(|(_, b)| b.len() > 1000).collect();
    let (file, whole) = &pieces[0];
    let file = t.0.join("place/app/me/data").join(file);
    let fill = |to: &str| copies.fill(&saved.copy, &copies.read(&saved.copy).unwrap(), &t.0.join(to), &Work::default());

    let mut bytes = whole.clone();
    bytes[500] ^= 1;
    fs::write(&file, bytes).unwrap();
    assert!(fill("one").unwrap_err().contains("is broken"));
    assert!(!file.exists(), "a broken piece is no use, so that the next copy brings it again");
    assert!(fill("two").unwrap_err().contains("is missing"));
    // A piece that's missing is sent again with the next copy, also when its file is the same as ever.
    put(t.data().join("buckets/b/blobs/d"), "d");
    t.save(&copies, &mut seen, 2).unwrap().unwrap();
    fill("three").unwrap();

    // What a copy holds is checked as well, and can't lead out of its folder.
    let list = t.0.join("place/app/me/copies");
    let name = |n: i64| fs::read_dir(&list).unwrap().flatten().map(|e| e.path()).find(|p| p.file_name().unwrap().to_string_lossy().starts_with(&format!("{n:013}"))).unwrap();
    fs::remove_dir_all(t.0.join("cache")).unwrap();
    fs::write(name(1), b"\0{}").unwrap();
    assert!(copies.read(&saved.copy).unwrap_err().contains("damaged"));
    for bad in ["../x", "/x", "a/../../x", "", "a//x", "./x", "port", "lock", "build/web.js", "\u{0}zz", "\u{0}2f"] {
        let mut manifest = copies.read(&copies.own().unwrap()[0]).unwrap();
        manifest.items[0].path = bad.into();
        assert!(copies.fill(&saved.copy, &manifest, &t.0.join("four"), &Work::default()).unwrap_err().contains("doesn't make"), "{bad}");
        let _ = fs::remove_dir_all(t.0.join("four"));
    }
    let mut manifest = copies.read(&copies.own().unwrap()[0]).unwrap();
    manifest.items[0].what = What::Link { to: t.0.join("place").display().to_string() };
    manifest.items[0].path = "buckets".into();
    assert!(copies.fill(&saved.copy, &manifest, &t.0.join("five"), &Work::default()).is_err() && !t.0.join("place/b").exists());
}

#[test]
fn names_that_aren_t_text_come_back_as_they_were() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let t = Temp::new("names");
    let files = t.data().join("jobs/work/1/files");
    let odd = files.join(OsStr::from_bytes(b"caf\xe9 %ff"));
    fs::create_dir_all(&files).unwrap();
    // A Mac's own disks refuse such a name.
    if fs::write(&odd, "x").is_err() {
        return;
    }
    std::os::unix::fs::symlink(OsStr::from_bytes(b"caf\xe9 %ff"), files.join("link")).unwrap();
    let (copies, mut seen) = (t.copies(), Seen::default());
    let saved = t.save(&copies, &mut seen, 1).unwrap().unwrap();
    let back = t.0.join("back");
    copies.fill(&saved.copy, &copies.read(&saved.copy).unwrap(), &back, &Work::default()).unwrap();
    assert_eq!(fs::read(back.join("jobs/work/1/files/link")).unwrap(), b"x");
    assert_eq!(fs::read(back.join("jobs/work/1/files").join(odd.file_name().unwrap())).unwrap(), b"x");
}

#[test]
fn pieces_stay_when_it_isn_t_certain_who_needs_them() {
    let t = Temp::new("unsure");
    let (copies, mut seen) = (t.copies(), Seen::default());
    put(t.data().join("buckets/b/blobs/a"), noise(5000, 1));
    let first = t.save(&copies, &mut seen, 1).unwrap().unwrap().copy;
    put(t.data().join("buckets/b/blobs/b"), noise(5000, 2));
    t.save(&copies, &mut seen, 2).unwrap().unwrap();
    let (list, pieces) = (t.0.join("place/app/me/copies"), || all(&t.0.join("place/app/me/data")).into_iter().filter(|(_, b)| !b.is_empty()).count());
    // One that a later version of Cell made, for a reason that this one doesn't know.
    fs::write(list.join("0000000000003.later.5.0.0123456789abcdef"), "x").unwrap();
    copies.delete(std::slice::from_ref(&first)).unwrap();
    assert_eq!((copies.own().unwrap().len(), pieces()), (1, 2));
    fs::remove_file(list.join("0000000000003.later.5.0.0123456789abcdef")).unwrap();
    copies.delete(&[]).unwrap();
    assert_eq!(pieces(), 2, "both are in the second one");

    /// A folder whose copies can't be seen for a moment, as on a share that comes and goes.
    struct Blinking(Folder, AtomicUsize);
    impl Place for Blinking {
        fn list(&self, under: &str) -> Answer<Vec<(String, u64)>> {
            if under.ends_with("copies/") && self.1.fetch_add(1, Ordering::SeqCst) > 0 { Ok(Vec::new()) } else { self.0.list(under) }
        }
        fn folders(&self, under: &str) -> Answer<Vec<String>> { self.0.folders(under) }
        fn get(&self, name: &str) -> Answer<Option<Vec<u8>>> { self.0.get(name) }
        fn put(&self, name: &str, bytes: &[u8], last: bool) -> Answer<()> { self.0.put(name, bytes, last) }
        fn delete(&self, name: &str) -> Answer<()> { self.0.delete(name) }
        fn at_once(&self) -> usize { 4 }
    }
    t.of(Arc::new(Blinking(Folder::open(&t.0.join("place")).unwrap(), AtomicUsize::new(0))), "me").delete(&[]).unwrap();
    assert_eq!(pieces(), 2);
}

#[test]
fn the_same_data_twice_is_two_copies() {
    let t = Temp::new("twice");
    let (copies, mut seen) = (t.copies(), Seen::default());
    let mut checks = Vec::new();
    for (n, text) in ["one", "two", "one"].into_iter().enumerate() {
        put(t.data().join("schedules.json"), text);
        checks.push(t.save(&copies, &mut seen, n as i64).unwrap().unwrap().copy.check);
    }
    assert!(checks[0] != checks[2], "{checks:?}");
}

#[test]
fn programs_of_jobs_that_go_on_are_no_trouble() {
    let t = Temp::new("jobs");
    let (data, copies) = (t.data(), t.copies());
    let run = data.join("jobs/build/1");
    put(run.join("run.json"), "running");
    put(run.join("files/out"), "half");
    put(run.join("files/passing"), "x");
    let fixed = run.join("files/fixed");
    put(fixed.clone(), "x");
    fs::set_permissions(&fixed, fs::Permissions::from_mode(0o400)).unwrap();
    // Nothing is settled yet, so all of it is read once more while the app is still.
    let (going, more) = (Arc::new(AtomicUsize::new(0)), run.clone());
    let writes = going.clone();
    let program = thread::spawn(move || {
        while writes.load(Ordering::SeqCst) == 0 {
            put(more.join("files/passing"), "x");
            let _ = fs::remove_file(more.join("files/passing"));
        }
        put(more.join("files/out"), "whole");
        put(more.join("run.json"), "complete");
    });
    let mut seen = Seen::default();
    for n in 0..30 {
        put(data.join("schedules.json"), n.to_string());
        t.save(&copies, &mut seen, n).unwrap().unwrap();
    }
    going.store(1, Ordering::SeqCst);
    let last = t.save(&copies, &mut Seen::default(), 99).unwrap().unwrap().copy;
    program.join().unwrap();
    let back = t.0.join("back");
    copies.fill(&last, &copies.read(&last).unwrap(), &back, &Work::default()).unwrap();
    let got = all(&back);
    assert!(got["jobs/build/1/run.json"] == b"running" || got["jobs/build/1/files/out"] == b"whole");
}

/// A place that's full after six pieces.
struct Failing(Folder, AtomicUsize);
impl Place for Failing {
    fn list(&self, under: &str) -> Answer<Vec<(String, u64)>> { self.0.list(under) }
    fn folders(&self, under: &str) -> Answer<Vec<String>> { self.0.folders(under) }
    fn get(&self, name: &str) -> Answer<Option<Vec<u8>>> { self.0.get(name) }
    fn put(&self, name: &str, bytes: &[u8], last: bool) -> Answer<()> {
        if self.1.fetch_add(1, Ordering::SeqCst) >= 6 {
            return Err("the disk is full".into());
        }
        self.0.put(name, bytes, last)
    }
    fn delete(&self, name: &str) -> Answer<()> { self.0.delete(name) }
    fn at_once(&self) -> usize { 4 }
}

#[test]
fn a_copy_that_was_cut_short_doesn_t_count_and_the_next_one_goes_on() {
    let t = Temp::new("short");
    let mut seen = Seen::default();
    put(t.data().join("buckets/b/blobs/a"), noise(10 * 1024 * 1024, 5));
    thread::sleep(Duration::from_millis(150));
    let failing = t.of(Arc::new(Failing(Folder::begin(&t.0.join("place")).unwrap(), AtomicUsize::new(0))), "me");
    assert_eq!(t.save(&failing, &mut seen, 1).err().as_deref(), Some("the disk is full"));
    assert!(t.copies().all().unwrap().is_empty());
    let saved = t.save(&t.copies(), &mut seen, 2).unwrap().unwrap();
    assert!(saved.sent < 5 * 1024 * 1024, "what was there wasn't sent again");

    let taken = take(&t.data(), &t.0.join("stage"), &Seen::default(), &Work::default(), || Ok(()), |()| Ok(())).unwrap().unwrap();
    let work = Work::default();
    work.stop();
    assert!(t.copies().save(&about(), Why::Time, 3, &taken, &work).is_err());
    assert!(t.copies().fill(&saved.copy, &t.copies().read(&saved.copy).unwrap(), &t.0.join("back"), &work).is_err());
}

#[test]
fn another_cell_s_copies_can_be_read_and_stay() {
    let t = Temp::new("others");
    let place: Arc<dyn Place> = Arc::new(Folder::begin(&t.0.join("place")).unwrap());
    let (mine, theirs) = (t.of(place.clone(), "me"), t.of(place, "them"));
    put(t.data().join("schedules.json"), "1");
    thread::sleep(Duration::from_millis(150));
    let old = t.save(&theirs, &mut Seen::default(), 1).unwrap().unwrap().copy;
    put(t.data().join("schedules.json"), "2");
    let new = t.save(&mine, &mut Seen::default(), 2).unwrap().unwrap().copy;
    let names = |all: Vec<Copy>| all.into_iter().map(|c| c.by).collect::<Vec<_>>();
    assert_eq!((names(mine.all().unwrap()), names(mine.own().unwrap())), (vec!["me".into(), "them".into()], vec!["me".into()]));
    mine.delete(&[old.clone(), new]).unwrap();
    assert_eq!(names(mine.all().unwrap()), ["them"]);
    mine.fill(&old, &mine.read(&old).unwrap(), &t.0.join("back"), &Work::default()).unwrap();
    assert_eq!(fs::read_to_string(t.0.join("back/schedules.json")).unwrap(), "1");
}

#[test]
fn a_disk_that_isn_t_there_is_no_empty_place() {
    let t = Temp::new("disk");
    let root = t.0.join("place");
    assert!(Folder::open(&root).is_err());
    assert!(Folder::begin(&t.0.join("none")).is_err() && Folder::begin(Path::new("place")).is_err());
    Folder::begin(&root).unwrap();
    let place = Folder::open(&root).unwrap();
    fs::remove_dir_all(&root).unwrap();
    assert!(place.put("a/b", b"x", false).is_err() && !root.exists());
}

#[test]
fn topics_count_on() {
    let t = Temp::new("topics");
    let topic = |name: &str, events: i64| {
        let file = t.0.join(name).join("queues/Topic/a.sqlite");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let db = Connection::open(&file).unwrap();
        db.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(())).unwrap();
        db.execute("CREATE TABLE events (seq INTEGER PRIMARY KEY AUTOINCREMENT, body TEXT)", []).unwrap();
        for _ in 0..events {
            db.execute("INSERT INTO events (body) VALUES ('x')", []).unwrap();
        }
    };
    let next = |name: &str| {
        let db = Connection::open(t.0.join(name).join("queues/Topic/a.sqlite")).unwrap();
        db.execute("INSERT INTO events (body) VALUES ('y')", []).unwrap();
        db.last_insert_rowid()
    };
    topic("before", 9);
    for (name, events, then) in [("fewer", 4, 10), ("none", 0, 10), ("more", 12, 13)] {
        topic(name, events);
        count_on(&t.0.join("before"), &t.0.join(name)).unwrap();
        assert_eq!(next(name), then, "{name}");
    }
    count_on(&t.0.join("nowhere"), &t.0.join("fewer")).unwrap();
    // The topic is newer than the data that comes back.
    fs::create_dir_all(t.0.join("older")).unwrap();
    count_on(&t.0.join("before"), &t.0.join("older")).unwrap();
    assert_eq!(next("older"), 10);
    let left: i64 = Connection::open(t.0.join("older/queues/Topic/a.sqlite")).unwrap().query_row("SELECT count(*) FROM events", [], |r| r.get(0)).unwrap();
    assert_eq!(left, 1, "only what came after");
}

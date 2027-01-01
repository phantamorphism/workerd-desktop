//! The copies of one app's data in a place: what each holds, and the pieces that they share.
//!
//! ```text
//! <app>/<by>/copies/<made>.<why>.<bytes>.<damaged>.<check>   what one copy holds: every file, and its pieces
//! <app>/<by>/data/<2>/<62>                                   a piece, named by the SHA-256 of what's in it
//! ```
//!
//! `by` is the Cell that made them. Only that one adds and deletes there, so two computers that run the same app
//! can't take each other's pieces away.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::live::{Seen, Taken, belongs, real};
use crate::place::{Place, flush};
use crate::{Answer, Work, at};

const FORMAT: u32 = 1;
/// How long a piece is. A change in a database costs at least this much room in each copy, before it's packed.
const PIECE: usize = 1024 * 1024;
const DAY: i64 = 86_400_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Why {
    /// It was time for one.
    Time,
    /// Someone asked.
    Asked,
    /// Other data was about to take the place of this.
    Restore,
    /// Something else was about to change that the data may not survive, such as Cell itself.
    Update,
}

impl Why {
    const ALL: [(Self, &str); 4] = [(Self::Time, "time"), (Self::Asked, "asked"), (Self::Restore, "restore"), (Self::Update, "update")];

    fn name(self) -> &'static str {
        Self::ALL.iter().find(|(why, _)| *why == self).expect("all are there").1
    }
}

/// A copy, from its name alone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Copy {
    /// The Cell that made it.
    pub by: String,
    /// When, in milliseconds since 1970.
    pub made: i64,
    pub why: Why,
    /// How much data it holds.
    pub bytes: u64,
    /// How many of its files were damaged already when they were copied.
    pub damaged: usize,
    /// The start of the SHA-256 of what it says. It also tells one copy from another.
    pub check: String,
}

impl Copy {
    fn file(&self) -> String {
        format!("{:013}.{}.{}.{}.{}", self.made, self.why.name(), self.bytes, self.damaged, self.check)
    }

    fn read(by: &str, file: &str) -> Option<Self> {
        let parts: Vec<_> = file.split('.').collect();
        let [made, why, bytes, damaged, check] = parts[..] else { return None };
        let why = Why::ALL.iter().find(|(_, name)| *name == why)?.0;
        let right = check.len() == 16 && check.bytes().all(|b| b.is_ascii_hexdigit());
        right.then_some(Self { by: by.to_owned(), made: made.parse().ok()?, why, bytes: bytes.parse().ok()?, damaged: damaged.parse().ok()?, check: check.to_owned() })
    }
}

/// Whose data it is, and what it needs to be of use again.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct About {
    pub app: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub workerd: String,
    /// The names of its secrets. Their values are never in a copy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum What {
    File {
        size: u64,
        pieces: Vec<String>,
        /// Only for programs, which have to stay that.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<u32>,
    },
    /// An empty one. The others come with what's in them.
    Folder,
    Link { to: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub path: String,
    #[serde(flatten)]
    pub what: What,
    /// What was wrong with a database when it was copied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub damaged: Option<String>,
}

impl Item {
    fn pieces(&self) -> &[String] {
        match &self.what {
            What::File { pieces, .. } => pieces,
            _ => &[],
        }
    }

    fn size(&self) -> u64 {
        if let What::File { size, .. } = self.what { size } else { 0 }
    }
}

/// What a copy holds.
#[derive(Debug, Serialize, Deserialize)]
pub struct Manifest {
    format: u32,
    /// Two copies of the same data are still two.
    by: String,
    made: i64,
    #[serde(flatten)]
    pub about: About,
    pub items: Vec<Item>,
}

/// What became of data that was to be kept.
#[derive(Debug)]
pub struct Saved {
    pub copy: Copy,
    /// Whether it's the last copy, since nothing is different.
    pub same: bool,
    /// For the next time.
    pub seen: Seen,
    /// How much went to the place.
    pub sent: u64,
}

pub struct Copies {
    place: Arc<dyn Place>,
    app: String,
    by: String,
    /// A folder with what copies hold that this has read or made before.
    cache: PathBuf,
}

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Packs bytes, if that makes them fewer.
fn pack(bytes: &[u8]) -> Answer<Vec<u8>> {
    let mut packed = vec![1];
    zstd::stream::copy_encode(bytes, &mut packed, 3).map_err(|e| e.to_string())?;
    if packed.len() > bytes.len() {
        packed = [&[0], bytes].concat();
    }
    Ok(packed)
}

fn unpack(packed: &[u8]) -> Option<Vec<u8>> {
    match packed.split_first()? {
        (0, bytes) => Some(bytes.to_vec()),
        (1, rest) => zstd::stream::decode_all(rest).ok(),
        _ => None,
    }
}

/// Where a piece is, among the others.
fn shelf(piece: &str) -> String {
    format!("{}/{}", &piece[..2], &piece[2..])
}

/// Runs `each` on what comes, several at once. The first error ends all of it.
fn on_all<T: Send>(at_once: usize, work: &Work, feed: impl FnOnce(&dyn Fn(T) -> bool) -> Answer<()>, each: impl Fn(T) -> Answer<()> + Sync) -> Answer<()> {
    let wrong: Mutex<Option<String>> = Mutex::new(None);
    let (to, from) = sync_channel(at_once);
    let from: Mutex<Option<Receiver<T>>> = Mutex::new(Some(from));
    let fail = |why: String| {
        wrong.lock().unwrap().get_or_insert(why);
        // Whoever feeds this hears that nobody listens any more.
        from.lock().unwrap().take();
    };
    let fed = thread::scope(|scope| {
        for _ in 0..at_once {
            scope.spawn(|| {
                loop {
                    let next = from.lock().unwrap().as_ref().and_then(|f| f.recv().ok());
                    let Some(next) = next else { return };
                    if let Err(why) = work.go_on().and_then(|()| each(next)) {
                        fail(why);
                    }
                }
            });
        }
        let fed = feed(&|it| to.send(it).is_ok());
        drop(to);
        fed
    });
    match wrong.into_inner().unwrap() {
        Some(why) => Err(why),
        None => fed,
    }
}

impl Copies {
    pub fn new(place: Arc<dyn Place>, app: &str, by: &str, cache: PathBuf) -> Self {
        Self { place, app: app.to_owned(), by: by.to_owned(), cache }
    }

    fn of(&self, by: &str, what: &str) -> String {
        format!("{}/{by}/{what}/", self.app)
    }

    /// All of this app's copies, also those of other Cells, the newest first.
    pub fn all(&self) -> Answer<Vec<Copy>> {
        let mut all = Vec::new();
        for by in self.place.folders(&format!("{}/", self.app))? {
            all.extend(self.by(&by)?);
        }
        all.sort_by_key(|c: &Copy| std::cmp::Reverse(c.made));
        Ok(all)
    }

    /// Those that this Cell made, the newest first.
    pub fn own(&self) -> Answer<Vec<Copy>> {
        self.by(&self.by)
    }

    fn by(&self, by: &str) -> Answer<Vec<Copy>> {
        Ok(self.by_all(by)?.0)
    }

    /// Those, and how many more there are whose names this Cell doesn't know how to read.
    fn by_all(&self, by: &str) -> Answer<(Vec<Copy>, usize)> {
        // A Mac leaves files of its own on some disks.
        let names: Vec<_> = self.place.list(&self.of(by, "copies"))?.into_iter().map(|(name, _)| name).filter(|n| !n.starts_with("._") && n != ".DS_Store").collect();
        let mut all: Vec<_> = names.iter().filter_map(|name| Copy::read(by, name)).collect();
        all.sort_by_key(|c| std::cmp::Reverse(c.made));
        let others = names.len() - all.len();
        Ok((all, others))
    }

    /// What a copy holds.
    pub fn read(&self, copy: &Copy) -> Answer<Manifest> {
        let cached = self.cache.join(format!("{}.{}", copy.by, copy.file()));
        let fits = |bytes: &Vec<u8>| hash(bytes).starts_with(&copy.check);
        let bytes = match fs::read(&cached).ok().filter(fits) {
            Some(bytes) => bytes,
            None => {
                let bytes = self.place.get(&format!("{}{}", self.of(&copy.by, "copies"), copy.file()))?.ok_or("that copy isn't there any more")?;
                if !fits(&bytes) {
                    return Err("this copy is damaged: the list of what it holds isn't what it was. Take another one".into());
                }
                // Reading it again takes longer, and that's all.
                let _ = fs::create_dir_all(&self.cache).and_then(|()| fs::write(&cached, &bytes));
                bytes
            }
        };
        let text = unpack(&bytes).ok_or("this copy can't be read")?;
        #[derive(Deserialize)]
        struct Format {
            format: u32,
        }
        let Format { format } = serde_json::from_slice(&text).map_err(|e| format!("this copy can't be read: {e}"))?;
        if format > FORMAT {
            return Err("a newer Cell made this copy. Update this one first".into());
        }
        serde_json::from_slice(&text).map_err(|e| format!("this copy can't be read: {e}"))
    }

    /// The pieces that this Cell has here.
    fn pieces(&self) -> Answer<HashSet<String>> {
        let all = self.place.list(&self.of(&self.by, "data"))?;
        Ok(all.into_iter().filter(|(_, size)| *size > 0).map(|(name, _)| name.replace('/', "")).filter(|name| name.len() == 64).collect())
    }

    /// Forgets what was seen of files whose pieces aren't all here, so that those are read and sent again.
    pub fn check(&self, seen: &mut Seen) -> Answer<()> {
        let there = self.pieces()?;
        seen.retain(|item| item.pieces().iter().all(|p| there.contains(p)));
        Ok(())
    }

    /// Keeps what was taken. It counts only once all of it is there.
    pub fn save(&self, about: &About, why: Why, made: i64, taken: &Taken, work: &Work) -> Answer<Saved> {
        let there = self.pieces()?;
        let sizes: Vec<_> = taken.fresh.iter().map(|(item, file)| if matches!(item.what, What::File { .. }) { fs::metadata(file).map_or(0, |m| m.len()) } else { 0 }).collect();
        work.expect(sizes.iter().sum());
        let (found, sent) = (Mutex::new(BTreeMap::new()), Mutex::new((HashSet::new(), 0)));
        on_all(self.place.at_once(), work, |next| {
            for (i, (item, file)) in taken.fresh.iter().enumerate().filter(|(_, (item, _))| matches!(item.what, What::File { .. })) {
                let mut from = File::open(file).map_err(at(file))?;
                for n in 0.. {
                    let mut piece = Vec::with_capacity(PIECE);
                    (&mut from).take(PIECE as u64).read_to_end(&mut piece).map_err(|e| format!("{}: {e}", item.path))?;
                    if piece.is_empty() || !next((i, n, piece)) {
                        break;
                    }
                }
            }
            Ok(())
        }, |(i, n, piece): (usize, usize, Vec<u8>)| {
            let name = hash(&piece);
            if !there.contains(&name) && sent.lock().unwrap().0.insert(name.clone()) {
                let packed = pack(&piece)?;
                self.place.put(&format!("{}{}", self.of(&self.by, "data"), shelf(&name)), &packed, false)?;
                sent.lock().unwrap().1 += packed.len() as u64;
            }
            work.did(piece.len() as u64);
            found.lock().unwrap().insert((i, n), (name, piece.len() as u64));
            Ok(())
        })?;

        let mut items = taken.same.clone();
        let mut found = found.into_inner().unwrap().into_iter().peekable();
        for (i, (item, _)) in taken.fresh.iter().enumerate() {
            let mut item = item.clone();
            if let What::File { size, pieces, .. } = &mut item.what {
                while let Some((_, (name, length))) = found.next_if(|((of, _), _)| *of == i) {
                    *size += length;
                    pieces.push(name);
                }
            }
            items.push(item);
        }
        items.sort_by(|a, b| a.path.cmp(&b.path));
        let seen = taken.seen(&items);
        let sent = sent.into_inner().unwrap().1;
        if let Some(copy) = self.own()?.into_iter().next()
            && self.read(&copy).is_ok_and(|last| last.items == items)
        {
            return Ok(Saved { copy, same: true, seen, sent });
        }

        let manifest = Manifest { format: FORMAT, by: self.by.clone(), made, about: about.clone(), items };
        let bytes = pack(&serde_json::to_vec(&manifest).map_err(|e| e.to_string())?)?;
        let copy = Copy {
            by: self.by.clone(),
            made,
            why,
            bytes: manifest.items.iter().map(Item::size).sum(),
            damaged: manifest.items.iter().filter(|i| i.damaged.is_some()).count(),
            check: hash(&bytes)[..16].to_owned(),
        };
        work.go_on()?;
        self.place.put(&format!("{}{}", self.of(&self.by, "copies"), copy.file()), &bytes, true)?;
        let _ = fs::create_dir_all(&self.cache).and_then(|()| fs::write(self.cache.join(format!("{}.{}", copy.by, copy.file())), &bytes));
        Ok(Saved { copy, same: false, seen, sent })
    }

    /// Takes these copies of this Cell's away, and the pieces that only they had.
    pub fn delete(&self, copies: &[Copy]) -> Answer<()> {
        let (before, _) = self.by_all(&self.by)?;
        for copy in copies.iter().filter(|c| c.by == self.by) {
            self.place.delete(&format!("{}{}", self.of(&self.by, "copies"), copy.file()))?;
            let _ = fs::remove_file(self.cache.join(format!("{}.{}", copy.by, copy.file())));
        }
        // All the pieces stay if it isn't certain what needs them: a copy that can't be read may, and a place that
        // suddenly has fewer copies than it should isn't all there.
        let (left, unknown) = self.by_all(&self.by)?;
        let should: Vec<_> = before.into_iter().filter(|c| !copies.contains(c)).collect();
        if unknown > 0 || left != should {
            return Ok(());
        }
        let mut needed = HashSet::new();
        for copy in &left {
            needed.extend(self.read(copy)?.items.iter().flat_map(|i| i.pieces().to_vec()));
        }
        let spare: Vec<_> = self.pieces()?.into_iter().filter(|p| !needed.contains(p)).collect();
        on_all(self.place.at_once(), &Work::default(), |next| {
            spare.iter().all(next);
            Ok(())
        }, |piece: &String| self.place.delete(&format!("{}{}", self.of(&self.by, "data"), shelf(piece))))
    }

    /// Puts a copy's data together in `folder`, which has to be new, and has it all on the disk by the end. Every
    /// piece is checked against its name.
    pub fn fill(&self, copy: &Copy, manifest: &Manifest, folder: &Path, work: &Work) -> Answer<()> {
        fs::create_dir(folder).map_err(at(folder))?;
        let mut files = HashMap::new();
        let mut made = HashSet::new();
        for item in &manifest.items {
            // Someone else may have been at the place. Only jobs make links, and nothing of Cell's own goes by one.
            let plain = item.path.split('/').all(|part| !matches!(part, "" | "." | ".."));
            let links = !matches!(item.what, What::Link { .. }) || item.path.starts_with("jobs/");
            let pieces = item.pieces().iter().all(|p| p.len() == 64 && p.bytes().all(|b| b.is_ascii_hexdigit()));
            let path = real(&item.path).filter(|p| plain && links && pieces && belongs(&item.path) && p.components().all(|c| matches!(c, std::path::Component::Normal(_))));
            let to = folder.join(path.ok_or_else(|| format!("this copy has something in it that Cell doesn't make: {:?}", item.path))?);
            let inside = if item.what == What::Folder { Some(to.as_path()) } else { to.parent() };
            if let Some(inside) = inside.filter(|f| made.insert(f.to_path_buf())) {
                fs::create_dir_all(inside).map_err(at(inside))?;
            }
            if let What::File { size, .. } = item.what {
                let file = File::create_new(&to).and_then(|f| f.set_len(size).map(|()| f)).map_err(at(&to))?;
                drop(file);
                files.insert(&item.path, to);
            }
        }
        work.expect(manifest.items.iter().map(Item::size).sum());
        on_all(self.place.at_once(), work, |next| {
            for item in &manifest.items {
                for (n, piece) in item.pieces().iter().enumerate() {
                    if !next((item, n, piece)) {
                        return Ok(());
                    }
                }
            }
            Ok(())
        }, |(item, n, piece): (&Item, usize, &String)| {
            let name = format!("{}{}", self.of(&copy.by, "data"), shelf(piece));
            let get = || Ok::<_, String>(self.place.get(&name)?.map(|packed| unpack(&packed).filter(|b| hash(b) == *piece)));
            let bytes = match get()? {
                Some(Some(bytes)) => bytes,
                None => return Err(format!("this copy is damaged: a part of {} is missing. Take another one", item.path)),
                // Once more, since it may have been the way here.
                Some(None) => get()?.flatten().ok_or_else(|| {
                    if copy.by == self.by {
                        // Then the next copy brings it again, if the app still has it.
                        let _ = self.place.delete(&name);
                    }
                    format!("this copy is damaged: a part of {} is broken. Take another one", item.path)
                })?,
            };
            let (to, start) = (&files[&item.path], (n * PIECE) as u64);
            if start + bytes.len() as u64 > item.size() || (bytes.len() < PIECE && n + 1 < item.pieces().len()) {
                return Err(format!("this copy is damaged: {} doesn't fit together. Take another one", item.path));
            }
            File::options().write(true).open(to).and_then(|f| {
                f.write_all_at(&bytes, start)?;
                flush(&f)
            }).map_err(at(to))?;
            work.did(bytes.len() as u64);
            Ok(())
        })?;
        for item in &manifest.items {
            let to = folder.join(real(&item.path).expect("checked above"));
            match &item.what {
                What::File { mode: Some(mode), .. } => fs::set_permissions(&to, fs::Permissions::from_mode(mode & 0o777)).map_err(at(&to))?,
                // Last, so that nothing was written through one.
                What::Link { to: target } => std::os::unix::fs::symlink(real_target(target), &to).map_err(at(&to))?,
                _ => {}
            }
        }
        for inside in made {
            File::open(&inside).and_then(|f| flush(&f)).map_err(at(&inside))?;
        }
        File::open(folder).and_then(|f| f.sync_all()).map_err(at(folder))
    }
}

/// Where a link leads, from how it's kept.
fn real_target(text: &str) -> PathBuf {
    if text.starts_with('\0') { real(text).unwrap_or_default() } else { text.into() }
}

/// Copies that someone wanted stay for this many days that have one, however few the others get.
const WANTED: usize = 7;

/// Which copies have had their time, given all of this Cell's. Every one stays that was made within a day of the
/// newest. Of the time before that the last of each day stays, for as many days as there should be. Those are days that
/// have copies, so time in which none were made, or a clock that was wrong, takes none away. One that someone asked for,
/// or that was made before a change, stays as long as its day does. The last one without damage always stays.
pub fn surplus(copies: &[Copy], days: u32) -> Vec<Copy> {
    let mut all = copies.to_vec();
    all.sort_by_key(|c| std::cmp::Reverse(c.made));
    let newest = all.first().map_or(0, |c| c.made);
    let sound = all.iter().find(|c| c.damaged == 0).cloned();
    let (mut count, mut last, mut has) = (0, None, false);
    all.retain(|c| {
        let day = c.made.div_euclid(DAY);
        if last != Some(day) {
            (count, last, has) = (count + 1, Some(day), false);
        }
        let wanted = c.why != Why::Time && count <= WANTED.max(days as usize);
        let of_its_day = c.why == Why::Time && c.damaged == 0 && count <= days as usize && !std::mem::replace(&mut has, true);
        !(newest - c.made < DAY || wanted || of_its_day || Some(c) == sound.as_ref())
    });
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy(made: i64, why: Why, damaged: usize) -> Copy {
        Copy { by: "me".into(), made, why, bytes: 5, damaged, check: format!("{made:016x}") }
    }

    #[test]
    fn a_name_says_it_all() {
        let c = copy(1_798_000_000_000, Why::Restore, 2);
        assert_eq!(Copy::read("me", &c.file()), Some(c));
        for bad in ["", "1.2.3", "x.time.5.0.0123456789abcdef", "1.later.5.0.0123456789abcdef", "1.time.5.0.0123", "1.time.5.0.0123456789abcdef.part"] {
            assert_eq!(Copy::read("me", bad), None, "{bad}");
        }
    }

    #[test]
    fn copies_thin_out_with_age() {
        let (now, hour) = (1000 * DAY + DAY / 2, DAY / 24);
        let mut all: Vec<Copy> = Vec::new();
        // Hour after hour, as it goes in life.
        for h in (0..24 * 40).rev() {
            all.push(copy(now - h * hour, Why::Time, 0));
            let gone = surplus(&all, 30);
            all.retain(|c| !gone.contains(c));
        }
        all.reverse();
        let ages: Vec<_> = all.iter().map(|c| (now - c.made) / hour).collect();
        assert_eq!(ages[..24], (0..24).collect::<Vec<_>>()[..]);
        // Today and yesterday have those, and 28 days come before.
        assert_eq!(ages.len() - 24, 28, "{ages:?}");
        assert!(all.windows(2).skip(24).all(|w| w[0].made / DAY - w[1].made / DAY == 1), "{ages:?}");
    }

    #[test]
    fn what_someone_may_need_stays() {
        let now = 1000 * DAY;
        let gone = |all: &[Copy], days| surplus(all, days).iter().map(|c| (now - c.made) / DAY).collect::<Vec<_>>();
        // Nothing new for a long time, or a clock that was far ahead once.
        assert_eq!(gone(&[copy(now, Why::Time, 0), copy(now - 90 * DAY, Why::Time, 0), copy(now - 91 * DAY, Why::Time, 0), copy(now + 400 * DAY, Why::Time, 0)], 30), [0; 0]);
        // The newest are damaged.
        assert_eq!(gone(&[copy(now, Why::Time, 1), copy(now - 2 * DAY, Why::Time, 1), copy(now - 40 * DAY, Why::Time, 0), copy(now - 41 * DAY, Why::Time, 0)], 2), [2, 41]);
        // Several in a day, some of which someone wanted.
        let day = now - 5 * DAY;
        assert_eq!(surplus(&[copy(now, Why::Time, 0), copy(day + 9, Why::Time, 0), copy(day + 8, Why::Restore, 0), copy(day + 7, Why::Time, 0), copy(day + 6, Why::Asked, 0)], 30), [copy(day + 7, Why::Time, 0)]);
        let long: Vec<_> = (0..10).map(|d| copy(now - d * DAY, Why::Restore, 0)).collect();
        assert_eq!(gone(&long, 1), [7, 8, 9]);
    }
}

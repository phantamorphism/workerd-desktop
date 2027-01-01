//! The marketplace: which apps and extensions can be installed, and the sources they come from.

use std::fs;
use std::path::{Path, PathBuf};

use cell_host::App;
use cell_host::config::FILE;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Answer;
use crate::apps::{Entry, Found, folder, look};
use crate::git::{Address, cloned_from, same_place};
use crate::markets::{Link, Markets};
use crate::settings::Store;

/// Where apps come from. Another kind of source is another variant, and an arm in `Source::list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    /// A folder on this computer that holds apps, or is one. They run from where they are.
    Folder(PathBuf),
    /// A repository with a list of others, by its address.
    Git(String),
    /// One that another version of Cell added. It stays in the list for when that one runs again.
    #[serde(untagged)]
    Unknown(Value),
}

impl Source {
    fn list(&self, markets: &Markets) -> Answer<Listing> {
        match self {
            Self::Git(address) => {
                let market = markets.get(address);
                let git = InGit { address: address.clone(), at: market.at, checked: market.checked, links: market.links.into_iter().map(|link| Linked { link, here: None }).collect(), problem: market.problem };
                Ok(Listing { broken: market.broken, git: Some(git), ..Listing::default() })
            }
            Self::Folder(dir) => list_folder(dir),
            Self::Unknown(_) => Err("Another version of Cell added it, and this one doesn't know its kind.".into()),
        }
    }

    fn name(&self, markets: &Markets) -> String {
        match self {
            Self::Git(address) => markets.get(address).name.unwrap_or_else(|| Address::parse(address).map_or_else(|_| address.clone(), |a| a.name().to_owned())),
            Self::Folder(dir) => dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy().into_owned(),
            Self::Unknown(what) => what.as_object().and_then(|w| w.keys().next().cloned()).unwrap_or_else(|| "Unknown".into()),
        }
    }
}

#[derive(Default)]
struct Listing {
    items: Vec<Found>,
    /// The ones that can't be read, and why.
    broken: Vec<String>,
    git: Option<InGit>,
}

/// What a source in Git has apart from that. Its apps are somewhere else, so only their addresses are here.
#[derive(Serialize)]
struct InGit {
    address: String,
    at: String,
    checked: Option<i64>,
    links: Vec<Linked>,
    /// Why the last look didn't work. What's listed is from before it then.
    problem: Option<String>,
}

/// An app that a list names, and the one that's here already from a folder of the same repository, by its id.
#[derive(Serialize)]
struct Linked {
    #[serde(flatten)]
    link: Link,
    here: Option<String>,
}

/// The app in `dir` itself, and those in the folders right inside it.
fn list_folder(dir: &Path) -> Answer<Listing> {
    let inside = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut dirs: Vec<_> = inside.flatten().map(|e| e.path()).collect();
    dirs.sort();
    dirs.insert(0, dir.to_owned());
    let mut listing = Listing::default();
    for dir in dirs.into_iter().filter(|d| d.join(FILE).is_file()) {
        match look(&dir) {
            Ok(found) => listing.items.push(found),
            Err(e) => listing.broken.push(format!("{}: {e}", dir.display())),
        }
    }
    Ok(listing)
}

/// The examples, where Cell runs from a copy of its repo.
fn examples() -> Option<Source> {
    let program = std::env::current_exe().ok()?.canonicalize().ok()?;
    // <repo>/target/<profile>/cell-core
    let repo = program.ancestors().nth(3)?;
    let dir = repo.join("examples");
    (repo.join("crates/core").is_dir() && dir.is_dir()).then_some(Source::Folder(dir))
}

/// One source, with what it has.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shelf {
    name: String,
    source: Source,
    /// Whether it came with the manager. Only the others can be taken out.
    built_in: bool,
    items: Vec<Found>,
    broken: Vec<String>,
    git: Option<InGit>,
    /// Why there's nothing in it, if it can't be read at all.
    problem: Option<String>,
}

impl Shelf {
    fn of(source: Source, name: String, built_in: bool, markets: &Markets) -> Self {
        let (listing, problem) = match source.list(markets) {
            Ok(listing) => (listing, None),
            Err(e) => (Listing::default(), Some(e)),
        };
        Self { name, source, built_in, items: listing.items, broken: listing.broken, git: listing.git, problem }
    }
}

/// Says of each app that a list names whether it's here from a folder. A list has no ids, so the folder's own clone
/// says which repository it's from. One that came from Git says that itself.
fn find_folders(shelves: &mut [Shelf], apps: &[Entry]) {
    let mut links = shelves.iter_mut().filter_map(|s| s.git.as_mut()).flat_map(|g| &mut g.links).peekable();
    if links.peek().is_none() {
        return;
    }
    let cloned: Vec<_> = apps.iter().filter(|a| a.git.is_none()).filter_map(|a| Some((&a.id, cloned_from(&a.dir)?))).collect();
    for Linked { link, here } in links {
        *here = cloned.iter().find(|(_, (url, folder))| link.folder.as_deref().unwrap_or_default() == folder && same_place(url, &link.url)).map(|(id, _)| (*id).clone());
    }
}

pub fn market(store: &Store, markets: &Markets, apps: &[Entry]) -> Vec<Shelf> {
    let examples = examples().map(|s| Shelf::of(s, "Examples".into(), true, markets));
    let added = store.get().sources.into_iter().map(|s| (s.name(markets), s)).map(|(name, s)| Shelf::of(s, name, false, markets));
    let mut all: Vec<_> = examples.into_iter().chain(added).collect();
    find_folders(&mut all, apps);
    all
}

pub fn add_source(dir: &Path, store: &Store) -> Answer<()> {
    let dir = folder(dir)?;
    let source = Source::Folder(dir.clone());
    if examples().as_ref() == Some(&source) || store.get().sources.contains(&source) {
        return Err("that folder is a source already".into());
    }
    let listing = list_folder(&dir)?;
    if listing.items.is_empty() {
        let why = listing.broken.first().map_or_else(|| format!("no {FILE} in it, or in a folder right inside it"), Clone::clone);
        return Err(format!("there's no app there: {why}"));
    }
    store.change(|s| s.sources.push(source)).map(drop)
}

/// Takes a source out. What was installed from it stays, and so does a folder.
pub fn remove_source(source: &Source, store: &Store, markets: &Markets) -> Answer<()> {
    store.change(|s| s.sources.retain(|other| other != source))?;
    if let Source::Git(address) = source { markets.forget(address) } else { Ok(()) }
}

pub fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

/// An app's own picture.
pub fn read_icon(dir: &Path) -> Answer<Vec<u8>> {
    let dir = folder(dir)?;
    let named = App::load(&dir)?.icon.ok_or("it has no icon")?;
    let at = |e: std::io::Error| format!("{named}: {e}");
    let file = dir.join(&named).canonicalize().map_err(at)?;
    // Someone else wrote that app.json, so it doesn't get to name any file on this computer.
    if !file.starts_with(&dir) || fs::metadata(&file).map_err(at)?.len() > 10 * 1024 * 1024 {
        return Err(format!("{named} has to be in the app's folder, and under 10 MB"));
    }
    let bytes = fs::read(&file).map_err(at)?;
    if is_png(&bytes) { Ok(bytes) } else { Err(format!("{named} isn't a PNG")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_lists_its_apps_and_what_is_wrong_with_the_others() {
        let temp = std::env::temp_dir().join(format!("wdt-market-{}", std::process::id()));
        let app = |dir: &str, id: &str, icon: &str| {
            let dir = temp.join(dir);
            fs::create_dir_all(&dir).unwrap();
            let json = format!(r#"{{"id":"{id}","name":"A","icon":"{icon}","compatibilityDate":"2026-12-01","workers":{{"web":{{"main":"a.js"}}}}}}"#);
            fs::write(dir.join(FILE), json).unwrap();
            dir
        };
        let good = app("apps/good", "a.good", "icon.png");
        let sly = app("apps/sly", "a.sly", "../../secret.png");
        app("apps/bad", "Not An Id", "icon.png");
        app("apps/deep/er", "a.deep", "icon.png");
        fs::write(temp.join("apps/notes.txt"), "").unwrap();

        let listing = list_folder(&temp.join("apps")).unwrap();
        let ids: Vec<_> = listing.items.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["a.good", "a.sly"]);
        assert!(matches!(&listing.broken[..], [one] if one.contains("app.json, id:")), "{:?}", listing.broken);
        assert_eq!(list_folder(&good).unwrap().items.len(), 1);
        assert!(list_folder(&temp.join("nowhere")).is_err());

        let png = b"\x89PNG\r\n\x1a\n...";
        fs::write(good.join("icon.png"), png).unwrap();
        fs::write(temp.join("secret.png"), png).unwrap();
        assert_eq!(read_icon(&good).unwrap(), png);
        assert!(read_icon(&sly).unwrap_err().contains("in the app's folder"));
        fs::write(good.join("icon.png"), "text").unwrap();
        assert!(read_icon(&good).unwrap_err().contains("isn't a PNG"));
        fs::remove_dir_all(temp).unwrap();
    }
}

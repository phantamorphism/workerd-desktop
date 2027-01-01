//! Marketplaces in Git: a repository with one file, which says where apps are. Cell reads that file and nothing else
//! of it. Each app comes from its own repository, and what it can do is read there, before it's installed.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::thread;
use std::time::Instant;

use cell_host::config::FILE;
use serde::{Deserialize, Serialize};

use crate::apps::plain;
use crate::clones::{DAY, HOUR, now, remove};
use crate::git::{self, Address, Follows, name_of};
use crate::market::Source;
use crate::tend::{Cancel, scrub};
use crate::{Answer, Core, replace};

/// What a marketplace has at its top, or in the folder that its address names.
pub const LIST: &str = "market.json";
const BIGGEST: u64 = 1024 * 1024;
const MOST: usize = 1000;

/// The file, as someone writes it. What this Cell doesn't know in it is left for a later one.
#[derive(Deserialize)]
struct Written {
    name: Option<String>,
    apps: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Item {
    Short(String),
    Long { address: String, name: Option<String>, description: Option<String> },
}

/// An app that a marketplace names. What its list says about it is only for finding it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub name: String,
    pub description: Option<String>,
    /// What to install it by.
    pub address: String,
    /// The repository, and the folder in it if the address names one. An app that's here says the same of itself.
    pub url: String,
    pub folder: Option<String>,
    /// The branch or the tag that it names.
    pub at: Option<String>,
}

/// What was in a list when Cell last got it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Market {
    pub name: Option<String>,
    pub links: Vec<Link>,
    /// What's wrong with some of it.
    pub broken: Vec<String>,
    /// Which version of the list this is.
    pub at: String,
    /// When Cell last looked, in milliseconds since 1970.
    pub checked: Option<i64>,
    /// Why the last look didn't work. The list is from before it then.
    pub problem: Option<String>,
}

/// What Cell has of every marketplace in Git, by its address, so that showing them needs no network.
pub struct Markets {
    file: PathBuf,
    all: Mutex<BTreeMap<String, Market>>,
    tried: Mutex<BTreeMap<String, Instant>>,
}

impl Markets {
    /// One that can't be read is only out of date: the next look fills it again.
    pub fn load(file: PathBuf) -> Self {
        let all = fs::read(&file).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default();
        Self { file, all: Mutex::new(all), tried: Mutex::default() }
    }

    pub fn get(&self, address: &str) -> Market {
        self.all.lock().unwrap().get(address).cloned().unwrap_or_default()
    }

    fn change(&self, f: impl FnOnce(&mut BTreeMap<String, Market>)) -> Answer<()> {
        let mut all = self.all.lock().unwrap();
        f(&mut all);
        replace(&self.file, &serde_json::to_vec_pretty(&*all).map_err(|e| e.to_string())?)
    }

    pub fn forget(&self, address: &str) -> Answer<()> {
        self.change(|all| drop(all.remove(address)))
    }
}

/// Whether an address leads to something on the computer of whoever uses it.
fn is_local(url: &str) -> bool {
    let host = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = host.split('/').next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    let here = ["localhost", "127.", "[::1]", "[::ffff:127.", "0.0.0.0"].iter().any(|h| host.to_ascii_lowercase().starts_with(h));
    url.starts_with('/') || url.starts_with("file:") || url.starts_with("http:") || here
}

fn short(text: &str, most: usize) -> String {
    let text = text.trim();
    let cut: String = text.chars().take(most).collect();
    plain(&if cut.len() < text.len() { format!("{}…", cut.trim_end()) } else { cut })
}

impl Link {
    fn of(item: serde_json::Value, market: &Address) -> Answer<Self> {
        let item: Item = serde_json::from_value(item).map_err(|_| "give an address, or an object with an \"address\"".to_owned())?;
        let (given, name, description) = match item {
            Item::Short(address) => (address, None, None),
            Item::Long { address, name, description } => (address, name, description),
        };
        let wrong = |why: &str| short(&format!("{}: {why}", short(&scrub(&given), 120)), 300);
        // An app in the same repository as the list, and where nothing else is said, on the same branch.
        let address = match given.trim() {
            own if own.starts_with("#:") => format!("{}#{}{}", market.url, market.at.as_deref().unwrap_or_default(), &own[1..]),
            own if own.starts_with('#') => format!("{}{own}", market.url),
            other => other.to_owned(),
        };
        let mut parsed = Address::parse(&address).map_err(|e| wrong(&e))?;
        if is_local(&parsed.url) && !is_local(&market.url) {
            return Err(wrong("this leads to the computer of whoever installs it. Give an address on the web."));
        }
        // Which part is the branch takes a look at the repository. Mostly it's the first.
        if let Some(tree) = parsed.tree.take() {
            let (at, folder) = tree.split_once('/').map_or((tree.as_str(), None), |(at, folder)| (at, Some(folder)));
            (parsed.at, parsed.folder) = (Some(at.to_owned()).filter(|_| folder.is_none()), folder.map(str::to_owned));
        }
        let usual = || parsed.folder.as_deref().and_then(|f| f.rsplit('/').next()).unwrap_or(name_of(&parsed.url)).to_owned();
        let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(usual);
        Ok(Self { name: short(&name, 80), description: description.map(|d| short(&d, 300)).filter(|d| !d.is_empty()), folder: parsed.folder, at: parsed.at, url: parsed.url, address })
    }
}

/// Reads a list. `market` is where it's from.
fn parse(text: &str, market: &Address) -> Answer<Market> {
    let written: Written = serde_json::from_str(text).map_err(|e| format!("{LIST} isn't right: {e}"))?;
    let (mut links, mut broken) = (Vec::new(), Vec::new());
    if written.apps.len() > MOST {
        broken.push(format!("It names {} apps, and these are the first {MOST}.", written.apps.len()));
    }
    for item in written.apps.into_iter().take(MOST) {
        match Link::of(item, market) {
            Ok(link) => if !links.contains(&link) { links.push(link) },
            Err(e) => broken.push(e),
        }
    }
    Ok(Market { name: written.name.map(|n| short(&n, 80)).filter(|n| !n.is_empty()), links, broken, ..Market::default() })
}

impl Core {
    fn read_market(&self, given: &str, cancel: &Cancel) -> Answer<Market> {
        let address = Address::parse(given)?;
        let refs = git::refs(&address.url, cancel)?;
        let (follows, folder) = refs.asked(&address)?;
        let (at, room) = (refs.now(&follows)?, self.clones.room());
        let file = folder.map_or_else(|| LIST.to_owned(), |f| format!("{f}/{LIST}"));
        let got = git::one_file(&address.url, &at, &room, &file, BIGGEST, FILE, cancel);
        let _ = remove(&room);
        let text = got?.map_err(|app| {
            let hint = if app { " It has an app, though: use Install from Git for that." } else { "" };
            format!("There's no {file} in {}, so it isn't a marketplace.{hint}", address.name())
        })?;
        // Its own apps are on the branch that someone asked for, and not on the one that it happens to be on now.
        let market = Address { at: if let Follows::Branch(name) | Follows::Tag(name) = follows { Some(name) } else { None }, ..address };
        Ok(Market { at: at.label(), checked: Some(now()), ..parse(&text, &market)? })
    }

    /// Adds a marketplace by its address, once its list could be read. That runs nothing and installs nothing.
    pub fn add_market(&self, job: &str, given: &str) -> Answer<()> {
        let given = given.trim();
        let (new, same) = (Address::parse(given)?, |s: &Source| matches!(s, Source::Git(a) if Address::parse(a).is_ok_and(|a| Address::parse(given).is_ok_and(|b| a == b))));
        let listed = || if self.store.get().sources.iter().any(same) { Err(format!("{} is a source already.", new.name())) } else { Ok(()) };
        listed()?;
        self.clones.work(job, |cancel, _| {
            let market = self.read_market(given, cancel)?;
            if market.links.is_empty() {
                return Err(format!("There's nothing to install in {}. {}", new.name(), market.broken.first().map_or("Its list is empty.", String::as_str)));
            }
            cancel.check()?;
            listed()?;
            self.markets.change(|all| drop(all.insert(given.to_owned(), market)))?;
            self.store.change(|s| if !s.sources.iter().any(same) { s.sources.push(Source::Git(given.to_owned())) })?;
            Ok(((), None))
        })
    }

    fn market_addresses(&self) -> Vec<String> {
        self.store.get().sources.into_iter().filter_map(|s| if let Source::Git(address) = s { Some(address) } else { None }).collect()
    }

    /// Gets the lists of these marketplaces again. One that can't be had stays as it was, and says why.
    fn look_at_markets(&self, some: &[String]) {
        thread::scope(|scope| {
            for address in some {
                self.markets.tried.lock().unwrap().insert(address.clone(), Instant::now());
                scope.spawn(move || {
                    let got = self.read_market(address, &Cancel::default());
                    let _ = self.markets.change(|all| match got {
                        // It was taken out meanwhile.
                        _ if !self.market_addresses().contains(address) => drop(all.remove(address)),
                        Ok(market) => drop(all.insert(address.clone(), market)),
                        Err(e) => all.entry(address.clone()).or_default().problem = Some(e),
                    });
                });
            }
        });
        self.events.tell("market", ());
    }

    /// Gets one list again because someone asked.
    pub fn look_at_market(&self, address: &str) {
        let one: Vec<_> = self.market_addresses().into_iter().filter(|a| a == address).collect();
        self.look_at_markets(&one);
    }

    /// The ones that it's been a day for.
    pub(crate) fn check_markets_daily(&self) {
        if !self.store.get().updates {
            return;
        }
        let day = i64::try_from(DAY.as_millis()).unwrap_or(i64::MAX);
        let waited = |a: &String| self.markets.tried.lock().unwrap().get(a).is_none_or(|t| t.elapsed() > HOUR);
        let due: Vec<_> = self.market_addresses().into_iter().filter(|a| waited(a) && self.markets.get(a).checked.is_none_or(|c| now() - c > day)).collect();
        if !due.is_empty() {
            self.look_at_markets(&due);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_names_repositories() {
        let text = r##"{ "$schema": "x", "name": "Small things", "later": 1, "apps": [
            "someone/notes",
            { "address": "https://github.com/someone/tools#:apps/clock", "name": " Clock\u202e ", "description": "Says what time it is.", "later": true },
            "#:apps/here", "someone/notes",
            "/etc/app", "file:///etc/app", "http://localhost/a/b", "ext::sh -c x", "https://me:pw@example.com/a/b", 5,
            "https://localhost/a/b", "root@127.0.0.1:a/b", "https://github.com/a/\u202eb", "https://github.com/someone/tools/tree/main/apps/dice"
        ] }"##;
        let market = parse(text, &Address::parse("someone/market#next").unwrap()).unwrap();
        let said: Vec<_> = market.links.iter().map(|l| (l.name.as_str(), l.url.as_str(), l.folder.as_deref())).collect();
        assert_eq!(said, [
            ("notes", "https://github.com/someone/notes", None),
            ("Clock\\u{202e}", "https://github.com/someone/tools", Some("apps/clock")),
            ("here", "https://github.com/someone/market", Some("apps/here")),
            ("dice", "https://github.com/someone/tools", Some("apps/dice")),
        ]);
        assert_eq!(market.links[2].at.as_deref(), Some("next"));
        assert_eq!(market.broken.len(), 9, "{:?}", market.broken);
        assert!(!market.broken.iter().any(|b| b.contains("pw") || b.contains('\u{202e}')));
        let here = Address::parse("/c/d").unwrap();
        assert_eq!(parse(r#"{"apps":["/a/b"]}"#, &here).unwrap().links.len(), 1);
        assert!(parse(r#"{"apps":{}}"#, &here).is_err() && parse("", &here).is_err());
    }
}

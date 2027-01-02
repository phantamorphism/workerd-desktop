//! The npm packages that an app's workers import: whether they're there, and what gets them. An app lists them in a
//! `package.json`, as any project does, and esbuild puts them in the workers. Nothing here gets or runs anything.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::build::{BUNDLE, is_node};
use crate::config::{App, FILE};
use crate::programs::{Found, Kind, Need, Step};
use crate::{Tools, data_folder, service, socket_dir};

const LIST: &str = "package.json";
const LOCK: &str = "package-lock.json";
const NOTE: &str = "node_modules/.package-lock.json";
const NPM: &str = "registry.npmjs.org";
/// The scripts of a project that npm runs when it installs what that needs.
const OWN: [&str; 7] = ["preinstall", "install", "postinstall", "prepublish", "preprepare", "prepare", "postprepare"];
/// What a project's `.npmrc` can say without having npm run another program.
const PLAIN: &str = "registry allow-git allow-remote audit engine-strict fund install-links legacy-peer-deps lockfile-version loglevel omit include \
    package-lock prefer-dedupe prefer-offline progress save save-exact save-prefix strict-peer-deps strict-ssl update-notifier min-release-age ignore-scripts";

type Ranges = BTreeMap<String, Value>;

/// What a `package.json` lists, or a lock file about the project that it's for.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct List {
    dependencies: Ranges,
    dev_dependencies: Ranges,
    optional_dependencies: Ranges,
    scripts: BTreeMap<String, Value>,
    workspaces: Value,
}

impl List {
    fn range(&self, name: &str) -> Option<&Value> {
        [&self.dependencies, &self.dev_dependencies, &self.optional_dependencies].into_iter().find_map(|all| all.get(name))
    }

    fn names(&self) -> BTreeSet<&String> {
        self.dependencies.keys().chain(self.dev_dependencies.keys()).chain(self.optional_dependencies.keys()).collect()
    }

    fn has_scripts(&self) -> bool {
        OWN.iter().any(|name| self.scripts.contains_key(*name))
    }
}

/// One package in a lock file.
#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[derive(Default)]
struct Locked {
    version: Option<String>,
    resolved: Option<String>,
    link: bool,
    /// Whether an install can do without it.
    dev: bool,
    optional: bool,
    dev_optional: bool,
    peer: bool,
    has_install_script: bool,
    os: Vec<String>,
    cpu: Vec<String>,
    #[serde(flatten)]
    list: List,
}

impl Locked {
    /// Whether it's for this system. Of a package with programs, there's one for each.
    fn fits(&self) -> bool {
        let one = |all: &[String], here: &str| {
            let no = all.iter().any(|a| a.strip_prefix('!') == Some(here));
            !no && (all.iter().all(|a| a.starts_with('!')) || all.iter().any(|a| a == here))
        };
        let (os, cpu) = (if cfg!(target_os = "macos") { "darwin" } else { std::env::consts::OS }, if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" });
        one(&self.os, os) && one(&self.cpu, cpu)
    }
}

#[derive(Default, Deserialize)]
struct Lock {
    packages: Option<BTreeMap<String, Locked>>,
}

impl Lock {
    /// What it has for this system, by the folder that each goes in.
    fn all(&self) -> impl Iterator<Item = (&str, &Locked)> {
        self.packages.iter().flatten().filter(|(at, one)| at.contains("node_modules/") && !one.link && one.fits()).map(|(at, one)| (at.as_str(), one))
    }

    /// The packages that want to run something when they're installed.
    fn scripts(&self) -> BTreeSet<String> {
        self.all().filter(|(_, one)| one.has_install_script).filter_map(|(at, _)| Some(at.rsplit_once("node_modules/")?.1.to_owned())).collect()
    }
}

fn read<T: DeserializeOwned>(file: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

/// A folder and those above it, up to the one that's a Git repository. What's outside of that isn't the project's.
fn up(from: &Path) -> impl Iterator<Item = &Path> {
    let mut over = false;
    from.ancestors().take_while(move |dir| !std::mem::replace(&mut over, dir.join(".git").exists()))
}

/// Where an app's code is. A lone file runs from a folder that Cell made, and has its packages where it is itself.
fn code<'a>(app: &'a App, dir: &'a Path) -> &'a Path {
    app.workers.values().map(|w| Path::new(&w.main)).find(|main| main.is_absolute()).and_then(Path::parent).unwrap_or(dir)
}

/// The folder with the `package.json` that counts for an app.
pub fn home(app: &App, dir: &Path) -> Option<PathBuf> {
    up(code(app, dir)).find(|at| at.join(LIST).is_file()).map(Path::to_owned)
}

/// Whether this is one of the clones that Cell keeps for apps from Git.
fn is_clone(dir: &Path) -> bool {
    let all = data_folder().ok().and_then(|data| data.join("git").canonicalize().ok());
    all.is_some_and(|all| dir.canonicalize().is_ok_and(|dir| dir.starts_with(all)))
}

/// Which package an import is from, unless it's a file of the app's own or comes with the runtime.
fn package(import: &str) -> Option<String> {
    if is_node(import) || import.starts_with(['.', '/', '#']) || import.split('/').next().is_some_and(|first| first.contains(':')) {
        return None;
    }
    let parts = if import.starts_with('@') { 2 } else { 1 };
    Some(import.split('/').take(parts).collect::<Vec<_>>().join("/"))
}

/// The packages that an app's own code imports. Nothing when that can't be told, such as with a mistake in it.
fn imported(app: &App, dir: &Path) -> Option<BTreeSet<String>> {
    let (out, esbuild) = (socket_dir().ok()?, Tools::from_env().esbuild);
    let mut all = BTreeSet::new();
    let done = app.workers.values().filter(|w| !w.main.is_empty() && !w.bundled).try_for_each(|w| {
        let made = crate::build::esbuild(&esbuild, dir, &dir.join(&w.main), &out.join("w.js"), &BUNDLE.iter().chain(&["--packages=external"]).map(|a| (*a).to_owned()).collect::<Vec<_>>()).ok()?;
        all.extend(made.imports.iter().filter_map(|i| package(i)));
        Some(())
    });
    let _ = fs::remove_dir_all(&out);
    done.map(|()| all)
}

/// How a package that's listed is.
#[derive(PartialEq)]
enum Is {
    Here,
    /// Another version than the project wants by now.
    Old,
    Gone,
}

fn is(name: &str, home: &Path, from: &Path, list: &List, lock: Option<&Lock>) -> Is {
    let Some(at) = up(from).map(|dir| dir.join("node_modules").join(name)).find(|at| at.exists()) else { return Is::Gone };
    // One that someone linked to a folder of theirs is as they want it.
    let linked = fs::symlink_metadata(&at).is_ok_and(|m| m.is_symlink());
    let own = at.parent().is_some_and(|all| all.starts_with(home.join("node_modules")));
    let Some(packages) = lock.and_then(|l| l.packages.as_ref()).filter(|_| own && !linked) else { return Is::Here };
    #[derive(Deserialize)]
    struct Installed {
        version: Option<String>,
    }
    let asked = packages.get("").is_none_or(|root| root.list.range(name) == list.range(name));
    let wants = packages.get(&format!("node_modules/{name}")).and_then(|l| l.version.as_ref());
    let has = read::<Installed>(&at.join(LIST)).and_then(|i| i.version);
    if asked && (wants.is_none() || has.is_none() || wants == has.as_ref()) { Is::Here } else { Is::Old }
}

/// What in a project's `.npmrc` could have npm run a program, or send on something of whoever installs it.
fn odd(home: &Path) -> Option<String> {
    let text = fs::read_to_string(home.join(".npmrc")).unwrap_or_default();
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(['#', ';'])).find(|line| {
        let name = line.split('=').next().unwrap_or_default().trim().trim_end_matches("[]");
        let fine = name.starts_with("//") || name.strip_prefix('@').is_some_and(|n| n.ends_with(":registry")) || PLAIN.split_whitespace().any(|p| p == name);
        !fine || line.contains("${")
    }).map(|line| line.split('=').next().unwrap_or_default().trim().to_owned())
}

/// Whether npm can get what this app from Git needs without running anything of anyone's, and whether that's all there
/// is to do. If not, all of its `npm ci` runs, once someone agreed to that.
pub(crate) fn quiet(app: &App, dir: &Path) -> bool {
    let (Some(list), Some(lock)) = (read::<List>(&dir.join(LIST)), read::<Lock>(&dir.join(LOCK))) else { return false };
    lock.packages.is_some() && lock.scripts().is_empty() && !list.has_scripts() && odd(dir).is_none()
        // Its programs may want packages too, and nobody can tell which.
        && app.commands().is_empty() && !fs::read_to_string(dir.join(FILE)).is_ok_and(|text| text.contains("node_modules"))
}

/// Whether a project names a folder in it as one of its workspaces, more or less as npm reads that.
fn is_workspace(list: &List, path: &Path) -> bool {
    let all = list.workspaces.as_array().or_else(|| list.workspaces["packages"].as_array());
    let path: Vec<_> = path.iter().filter_map(|p| p.to_str()).collect();
    all.into_iter().flatten().filter_map(Value::as_str).any(|pattern| {
        let parts: Vec<_> = pattern.trim_start_matches("./").trim_end_matches('/').split('/').collect();
        let fits = |(pattern, part): (&&str, &&str)| pattern.split_once('*').map_or(pattern == part, |(start, end)| part.len() >= start.len() + end.len() && part.starts_with(start) && part.ends_with(end));
        match parts.iter().position(|p| *p == "**") {
            Some(at) => path.len() > at && parts[..at].iter().zip(&path).all(fits),
            None => parts.len() == path.len() && parts.iter().zip(&path).all(fits),
        }
    })
}

/// Where the packages come from, as names of servers.
fn servers(home: &Path, lock: Option<&Lock>) -> BTreeSet<String> {
    let host = |url: &str| {
        let rest = url.split_once("://")?.1;
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
        Some(host.rsplit('@').next().unwrap_or_default().to_owned()).filter(|h| !h.is_empty())
    };
    let named = fs::read_to_string(home.join(".npmrc")).unwrap_or_default();
    let named = named.lines().filter_map(|l| l.split_once('=')).filter(|(name, _)| name.trim().ends_with("registry")).filter_map(|(_, url)| host(url.trim()));
    let mut all: BTreeSet<_> = named.chain(lock.into_iter().flat_map(Lock::all).filter_map(|(_, one)| host(one.resolved.as_ref()?))).collect();
    if all.is_empty() {
        all.insert(NPM.into());
    }
    all
}

/// The files that say which packages a project wants, and the one where npm notes what it put there.
pub fn lists(home: &Path) -> [PathBuf; 3] {
    [home.join(LIST), home.join(LOCK), home.join(NOTE)]
}

/// Whether npm is done with a project where it has been before. It takes its note away first, and writes it last.
pub fn is_noted(home: &Path) -> bool {
    !home.join(LOCK).is_file() || home.join(NOTE).is_file()
}

/// Whether `package-lock.json` wants something else than npm put there, as after a `git pull`.
pub fn is_behind(home: &Path) -> bool {
    let (Some(lock), Some(note)) = (read::<Lock>(&home.join(LOCK)), read::<Lock>(&home.join(NOTE))) else { return false };
    let has = note.packages.unwrap_or_default();
    lock.all().any(|(at, one)| match has.get(at) {
        Some(had) => had.version != one.version,
        None => !(one.dev || one.optional || one.dev_optional || one.peer),
    })
}

/// The servers that the packages of an app come from, if it lists any.
pub fn from(app: &App, dir: &Path) -> BTreeSet<String> {
    let Some(home) = home(app, dir) else { return BTreeSet::new() };
    let listed = read::<List>(&home.join(LIST)).is_some_and(|l| !l.names().is_empty());
    if listed { servers(&home, read(&home.join(LOCK)).as_ref()) } else { BTreeSet::new() }
}

/// What gets an app the packages that it imports and lists, if any of them isn't there. One with a `build` of its own
/// sees to that itself.
pub fn look(app: &App, dir: &Path) -> Option<Need> {
    let clone = is_clone(dir);
    if app.build.is_some() || (clone && !app.build_steps(dir).is_empty()) {
        return None;
    }
    let home = home(app, dir)?;
    let list: List = read(&home.join(LIST))?;
    let lock: Option<Lock> = read(&home.join(LOCK));
    let (mut gone, mut old) = (BTreeSet::new(), BTreeSet::new());
    for name in list.names() {
        match is(name, &home, code(app, dir), &list, lock.as_ref()) {
            Is::Here => {}
            Is::Old => drop(old.insert(name.clone())),
            Is::Gone => drop(gone.insert(name.clone())),
        }
    }
    if gone.is_empty() && old.is_empty() {
        return None;
    }
    // Many projects list more than their workers use, such as tools. An app that runs without those goes on doing so.
    if let Some(used) = imported(app, dir) {
        gone.retain(|name| used.contains(name));
        old.retain(|name| used.contains(name));
    }
    let names: Vec<String> = gone.iter().chain(&old).cloned().collect();
    if names.is_empty() {
        return None;
    }
    let found = match way(app, &home, clone) {
        Err(why) => Found::No(why),
        Ok(()) => {
            let mut scripts: Vec<String> = lock.iter().flat_map(Lock::scripts).collect();
            if list.has_scripts() {
                scripts.insert(0, format!("its own {LIST}"));
            }
            Found::Get(Step::Packages {
                names,
                command: if clone && lock.is_some() { "npm ci" } else { "npm install" }.into(),
                folder: home.clone(),
                count: lock.as_ref().map(|l| l.all().count()),
                from: servers(&home, lock.as_ref()).into_iter().collect(),
                scripts,
                run_scripts: false,
                old: gone.is_empty(),
            })
        }
    };
    Some(Need { kind: Kind::Packages, name: PACKAGES.into(), found, sure: true })
}

pub(crate) const PACKAGES: &str = "npm packages";

/// Whether Cell can have npm do it.
fn way(app: &App, home: &Path, clone: bool) -> Result<(), String> {
    let there = home.display();
    if !home.join(LOCK).is_file() {
        let others = [("pnpm-lock.yaml", "pnpm", "pnpm install"), ("yarn.lock", "Yarn", "yarn"), ("bun.lock", "Bun", "bun install"), ("bun.lockb", "Bun", "bun install")];
        if let Some((_, by, command)) = others.iter().find(|(file, ..)| home.join(file).is_file()) {
            return Err(if clone { format!("{} gets its packages with {by}, so its {FILE} has to say that in \"build\"", app.name) } else { format!("They come with {by} here. Run `{command}` in {there}") });
        }
    }
    let above = up(home).skip(1).find(|dir| read::<List>(&dir.join(LIST)).is_some_and(|l| home.strip_prefix(dir).is_ok_and(|path| is_workspace(&l, path))));
    if let Some(above) = above {
        return Err(if clone { format!("It's one of several projects in its repository, so its {FILE} has to say in \"build\" how to get them") } else { format!("It's one of the projects in {0}. Run `npm install` in {0}", above.display()) });
    }
    if let Some(what) = odd(home) {
        return Err(format!("Its .npmrc sets {what}, which can have npm run something. {}", if clone { format!("So its {FILE} has to say in \"build\" how to get them") } else { format!("If that's yours, run `npm install` in {there}") }));
    }
    if service::find("npm").is_none() {
        return Err("npm gets them, and isn't on this computer. It comes with Node, from nodejs.org".into());
    }
    Ok(())
}

/// Adds to what esbuild says what to do about a package that isn't there.
pub(crate) fn explain(app: &App, dir: &Path, said: String) -> String {
    let missing: BTreeSet<_> = said.lines().filter_map(|l| package(l.split_once("Could not resolve \"")?.1.split_once('"')?.0)).collect();
    if missing.is_empty() {
        return said;
    }
    let (home, clone) = (home(app, dir), is_clone(dir));
    let list = home.as_ref().and_then(|home| read::<List>(&home.join(LIST))).unwrap_or_default();
    let not: Vec<_> = missing.iter().filter(|name| list.range(name).is_none()).cloned().collect();
    let at = home.as_deref().unwrap_or_else(|| code(app, dir)).display();
    let many = |one: &'static str, more: &'static str| if not.len() > 1 { more } else { one };
    let hint = match &app.build {
        Some(steps) if !clone && !steps.is_empty() => format!("This app gets its packages in its own \"build\", which Cell runs for an app from Git. In a folder of yours, run that there: {}", steps.join(", then ")),
        _ if !not.is_empty() && clone => format!("{} {} in the {LIST} of this app. Whoever makes it has to list {} there.", not.join(" and "), many("isn't", "aren't"), many("it", "them")),
        _ if !not.is_empty() => {
            let it = many("it", "them");
            format!("{} {} in a {LIST} here. This gets {it} and lists {it}: cd '{at}' && npm install {}", not.join(" and "), many("isn't", "aren't"), not.join(" "))
        }
        _ if clone => return said,
        _ => format!("{} in its {LIST}, and {} here yet. `cell get '{}'` gets {}, and so does Start in Cell's window.", list_of(&missing, "is", "are"), if missing.len() > 1 { "aren't" } else { "isn't" }, dir.display(), if missing.len() > 1 { "them" } else { "it" }),
    };
    format!("{said}\n\n{hint}")
}

fn list_of(all: &BTreeSet<String>, one: &str, more: &str) -> String {
    let names: Vec<_> = all.iter().map(String::as_str).collect();
    format!("{} {}", names.join(" and "), if all.len() > 1 { more } else { one })
}

/// What npm is told that it can do without. An older one doesn't know all of these, and a flag would trouble it.
pub const SETTINGS: [(&str, &str); 6] = [("npm_config_audit", "false"), ("npm_config_fund", "false"), ("npm_config_update_notifier", "false"), ("npm_config_progress", "false"),
    // npm 12 gets nothing from Git or a plain address unless it's told to. This is for what package.json names itself.
    ("npm_config_allow_git", "root"), ("npm_config_allow_remote", "root")];

/// The flags that decide what runs besides npm. They go before all that a project or a computer says itself. `nothing`
/// is a program that does nothing.
pub fn flags(run_scripts: bool, nothing: &Path) -> Vec<String> {
    let mut all = vec!["--git=git".to_owned()];
    if run_scripts {
        // npm 12 wants a list of the packages whose scripts run. Someone has agreed to them here.
        all.extend(["--ignore-scripts=false".into(), "--dangerously-allow-all-scripts".into()]);
    } else {
        // Before npm 12, a package from Git had its `prepare` run all the same. With this for a shell, that does nothing.
        all.extend(["--ignore-scripts".into(), format!("--script-shell={}", nothing.display())]);
    }
    all
}

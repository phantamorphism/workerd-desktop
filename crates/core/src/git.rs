//! Git, as the computer has it: its own sign-ins, and nothing of them kept or asked for here.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use cell_host::tend::{Cancel, Errand};
use serde::{Deserialize, Serialize};

use crate::Answer;
use crate::apps::plain;
use crate::versions::{Version, newest};

/// How long a look at a repository can take, and getting one.
const LOOK: Duration = Duration::from_secs(60);
const FETCH: Duration = Duration::from_secs(30 * 60);
/// For a file in which others are listed. Nobody waits for that.
const LIST: Duration = Duration::from_secs(2 * 60);

/// Where a repository is, and what of it someone wants.
#[derive(Debug, Clone, PartialEq)]
pub struct Address {
    pub url: String,
    /// A branch or a tag, when they named one.
    pub at: Option<String>,
    /// A folder in it.
    pub folder: Option<String>,
    /// What follows `/tree/` in an address from a browser: a branch or a tag, and then a folder. Which part is
    /// which takes a look at the repository, since both can have slashes.
    pub tree: Option<String>,
}

const HOW: &str = "Give the address of a Git repository, such as https://github.com/someone/app, git@github.com:someone/app.git or someone/app for one on GitHub";

impl Address {
    pub fn parse(text: &str) -> Answer<Self> {
        let text = text.trim();
        let (url, rest) = text.split_once('#').map_or((text, None), |(url, rest)| (url, Some(rest)));
        // As Docker has it: #branch, #branch:folder or #:folder
        let (at, folder) = rest.map_or((None, None), |r| r.split_once(':').map_or((Some(r), None), |(at, folder)| (Some(at), Some(folder))));
        let given = |s: Option<&str>| s.map(|s| s.trim_matches('/').to_owned()).filter(|s| !s.is_empty());
        let (at, folder) = (given(at), given(folder));
        if url.is_empty() || plain(text) != text || url.starts_with('-') || url.chars().any(|c| c.is_control() || c.is_whitespace() && !url.starts_with('/')) {
            return Err(format!("{HOW}."));
        }
        if at.as_ref().is_some_and(|at| !is_ref(at)) {
            return Err("After the #, give the name of a branch or a tag.".into());
        }
        folder.as_deref().map(inside).transpose()?;
        let (url, tree) = match url.split_once("://") {
            Some(("https" | "http" | "ssh" | "file", _)) => web(url)?,
            Some((other, _)) => return Err(format!("Cell gets repositories over https and ssh, not {other}.")),
            None if url.starts_with('/') => (url.to_owned(), None),
            None => (short(url).ok_or_else(|| format!("{HOW}."))?, None),
        };
        if tree.is_some() && (at.is_some() || folder.is_some()) {
            return Err("This address names a branch twice. Leave out what comes after the #.".into());
        }
        Ok(Self { url, at, folder, tree })
    }

    /// What people would call it.
    pub fn name(&self) -> &str {
        name_of(&self.url)
    }
}

pub fn name_of(url: &str) -> &str {
    let last = url.trim_end_matches('/').rsplit(['/', ':']).next().unwrap_or(url);
    last.strip_suffix(".git").unwrap_or(last)
}

/// Whether two addresses are of the same repository. People clone over https or ssh, and with `.git` or without.
pub fn same_place(a: &str, b: &str) -> bool {
    fn place(url: &str) -> String {
        let (scheme, rest) = url.split_once("://").map_or((None, url), |(scheme, rest)| (Some(scheme), rest));
        let (host, path) = match scheme {
            None if rest.starts_with('/') => ("", rest),
            None => rest.split_once(':').unwrap_or((rest, "")),
            Some(_) => rest.split_once('/').unwrap_or((rest, "")),
        };
        let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
        // The port is the server's way in for https or ssh, so it says nothing about which repository it is.
        let host = host.rsplit_once(':').filter(|(_, port)| port.bytes().all(|b| b.is_ascii_digit())).map_or(host, |(host, _)| host);
        let path = path.trim_matches('/');
        format!("{host}/{}", path.strip_suffix(".git").unwrap_or(path)).to_lowercase()
    }
    place(a) == place(b)
}

fn web(url: &str) -> Answer<(String, Option<String>)> {
    let (scheme, rest) = url.split_once("://").expect("checked");
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (who, host) = host.rsplit_once('@').map_or((None, host), |(who, host)| (Some(who), host));
    if who.is_some_and(|who| scheme != "ssh" || who.contains(':')) {
        return Err("Take the name or password before the @ out of the address. Cell keeps none, and uses the sign-in that Git on this computer has already.".into());
    }
    let plain = host.rsplit_once(':').filter(|(_, port)| port.bytes().all(|b| b.is_ascii_digit())).map_or(host, |(h, _)| h);
    if scheme == "http" && !["localhost", "127.0.0.1", "[::1]"].contains(&plain) {
        return Err("Use an https address. Anyone on the way could change what comes over http.".into());
    }
    if scheme != "file" && (host.is_empty() || host.starts_with('-') || path.trim_matches('/').is_empty()) {
        return Err(format!("{HOW}."));
    }
    // What a browser shows for a folder or a branch, on GitHub and on GitLab.
    let split = if scheme == "https" { url.split_once("/-/tree/").or_else(|| url.split_once("/tree/")) } else { None };
    let (url, tree) = split.map_or((url, None), |(url, tree)| (url, Some(tree.split('?').next().unwrap_or(tree).trim_matches('/').to_owned())));
    Ok((url.trim_end_matches('/').to_owned(), tree.filter(|t| !t.is_empty())))
}

/// `someone/app` on GitHub, `github.com/someone/app`, or what ssh takes: `git@host:path`.
fn short(text: &str) -> Option<String> {
    let name = |s: &str| !s.is_empty() && !s.starts_with(['.', '-']) && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if let Some((host, path)) = text.split_once(':') {
        let (who, host) = host.split_once('@').map_or(("git", host), |(w, h)| (w, h));
        return (name(who) && name(host) && !path.is_empty() && !path.starts_with(['-', ':'])).then(|| text.to_owned());
    }
    let parts: Vec<_> = text.trim_end_matches('/').split('/').collect();
    match parts[..] {
        [who, what] if name(who) && name(what) => Some(format!("https://github.com/{who}/{what}")),
        [host, _, _, ..] if host.contains('.') && parts.iter().all(|p| name(p)) => Some(format!("https://{}", parts.join("/"))),
        _ => None,
    }
}

/// What Git takes as the name of a branch or a tag, more or less: nothing in it is more than a name.
fn is_ref(s: &str) -> bool {
    !s.is_empty() && !s.starts_with(['-', '/']) && !s.contains("..") && !s.contains("@{") && !s.chars().any(|c| c.is_control() || " ~^:?*[\\".contains(c))
}

/// A folder in a repository, and never one outside it.
pub fn inside(folder: &str) -> Answer<&Path> {
    let path = Path::new(folder);
    if path.components().all(|c| matches!(c, Component::Normal(_))) { Ok(path) } else { Err(format!("{folder} isn't a folder in the repository.")) }
}

/// What someone follows in a repository.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Follows {
    /// The newest version, or where there are none, what's on the main branch.
    Newest,
    Branch(String),
    /// Nothing: it stays as it is.
    Tag(String),
}

/// One state of a repository.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct At {
    /// The tag or the branch.
    pub name: String,
    pub commit: String,
    #[serde(default)]
    pub tag: bool,
}

impl At {
    pub fn version(&self) -> Option<Version> {
        Version::parse(&self.name).filter(|_| self.tag)
    }

    /// For people: `1.2.0`, or `main, 3f2a1bc`.
    pub fn label(&self) -> String {
        self.version().map_or_else(|| format!("{}, {}", plain(&self.name), &self.commit[..self.commit.len().min(7)]), |v| v.to_string())
    }
}

/// The branches and tags of a repository.
#[derive(Debug, Default)]
pub struct Refs {
    main: Option<String>,
    branches: Vec<(String, String)>,
    tags: Vec<(String, String)>,
}

impl Refs {
    /// Reads what `git ls-remote --symref` prints.
    fn parse(text: &str) -> Self {
        let (mut refs, mut head) = (Self::default(), None);
        for line in text.lines() {
            let Some((what, name)) = line.split_once('\t') else { continue };
            if let Some(to) = what.strip_prefix("ref: refs/heads/").filter(|_| name == "HEAD") {
                refs.main = Some(to.to_owned());
            } else if name == "HEAD" {
                head = Some(what.to_owned());
            } else if let Some(branch) = name.strip_prefix("refs/heads/") {
                refs.branches.push((branch.to_owned(), what.to_owned()));
            } else if let Some(tag) = name.strip_prefix("refs/tags/") {
                match tag.strip_suffix("^{}") {
                    // A tag with a message is a thing of its own, and this is the commit that it names.
                    Some(tag) => refs.tags.iter_mut().filter(|(t, _)| t == tag).for_each(|(_, commit)| what.clone_into(commit)),
                    None => refs.tags.push((tag.to_owned(), what.to_owned())),
                }
            }
        }
        // An old server doesn't say which branch is the main one.
        refs.main = refs.main.or_else(|| {
            let same: Vec<_> = refs.branches.iter().filter(|(_, c)| Some(c) == head.as_ref()).map(|(b, _)| b).collect();
            same.iter().find(|b| ["main", "master"].contains(&b.as_str())).or(same.first()).map(|b| (*b).clone())
        });
        refs
    }

    fn branch(&self, name: &str) -> Option<At> {
        self.branches.iter().find(|(b, _)| b == name).map(|(name, commit)| At { name: name.clone(), commit: commit.clone(), tag: false })
    }

    fn tag(&self, name: &str) -> Option<At> {
        self.tags.iter().find(|(t, _)| t == name).map(|(name, commit)| At { name: name.clone(), commit: commit.clone(), tag: true })
    }

    /// Where someone who follows this is now.
    pub fn now(&self, follows: &Follows) -> Answer<At> {
        match follows {
            Follows::Newest => match newest(self.tags.iter().map(|(t, _)| t.as_str())) {
                Some((_, tag)) => self.tag(tag),
                None => self.main.as_ref().and_then(|b| self.branch(b)),
            }
            .ok_or_else(|| "There's nothing in this repository yet.".into()),
            Follows::Branch(name) => self.branch(name).ok_or_else(|| format!("The repository has no branch {name} any more.")),
            Follows::Tag(name) => self.tag(name).ok_or_else(|| format!("The repository has no tag {name} any more.")),
        }
    }

    /// What an address asks to follow, and the folder in the repository that it names.
    pub fn asked(&self, address: &Address) -> Answer<(Follows, Option<String>)> {
        let find = |name: &str| {
            let branch = self.branch(name).map(|_| Follows::Branch(name.to_owned()));
            branch.or_else(|| self.tag(name).map(|_| Follows::Tag(name.to_owned())))
        };
        if let Some(name) = &address.at {
            return find(name).map(|f| (f, address.folder.clone())).ok_or_else(|| format!("The repository has no branch or tag {name}."));
        }
        let Some(tree) = &address.tree else { return Ok((Follows::Newest, address.folder.clone())) };
        // The longest name that there is.
        let ends = tree.match_indices('/').map(|(i, _)| i).chain([tree.len()]).collect::<Vec<_>>();
        let (follows, end) = ends.into_iter().rev().find_map(|end| Some((find(&tree[..end])?, end))).ok_or_else(|| format!("The repository has no branch or tag {tree}."))?;
        let folder = Some(tree[end..].trim_matches('/').replace("%20", " ")).filter(|f| !f.is_empty());
        folder.as_deref().map(inside).transpose()?;
        // A browser names the main branch without anyone having asked for it.
        Ok((if follows == Follows::Branch(self.main.clone().unwrap_or_default()) { Follows::Newest } else { follows }, folder))
    }

    /// What's newer than `had` for someone who follows this, the newest first. Without `had`, that's all that there is.
    pub fn newer(&self, follows: &Follows, had: Option<&At>) -> Answer<Vec<At>> {
        if had.is_some() && matches!(follows, Follows::Tag(_)) {
            return Ok(Vec::new());
        }
        let now = self.now(follows)?;
        let mut all: Vec<_> = if *follows == Follows::Newest && now.tag {
            self.tags.iter().filter_map(|(tag, _)| self.tag(tag)).filter_map(|at| Some((at.version().filter(|v| !v.is_early())?, at))).collect()
        } else {
            Vec::new()
        };
        all.sort_by(|a, b| b.0.cmp(&a.0));
        let all = if all.is_empty() { vec![now] } else { all.into_iter().map(|(_, at)| at).collect() };
        let newer = |now: &At| had.is_none_or(|had| match (now.version(), had.version()) {
            (Some(now), Some(had)) => now > had,
            // Without versions, every change counts. One whose versions went away has nothing to offer.
            (None, Some(_)) => false,
            (_, None) => now.commit != had.commit,
        });
        Ok(all.into_iter().filter(newer).collect())
    }
}

/// Gives a site, and the key with which to sign in there.
type SignsIn = dyn Fn() -> Option<(String, String)> + Send + Sync;
static SIGNS_IN: OnceLock<Box<SignsIn>> = OnceLock::new();

/// Says what Git signs in with where it can't by itself. Only the first call counts.
pub fn signs_in_with(f: impl Fn() -> Option<(String, String)> + Send + Sync + 'static) {
    let _ = SIGNS_IN.set(Box::new(f));
}

/// What a server says to someone that it doesn't know, or that it doesn't show this to.
const STRANGER: [&str; 9] = ["could not read Username", "Authentication failed", "Permission denied", "epository not found", "not found", "does not appear to be a git repository", "does not exist", "403", "401"];

/// Runs Git in `dir`. Its own sign-in goes first. Where that isn't enough, an account that's linked with Cell may be.
fn git(dir: &Path, args: &[&str], limit: Duration, cancel: &Cancel, about: Option<&str>) -> Answer<String> {
    let url = about.unwrap_or_default();
    let last = match once(dir, args, limit, cancel, url, None)? {
        Ok(out) => return Ok(out),
        Err(last) => last,
    };
    let stranger = { let said = last.join("\n"); STRANGER.iter().any(|p| said.contains(p)) };
    let key = SIGNS_IN.get().filter(|_| stranger).and_then(|gives| gives()).filter(|(site, _)| url.starts_with(&format!("{site}/")));
    let Some((site, key)) = key else { return Err(explain(&last, url)) };
    once(dir, args, limit, cancel, url, Some((&site, &key)))?.map_err(|last| explain(&last, url))
}

/// One try. With a key, Git uses that at its site and nothing else, and keeps it nowhere. The inner error is what Git said.
fn once(dir: &Path, args: &[&str], limit: Duration, cancel: &Cancel, url: &str, key: Option<(&str, &str)>) -> Answer<Result<String, Vec<String>>> {
    cancel.check()?;
    // No hook runs, of this user's or of the repository's, and a connection that says nothing for a minute is over.
    let always = ["core.hooksPath=/dev/null", "core.fsmonitor=false", "http.lowSpeedLimit=1", "http.lowSpeedTime=60", "gc.auto=0", "maintenance.auto=false"];
    // Without the first of these, the helpers that are set up here would hear of the key too, and keep it.
    let helper = key.map(|(site, _)| format!("credential.{site}.helper=!f() {{ test \"$1\" = get && echo username=x-access-token && echo \"password=$CELL_GIT_KEY\"; }}; f"));
    let signs_in = helper.iter().flat_map(|h| ["-c", "credential.helper=", "-c", h]);
    let args = always.iter().flat_map(|a| ["-c", a]).chain(signs_in).chain(args.iter().copied());
    let http = url.starts_with("http:");
    let mut env = vec![
        ("LC_ALL", "C"),
        // Nobody is there to type a password, so it says that it can't sign in.
        ("GIT_TERMINAL_PROMPT", "0"), ("GIT_ASKPASS", ""), ("SSH_ASKPASS_REQUIRE", "never"), ("GCM_INTERACTIVE", "never"),
        // What's kept in LFS comes from wherever the repository says. Its build can get that, after a yes.
        ("GIT_LFS_SKIP_SMUDGE", "1"),
        ("GIT_ALLOW_PROTOCOL", if http { "https:ssh:file:http" } else { "https:ssh:file" }),
        ("GIT_CEILING_DIRECTORIES", dir.parent().and_then(Path::to_str).unwrap_or("/")),
    ];
    env.extend(key.map(|(_, key)| ("CELL_GIT_KEY", key)));
    let errand = Errand { env: &env, ..Errand::new("git", args, dir, limit) };
    let done = errand.run(cancel, &|_| {}).map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { missing() } else { format!("git: {e}") })?;
    cancel.check()?;
    Ok(if done.ok { Ok(done.out) } else { Err(done.last) })
}

fn missing() -> String {
    let how = if cfg!(target_os = "macos") { "Run xcode-select --install in a terminal to get it" } else { "Install it, for example with apt install git" };
    format!("Git isn't on this computer, and Cell needs it for this. {how}, then try again.")
}

/// Puts what Git says in words for someone who only gave an address. Git's own stay below.
fn explain(last: &[String], url: &str) -> String {
    let said = last.join("\n");
    let has = |parts: &[&str]| parts.iter().any(|p| said.contains(p));
    if has(&["xcode-select", "xcrun: error"]) {
        return missing();
    }
    let what = if has(&["Could not resolve host", "Couldn't connect", "Failed to connect", "Connection timed out", "Network is unreachable", "Connection refused"]) {
        "The server doesn't answer. Check the address and the connection."
    } else if has(&["Host key verification failed"]) {
        "This computer hasn't met that server over ssh yet. Connect to it once in a terminal with ssh, and then try again."
    } else if has(&STRANGER) {
        return format!("There's no such repository, or Git on this computer isn't signed in to see it. This works once the same does in a terminal: git ls-remote {url}{}\n\n{said}", if url.starts_with("https://github.com/") { "\nOr link an account that can see it, in Cell's Settings under Connections." } else { "" });
    } else {
        "Git couldn't do that."
    };
    format!("{what}\n\n{said}")
}

/// Which of these files a repository in `root` ignores, such as what its build makes. None if Git can't tell.
pub fn ignored(root: &Path, files: &[PathBuf]) -> BTreeSet<PathBuf> {
    let names = files.iter().filter_map(|f| f.to_str());
    let args: Vec<_> = ["-c", "core.quotePath=false", "check-ignore", "--"].into_iter().chain(names).collect();
    git(root, &args, LOOK, &Cancel::default(), None).unwrap_or_default().lines().map(PathBuf::from).collect()
}

/// Which branches and tags there are.
pub fn refs(url: &str, cancel: &Cancel) -> Answer<Refs> {
    let said = git(Path::new("/"), &["ls-remote", "--symref", "--", url, "HEAD", "refs/heads/*", "refs/tags/*"], LOOK, cancel, Some(url))?;
    Ok(Refs::parse(&said))
}

/// Puts one state of a repository in `to`, a new folder, without its history. Gives back the commit that it got.
/// This runs nothing that's in it.
pub fn fetch(url: &str, at: &At, to: &Path, cancel: &Cancel) -> Answer<At> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let run = |args: &[&str]| git(to, args, FETCH, cancel, Some(url));
    run(&["init", "--quiet", "--template=", "."])?;
    run(&["remote", "add", "origin", url])?;
    let (from, here) = if at.tag { (format!("refs/tags/{}", at.name), format!("refs/tags/{}", at.name)) } else { (format!("refs/heads/{}", at.name), format!("refs/remotes/origin/{}", at.name)) };
    run(&["fetch", "--quiet", "--depth=1", "--no-tags", "--no-recurse-submodules", "origin", &format!("+{from}:{here}")])?;
    if at.tag {
        run(&["checkout", "--quiet", "--detach", &here])?;
    } else {
        run(&["checkout", "--quiet", "-B", &at.name, "--track", &format!("origin/{}", at.name)])?;
    }
    let commit = run(&["rev-parse", "HEAD"])?.trim().to_owned();
    Ok(At { commit, ..at.clone() })
}

/// One file of a repository, from a new folder `to` that goes again. Nothing is checked out, so neither a link nor a
/// filter in there does anything, and what's over `most` bytes stays where it is if the server can leave it out.
/// Where there is no such file, it gives back whether there's one named `other` instead, not deep in there.
pub fn one_file(url: &str, at: &At, to: &Path, file: &str, most: u64, other: &str, cancel: &Cancel) -> Answer<Result<String, bool>> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let run = |args: &[&str]| git(to, args, LIST, cancel, Some(url));
    run(&["init", "--quiet", "--bare", "--template=", "."])?;
    run(&["remote", "add", "origin", url])?;
    let from = if at.tag { format!("refs/tags/{}", at.name) } else { format!("refs/heads/{}", at.name) };
    run(&["fetch", "--quiet", "--depth=1", "--no-tags", "--no-recurse-submodules", &format!("--filter=blob:limit={}", most + 1), "origin", &format!("+{from}:refs/heads/list")])?;
    let all = run(&["ls-tree", "-r", "-z", "--full-tree", "refs/heads/list"])?;
    // A line is `mode type hash`, a tab and the path.
    let mut files = all.split('\0').filter_map(|l| l.split_once('\t')).filter(|(what, _)| what.starts_with("100"));
    let Some((what, _)) = files.clone().find(|(_, path)| *path == file) else {
        return Ok(Err(files.any(|(_, path)| path.rsplit('/').next() == Some(other) && path.matches('/').count() <= 3)));
    };
    let hash = what.rsplit(' ').next().unwrap_or_default();
    // Asking about one that was left out would get it after all.
    let left_out = run(&["rev-list", "--objects", "--no-walk", "--missing=print", "refs/heads/list"])?.lines().any(|l| l.strip_prefix('?') == Some(hash));
    if left_out || run(&["cat-file", "-s", hash])?.trim().parse::<u64>().map_or(true, |size| size > most) {
        return Err(format!("{file} is over {} MB.", most.div_ceil(1024 * 1024)));
    }
    run(&["cat-file", "blob", hash]).map(Ok)
}

/// The files in a clone that aren't as they were in this commit, and those that are new and not ignored. A new folder
/// counts as one.
pub fn changed(clone: &Path, commit: &str) -> Answer<Vec<String>> {
    let ask = |args: &[&str]| git(clone, args, LOOK, &Cancel::default(), None);
    let said = ask(&["diff", "--name-only", "--no-renames", "--no-ext-diff", "-z", commit, "--"])? + &ask(&["ls-files", "--others", "--exclude-standard", "--directory", "--no-empty-directory", "-z"])?;
    Ok(said.split('\0').filter(|l| !l.is_empty()).map(str::to_owned).collect())
}

/// The repository that this folder was cloned from, and where in it the folder is, with nothing for its top. This asks
/// only the clone itself.
pub fn cloned_from(dir: &Path) -> Option<(String, String)> {
    let top = dir.ancestors().find(|d| d.join(".git").exists())?;
    let url = git(top, &["config", "--local", "--get", "remote.origin.url"], LOOK, &Cancel::default(), None).ok()?;
    Some((url.trim().to_owned(), dir.strip_prefix(top).ok()?.to_str()?.to_owned()))
}

/// The folders in a clone that have an app in them, as paths from its top. None lies deep.
pub fn apps_in(clone: &Path, file: &str) -> Vec<PathBuf> {
    fn look(clone: &Path, at: &Path, deep: usize, file: &str, found: &mut Vec<PathBuf>) {
        if clone.join(at).join(file).is_file() {
            found.push(at.to_owned());
        }
        let mut folders: Vec<_> = std::fs::read_dir(clone.join(at))
            .into_iter()
            .flatten()
            .flatten()
            // A link isn't a folder here, so this can't leave the clone.
            .filter(|e| deep > 0 && e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.file_name())
            .filter(|n| !n.to_string_lossy().starts_with('.') && !["node_modules", "target", "dist", "vendor"].iter().any(|skip| n == skip))
            .collect();
        folders.sort();
        for folder in folders {
            look(clone, &at.join(folder), deep - 1, file, found);
        }
    }
    let mut found = Vec::new();
    look(clone, Path::new(""), 3, file, &mut found);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTED: &str = "ref: refs/heads/main\tHEAD\naaa\tHEAD\naaa\trefs/heads/main\nbbb\trefs/heads/feature/x\nt1\trefs/tags/v1.2.0\nccc\trefs/tags/v1.2.0^{}\nddd\trefs/tags/1.10.0\neee\trefs/tags/v2.0.0-beta.1\nfff\trefs/tags/nightly\n";

    #[test]
    fn an_address_leads_to_a_repository_and_carries_no_password() {
        let url = |text: &str| Address::parse(text).map(|a| a.url);
        for (text, expected) in [
            ("https://github.com/a/b", "https://github.com/a/b"),
            (" https://github.com/a/b.git/ ", "https://github.com/a/b.git"),
            ("a/b", "https://github.com/a/b"),
            ("github.com/a/b", "https://github.com/a/b"),
            ("git@github.com:a/b.git", "git@github.com:a/b.git"),
            ("ssh://git@host:22/a/b", "ssh://git@host:22/a/b"),
            ("http://localhost:3000/a/b", "http://localhost:3000/a/b"),
            ("/home/me/My Apps/b.git", "/home/me/My Apps/b.git"),
            ("file:///srv/b.git", "file:///srv/b.git"),
        ] {
            assert_eq!(url(text).as_deref(), Ok(expected), "{text}");
        }
        for text in ["", "b", "./b", "../b", "--upload-pack=x", "ext::sh -c x", "ext::sh", "https://h/\u{202e}a/b", "a/b#:x\u{200b}", "git://h/a", "http://h/a/b", "https://h", "-x@h:a", "h:-x", "https://-h/a", "a/b c", "https://h/a\nb"] {
            assert!(url(text).is_err(), "{text}");
        }
        for text in ["https://me:secret@h/a/b", "https://secret@h/a/b", "ssh://me:secret@h/a"] {
            let why = url(text).unwrap_err();
            assert!(why.contains("out of the address") && !why.contains("secret"), "{why}");
        }
        assert_eq!(name_of("git@h:a/b.git"), "b");
    }

    #[test]
    fn one_repository_has_several_addresses() {
        let one = "https://github.com/a/b";
        for same in ["https://github.com/a/b.git", "git@github.com:a/b.git", "ssh://git@github.com/a/b", "ssh://git@github.com:22/A/b/", "https://me@github.com/a/b"] {
            assert!(same_place(one, same), "{same}");
        }
        for other in ["https://github.com/a/bb", "https://github.com/c/b", "https://example.com/a/b", "git@example.com:a/b", "/a/b", ""] {
            assert!(!same_place(one, other), "{other}");
        }
        assert!(same_place("/srv/b.git", "file:///srv/b.git") && !same_place("/srv/b", "/srv/c"));
    }

    #[test]
    fn an_address_can_name_a_branch_and_a_folder() {
        let refs = Refs::parse(LISTED);
        let asked = |text: &str| refs.asked(&Address::parse(text).unwrap());
        let branch = |b: &str| Follows::Branch(b.into());
        assert_eq!(asked("a/b"), Ok((Follows::Newest, None)));
        assert_eq!(asked("a/b#main"), Ok((branch("main"), None)));
        assert_eq!(asked("a/b#:apps/x"), Ok((Follows::Newest, Some("apps/x".into()))));
        assert_eq!(asked("a/b#v1.2.0:x"), Ok((Follows::Tag("v1.2.0".into()), Some("x".into()))));
        assert_eq!(asked("https://github.com/a/b/tree/feature/x/apps/y"), Ok((branch("feature/x"), Some("apps/y".into()))));
        assert_eq!(asked("https://github.com/a/b/tree/main/apps/y"), Ok((Follows::Newest, Some("apps/y".into()))));
        assert_eq!(asked("https://gitlab.com/a/c/b/-/tree/1.10.0"), Ok((Follows::Tag("1.10.0".into()), None)));
        assert!(asked("a/b#gone").unwrap_err().contains("no branch or tag gone"));
        for bad in ["a/b#:../x", "a/b#--x", "a/b#x..y", "a/b#:/etc/../x"] {
            assert!(Address::parse(bad).is_err(), "{bad}");
        }
        assert!(asked("https://github.com/a/b/tree/main/../x").is_err());
    }

    #[test]
    fn what_is_newer_depends_on_what_someone_follows() {
        let refs = Refs::parse(LISTED);
        let at = |name: &str, commit: &str, tag| At { name: name.into(), commit: commit.into(), tag };
        let newest = refs.now(&Follows::Newest).unwrap();
        assert_eq!((newest.label().as_str(), newest.commit.as_str()), ("1.10.0", "ddd"));
        assert_eq!(refs.now(&Follows::Tag("v1.2.0".into())).unwrap().commit, "ccc");
        let newer = |follows: Follows, had: At| refs.newer(&follows, Some(&had)).unwrap().into_iter().next().map(|n| n.name);
        assert_eq!(newer(Follows::Newest, at("v1.2.0", "ccc", true)).as_deref(), Some("1.10.0"));
        assert_eq!(newer(Follows::Newest, at("v1.11.0", "zzz", true)), None);
        assert_eq!(newer(Follows::Newest, at("main", "aaa", false)).as_deref(), Some("1.10.0"));
        assert_eq!(newer(Follows::Tag("v1.2.0".into()), at("v1.2.0", "ccc", true)), None);
        assert_eq!(newer(Follows::Branch("main".into()), at("main", "aaa", false)), None);
        assert_eq!(newer(Follows::Branch("main".into()), at("main", "old", false)).as_deref(), Some("main"));
        let all = |had: Option<&At>| refs.newer(&Follows::Newest, had).unwrap().into_iter().map(|n| n.name).collect::<Vec<_>>();
        assert_eq!(all(None), ["1.10.0", "v1.2.0"]);
        assert_eq!(all(Some(&at("v1.2.0", "ccc", true))), ["1.10.0"]);
        let plain = Refs::parse("aaa\tHEAD\nbbb\trefs/heads/a\naaa\trefs/heads/main\n");
        assert_eq!(plain.now(&Follows::Newest).unwrap().label(), "main, aaa");
        assert!(Refs::parse("").now(&Follows::Newest).is_err());
    }
}

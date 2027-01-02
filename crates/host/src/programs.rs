//! The programs that an app needs, and the data files of those: which way there is to get each on this system, and where
//! it is then. Nothing here gets or runs anything. Cell's core does, once someone agreed.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::config::{App, System, Way};
use crate::{data_folder, packages, service};

/// What ran to install a program for an app, so that another command isn't taken for done.
const RAN: &str = "commands.json";

/// What an app needs by a name: a program, or data for one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Program,
    File,
    /// All that an app's workers import from npm.
    Packages,
}

/// Something to do on this computer before an app can start, for someone to agree to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "how")]
pub enum Step {
    /// Cell fetches this and keeps it in its own folder. `unpacked` is what an archive takes there.
    Download { name: String, url: String, sha256: String, bytes: u64, unpacked: Option<u64>, file: Option<String> },
    /// A command of whoever made the app, which can do anything.
    Run { name: String, command: String },
    /// npm gets the packages that an app's `package.json` lists, into the folder of that.
    Packages {
        /// Those that its workers import and that aren't there.
        names: Vec<String>,
        command: String,
        folder: PathBuf,
        /// How many there are with all that those need, if a lock file says so.
        count: Option<usize>,
        /// The servers that they come from.
        from: Vec<String>,
        /// Those that want to run a script of their own when they're installed.
        scripts: Vec<String>,
        /// Whether those scripts run. Only whoever agrees to this can say so.
        #[serde(default)]
        run_scripts: bool,
        /// Whether they're here in another version.
        old: bool,
    },
}

impl Step {
    /// This step as someone agreed to it, if they did. Whether scripts of packages run is theirs to say. The folder may
    /// be another one by now, as a clone moves to its own place.
    pub fn agreed(&self, to: &[Self]) -> Option<Self> {
        let bare = |one: &Self| {
            let (mut it, mut scripts) = (one.clone(), false);
            if let Self::Packages { run_scripts, folder, .. } = &mut it {
                scripts = std::mem::take(run_scripts);
                *folder = PathBuf::new();
            }
            (it, scripts)
        };
        let (_, scripts) = to.iter().map(bare).find(|(it, _)| *it == bare(self).0)?;
        let mut it = self.clone();
        if let Self::Packages { run_scripts, .. } = &mut it {
            *run_scripts = scripts;
        }
        Some(it)
    }

    /// The same with the scripts of packages.
    #[must_use]
    pub fn with_scripts(mut self) -> Self {
        if let Self::Packages { run_scripts, scripts, .. } = &mut self {
            *run_scripts = !scripts.is_empty();
        }
        self
    }
}

/// How it is with one of them.
#[derive(Debug, PartialEq)]
pub enum Found {
    Here(PathBuf),
    Get(Step),
    /// There's no way to it here, and why.
    No(String),
}

/// One thing that an app needs, and how it is with that.
#[derive(Debug)]
pub struct Need {
    pub kind: Kind,
    pub name: String,
    pub found: Found,
    /// Whether the app says how to get it, and so can't start without it.
    pub sure: bool,
}

/// Where Cell keeps what it fetched, each by its checksum. It isn't the apps' data, so no backup has it.
pub fn folder() -> Result<PathBuf, String> {
    Ok(data_folder()?.join("programs"))
}

/// The folder of a download: what an archive had in it, or the download itself.
pub fn home(folder: &Path, sha256: &str, archive: bool) -> PathBuf {
    folder.join(if archive { sha256.to_owned() } else { format!("{sha256}-whole") })
}

/// What the app wants of a download. One that isn't an archive is that itself, by the name that the app has for it.
pub fn place(folder: &Path, sha256: &str, file: Option<&str>, name: &str) -> PathBuf {
    let home = home(folder, sha256, file.is_some());
    if file == Some(".") { home } else { home.join(file.unwrap_or(name)) }
}

type Ran = BTreeMap<String, BTreeMap<String, String>>;

fn ran(folder: &Path) -> Ran {
    fs::read(folder.join(RAN)).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default()
}

/// What commands installed for an app, by program. That stays when the app goes.
pub fn installed(app: &str) -> BTreeMap<String, String> {
    folder().map(|folder| ran(&folder).remove(app).unwrap_or_default()).unwrap_or_default()
}

/// Notes what installed a program for an app, or forgets an app that's gone.
pub fn note(folder: &Path, app: &str, ran_now: Option<(&str, &str)>) -> Result<(), String> {
    let mut all = ran(folder);
    match ran_now {
        Some((program, command)) => drop(all.entry(app.to_owned()).or_default().insert(program.to_owned(), command.to_owned())),
        None if all.remove(app).is_none() => return Ok(()),
        None => {}
    }
    let (file, temp) = (folder.join(RAN), folder.join(format!("{RAN}-{}", std::process::id())));
    let text = serde_json::to_string_pretty(&all).expect("plain data");
    fs::create_dir_all(folder).and_then(|()| fs::write(&temp, text)).and_then(|()| fs::rename(&temp, &file)).map_err(|e| format!("{}: {e}", file.display()))
}

/// Where programs are looked for, as a command's PATH. Cell may have been started from the Dock, with a short one.
pub fn path() -> String {
    std::env::join_paths(service::places()).unwrap_or_default().to_string_lossy().into_owned()
}

/// Where a program is, by its name.
pub fn find(name: &str) -> Option<PathBuf> {
    service::find(name)
}

/// What a command starts with, past any variables that it sets.
fn first_word(command: &str) -> &str {
    command.split_whitespace().find(|word| !word.contains('=')).unwrap_or_default()
}

/// Looks for what an app names, by the ways that fit this system. One that's here already by any of them
/// counts. If none is, it's the first that can work.
fn look_in(app: &App, kind: Kind, dir: &Path, name: &str, folder: &Path, here: &[System]) -> Found {
    let all = if kind == Kind::Program { &app.programs } else { &app.files };
    let is_there = |at: &Path| if kind == Kind::Program { at.is_file() } else { at.exists() };
    let ways: Vec<&Way> = all.get(name).into_iter().flatten().filter(|way| way.on.fits(here)).collect();
    let (mut get, mut why) = (None, None);
    for way in &ways {
        match (&way.download, &way.run, &way.file) {
            (Some(url), _, file) => {
                let sha256 = way.sha256.clone().unwrap_or_default();
                let at = place(folder, &sha256, file.as_deref(), name);
                if is_there(&at) {
                    return Found::Here(at);
                }
                get = get.or_else(|| Some(Step::Download { name: name.to_owned(), url: url.clone(), sha256, bytes: way.bytes.unwrap_or(0), unpacked: way.unpacked, file: file.clone() }));
            }
            (_, Some(command), _) => {
                let before = ran(folder).get(&app.id).and_then(|a| a.get(name).cloned());
                if let Some(at) = service::find(name).filter(|_| before.as_ref().is_none_or(|b| b == command)) {
                    return Found::Here(at);
                }
                let needs = first_word(command);
                if can_run(needs, dir) {
                    get = get.or_else(|| Some(Step::Run { name: name.to_owned(), command: command.clone() }));
                } else {
                    let called = if needs == "brew" { "Homebrew, which isn't on this computer. Its site is brew.sh".into() } else { format!("{needs}, a program that isn't on this computer") };
                    why = why.or_else(|| Some(format!("`{command}` installs {name}, and that needs {called}")));
                }
            }
            (_, _, Some(file)) => {
                let at = dir.join(file);
                match kind == Kind::Program && held_back(&at) {
                    _ if !is_there(&at) => why = why.or_else(|| Some(format!("{name} should be in the app's folder as {file}, and isn't"))),
                    true => why = why.or_else(|| Some(format!("macOS doesn't let {file} run, since it came here through a browser. Get the app with Install from Git, which leaves it usable"))),
                    false => return Found::Here(at),
                }
            }
            _ => {}
        }
    }
    if let Some(step) = get {
        return Found::Get(step);
    }
    // For any other system, whoever has the program can use it.
    match service::find(name).filter(|_| kind == Kind::Program && ways.is_empty()) {
        Some(at) => Found::Here(at),
        None => Found::No(why.unwrap_or_else(|| if all.contains_key(name) { format!("{} has no {name} for this system, {}", app.name, here.last().map_or("", |s| s.called())) } else { format!("{name} isn't installed") })),
    }
}

/// Whether a shell knows what a command starts with. It's asked, since it has words of its own.
fn can_run(word: &str, dir: &Path) -> bool {
    let plain = word.starts_with(|c: char| c.is_ascii_alphanumeric() || "./_".contains(c));
    !plain || Command::new("sh").args(["-c", "command -v \"$0\"", word]).env("PATH", path()).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// Whether macOS marked a file as one from a browser that nobody has allowed yet.
#[cfg(target_os = "macos")]
fn held_back(file: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(file.as_os_str().as_bytes()) else { return false };
    let mut text = [0u8; 256];
    // SAFETY: a plain system call, with strings that end and a buffer of the size that it's told.
    let size = unsafe { libc::getxattr(path.as_ptr(), c"com.apple.quarantine".as_ptr(), text.as_mut_ptr().cast(), text.len(), 0, 0) };
    let Ok(size) = usize::try_from(size) else { return false };
    let flags = String::from_utf8_lossy(&text[..size]).split(';').next().and_then(|f| u32::from_str_radix(f, 16).ok()).unwrap_or(0);
    // The bit for what its user said yes to.
    flags & 0x40 == 0
}
#[cfg(not(target_os = "macos"))]
fn held_back(_: &Path) -> bool {
    false
}

/// All that an app needs, each once and how it is with it. A program with a path of its own in the app's folder is there.
pub fn look(app: &App, dir: &Path) -> Result<Vec<Need>, String> {
    let mut all = look_from(app, dir, dir, &folder()?);
    all.extend(packages::look(app, dir));
    Ok(all)
}

fn look_from(app: &App, dir: &Path, programs: &Path, folder: &Path) -> Vec<Need> {
    let mut names: Vec<&String> = app.commands().iter().map(|c| &c[0]).filter(|name| !name.contains('/')).chain(app.programs.keys()).collect();
    names.sort_unstable();
    names.dedup();
    let need = |kind, name: &String, dir, sure| Need { kind, name: name.clone(), found: look_in(app, kind, dir, name, folder, System::HERE), sure };
    names.into_iter().map(|name| need(Kind::Program, name, programs, app.programs.contains_key(name))).chain(app.files.keys().map(|name| need(Kind::File, name, dir, true))).collect()
}

/// Every command of an app, with the environments of its services.
fn parts(app: &mut App) -> impl Iterator<Item = &mut String> {
    app.services.values_mut().flat_map(|s| s.command.iter_mut().chain(s.env.values_mut())).chain(app.jobs.values_mut().flat_map(|j| &mut j.command))
}

/// Puts where each thing is in the place of its name. What the app says nothing about is looked up when it runs.
/// `programs` is where a published app has the ones that it came with.
pub(crate) fn fill(app: &mut App, dir: &Path, programs: Option<&Path>) -> Result<(), String> {
    if app.programs.is_empty() && app.files.is_empty() {
        return Ok(());
    }
    let needs = look_from(app, dir, programs.unwrap_or(dir), &folder()?);
    for Need { kind, name, found, .. } in needs.into_iter().filter(|n| n.sure) {
        let at = match found {
            Found::Here(at) => at.to_string_lossy().into_owned(),
            Found::Get(_) => return Err(format!("It needs {name}, which isn't on this computer yet. Start it in Cell's window, or run `cell get '{}'`. Both show first how they get it", dir.display())),
            Found::No(why) => return Err(why),
        };
        let stands = match kind {
            Kind::Program => {
                let commands = app.services.values_mut().map(|s| &mut s.command).chain(app.jobs.values_mut().map(|j| &mut j.command));
                commands.filter(|c| c.first() == Some(&name)).for_each(|c| c[0].clone_from(&at));
                format!("{{program:{name}}}")
            }
            _ => format!("{{file:{name}}}"),
        };
        parts(app).filter(|part| part.contains(&stands)).for_each(|part| *part = part.replace(&stands, &at));
    }
    Ok(())
}

/// What an app has to do here before it can start.
pub fn steps(app: &App, dir: &Path) -> Result<Vec<Step>, String> {
    Ok(look(app, dir)?.into_iter().filter_map(|need| if let Found::Get(step) = need.found { Some(step) } else { None }).collect())
}

/// The checksums of all that an app can have fetched here, for whoever clears up.
pub fn downloads(app: &App) -> impl Iterator<Item = &str> {
    app.programs.values().chain(app.files.values()).flatten().filter_map(|way| way.sha256.as_deref())
}

/// A number of bytes, as people say it.
pub fn size(bytes: u64) -> String {
    let (mut n, mut unit) = (bytes as f64, "bytes");
    for next in ["KB", "MB", "GB"] {
        if n < 999.5 {
            break;
        }
        (n, unit) = (n / 1000.0, next);
    }
    if unit == "GB" { format!("{n:.1} {unit}") } else { format!("{n:.0} {unit}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUM: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn app(ways: &str) -> App {
        App::parse(&format!(r#"{{"id":"a.b","name":"B","compatibilityDate":"2026-12-01","workers":{{"web":{{"main":"a.js"}}}},"services":{{"s":{{"command":["tool-of-no-one","{{socket}}"]}}}},"programs":{{"tool-of-no-one":{ways}}}}}"#)).unwrap()
    }

    #[test]
    fn the_first_way_that_fits_and_can_work_is_the_one() {
        let temp = std::env::temp_dir().join(format!("wdt-programs-{}", std::process::id()));
        let (dir, folder) = (temp.join("app"), temp.join("programs"));
        fs::create_dir_all(dir.join("bin")).unwrap();
        let look = |app: &App, here: &[System]| look_in(app, Kind::Program, &dir, "tool-of-no-one", &folder, here);
        let (mac, linux) = ([System::Mac, System::MacArm64], [System::Linux, System::LinuxX64]);
        let download = |chip: &str| format!(r#"{{"on":"{chip}","download":"https://example.com/{chip}.tar.gz","sha256":"{SUM}","bytes":10,"unpacked":20,"file":"t/tool"}}"#);

        let both = app(&format!(r#"[{},{},{{"run":"sh get.sh"}}]"#, download("mac-arm64"), download("mac-x64")));
        assert_eq!(look(&both, &mac), Found::Get(Step::Download { name: "tool-of-no-one".into(), url: "https://example.com/mac-arm64.tar.gz".into(), sha256: SUM.into(), bytes: 10, unpacked: Some(20), file: Some("t/tool".into()) }));
        assert_eq!(look(&both, &linux), Found::Get(Step::Run { name: "tool-of-no-one".into(), command: "sh get.sh".into() }));
        let at = place(&folder, SUM, Some("t/tool"), "tool-of-no-one");
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(&at, "").unwrap();
        assert_eq!(look(&both, &mac), Found::Here(at));

        // A command whose own program isn't there gives way to the next one.
        let second = app(r#"[{"run":"A=1 no-such-installer get it"},{"on":["linux","windows"],"run":"sh get.sh"}]"#);
        assert!(matches!(look(&second, &mac), Found::No(why) if why.contains("needs no-such-installer")));
        assert!(matches!(look(&second, &linux), Found::Get(Step::Run { command, .. }) if command == "sh get.sh"));

        let own = app(r#"[{"on":"linux-x64","file":"bin/tool"},{"on":"mac","file":"bin/other"}]"#);
        fs::write(dir.join("bin/tool"), "").unwrap();
        assert_eq!(look(&own, &linux), Found::Here(dir.join("bin/tool")));
        assert!(matches!(look(&own, &mac), Found::No(why) if why.contains("bin/other")));
        assert!(matches!(look(&own, &[System::Windows, System::WindowsX64]), Found::No(why) if why.contains("for this system")));

        // What's installed for another app says nothing about this one's command.
        note(&folder, "a.b", Some(("x", "one"))).unwrap();
        note(&folder, "a.c", Some(("x", "two"))).unwrap();
        note(&folder, "a.b", None).unwrap();
        assert_eq!(ran(&folder).keys().collect::<Vec<_>>(), ["a.c"]);
        fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn what_stands_for_a_thing_becomes_where_it_is() {
        let temp = std::env::temp_dir().join(format!("wdt-fill-{}", std::process::id()));
        fs::create_dir_all(temp.join("voice")).unwrap();
        fs::write(temp.join("tool"), "").unwrap();
        let text = r#"{"id":"a.b","name":"B","compatibilityDate":"2026-12-01","workers":{"web":{"main":"a.js"}},"jobs":{"j":{"command":["./run.sh","--tool={program:tool}","{file:model}/a,{file:model}/b"]}},"programs":{"tool":[{"file":"tool"}]},"files":{"model":[{"file":"voice"}]}}"#;
        let mut app = App::parse(text).unwrap();
        fill(&mut app, &temp, None).unwrap();
        let at = temp.to_string_lossy();
        assert_eq!(app.jobs["j"].command, ["./run.sh".to_owned(), format!("--tool={at}/tool"), format!("{at}/voice/a,{at}/voice/b")]);
        for (from, to, why) in [("{file:model}/b", "{file:other}", "files: a command has {file:other}"), ("{file:model}/a,{file:model}/b", "x", "files.model: no service or job has {file:model}"), (r#"[{"file":"voice"}]"#, r#"[{"run":"get it"}]"#, "files.model[0].run")] {
            let said = App::parse(&text.replace(from, to)).unwrap_err();
            assert!(said.contains(why), "{said}");
        }
        assert_eq!([0, 999, 34_306_068, 560_000_000, 1_249_000_000].map(size), ["0 bytes", "999 bytes", "34 MB", "560 MB", "1.2 GB"]);
        fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn a_command_that_changed_counts_as_new() {
        let temp = std::env::temp_dir().join(format!("wdt-ran-{}", std::process::id()));
        let app = App::parse(r#"{"id":"a.b","name":"B","compatibilityDate":"2026-12-01","workers":{"web":{"main":"a.js"}},"services":{"s":{"command":["sh","{socket}"]}},"programs":{"sh":[{"run":"sh -c two"}]}}"#).unwrap();
        let look = || look_in(&app, Kind::Program, &temp, "sh", &temp, System::HERE);
        assert!(matches!(look(), Found::Here(_)));
        note(&temp, "a.b", Some(("sh", "sh -c one"))).unwrap();
        assert!(matches!(look(), Found::Get(Step::Run { .. })));
        note(&temp, "a.b", Some(("sh", "sh -c two"))).unwrap();
        assert!(matches!(look(), Found::Here(_)));
        fs::remove_dir_all(temp).unwrap();
    }
}

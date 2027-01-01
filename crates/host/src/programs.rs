//! The programs that an app needs and that it doesn't keep in its own folder under one name: which way there is to get
//! each on this system, and where it is then. Nothing here gets or runs anything. Cell's core does, once someone agreed.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::config::{App, System, Way};
use crate::{data_folder, service};

/// What ran to install a program for an app, so that another command isn't taken for done.
const RAN: &str = "commands.json";

/// Something to do on this computer before an app can start, for someone to agree to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "how")]
pub enum Step {
    /// Cell fetches this and keeps it in its own folder.
    Download { program: String, url: String, sha256: String, file: Option<String> },
    /// A command of whoever made the app, which can do anything.
    Run { program: String, command: String },
}

impl Step {
    pub fn program(&self) -> &str {
        match self {
            Self::Download { program, .. } | Self::Run { program, .. } => program,
        }
    }
}

/// How it is with one program.
#[derive(Debug, PartialEq)]
pub enum Found {
    Here(PathBuf),
    Get(Step),
    /// There's no way to it here, and why.
    No(String),
}

/// Where Cell keeps what it fetched, each by its checksum. It isn't the apps' data, so no backup has it.
pub fn folder() -> Result<PathBuf, String> {
    Ok(data_folder()?.join("programs"))
}

/// What was fetched, and the program in it. A download that isn't an archive is the program.
pub fn place(folder: &Path, sha256: &str, file: Option<&str>, program: &str) -> PathBuf {
    folder.join(sha256).join(file.unwrap_or(program))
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

/// What a command starts with, past any variables that it sets.
fn first_word(command: &str) -> &str {
    command.split_whitespace().find(|word| !word.contains('=')).unwrap_or_default()
}

/// Looks for a program that an app names, by the ways that fit this system. One that's here already by any of them
/// counts. If none is, it's the first that can work.
fn look_in(app: &App, dir: &Path, name: &str, folder: &Path, here: &[System]) -> Found {
    let ways: Vec<&Way> = app.programs.get(name).into_iter().flatten().filter(|way| way.on.fits(here)).collect();
    let (mut get, mut why) = (None, None);
    for way in &ways {
        match (&way.download, &way.run, &way.file) {
            (Some(url), _, file) => {
                let sha256 = way.sha256.clone().unwrap_or_default();
                let at = place(folder, &sha256, file.as_deref(), name);
                if at.is_file() {
                    return Found::Here(at);
                }
                get = get.or_else(|| Some(Step::Download { program: name.to_owned(), url: url.clone(), sha256, file: file.clone() }));
            }
            (_, Some(command), _) => {
                let before = ran(folder).get(&app.id).and_then(|a| a.get(name).cloned());
                if let Some(at) = service::find(name).filter(|_| before.as_ref().is_none_or(|b| b == command)) {
                    return Found::Here(at);
                }
                let needs = first_word(command);
                if can_run(needs, dir) {
                    get = get.or_else(|| Some(Step::Run { program: name.to_owned(), command: command.clone() }));
                } else {
                    let called = if needs == "brew" { "Homebrew, which isn't on this computer. Its site is brew.sh".into() } else { format!("{needs}, a program that isn't on this computer") };
                    why = why.or_else(|| Some(format!("`{command}` installs {name}, and that needs {called}")));
                }
            }
            (_, _, Some(file)) => {
                let at = dir.join(file);
                match held_back(&at) {
                    _ if !at.is_file() => why = why.or_else(|| Some(format!("{name} should be in the app's folder as {file}, and isn't"))),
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
    match service::find(name).filter(|_| ways.is_empty()) {
        Some(at) => Found::Here(at),
        None => Found::No(why.unwrap_or_else(|| if app.programs.contains_key(name) { format!("{} has no {name} for this system, {}", app.name, here.last().map_or("", |s| s.called())) } else { format!("{name} isn't installed") })),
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

/// All the programs that aren't in the app's folder by their own path, each once and how it is with them.
pub fn look(app: &App, dir: &Path) -> Result<Vec<(String, Found)>, String> {
    let folder = folder()?;
    let mut all: Vec<(String, Found)> = Vec::new();
    for name in app.commands().iter().map(|c| &c[0]).filter(|name| !name.contains('/')) {
        if !all.iter().any(|(n, _)| n == name) {
            all.push((name.clone(), look_in(app, dir, name, &folder, System::HERE)));
        }
    }
    Ok(all)
}

/// Puts where each program is in the place of its name. What the app says nothing about is looked up when it runs.
pub(crate) fn fill(app: &mut App, dir: &Path) -> Result<(), String> {
    if app.programs.is_empty() {
        return Ok(());
    }
    for (name, found) in look(app, dir)? {
        let at = match found {
            Found::Here(at) => at.to_string_lossy().into_owned(),
            Found::Get(_) => return Err(format!("It needs {name}, which isn't on this computer yet. Start it in Cell's window, or run `cell get '{}'`. Both show first how they get it", dir.display())),
            Found::No(_) if !app.programs.contains_key(&name) => continue,
            Found::No(why) => return Err(why),
        };
        let commands = app.services.values_mut().map(|s| &mut s.command).chain(app.jobs.values_mut().map(|j| &mut j.command));
        commands.filter(|c| c[0] == name).for_each(|c| c[0].clone_from(&at));
    }
    Ok(())
}

/// What an app has to do here before it can start.
pub fn steps(app: &App, dir: &Path) -> Result<Vec<Step>, String> {
    Ok(look(app, dir)?.into_iter().filter_map(|(_, found)| if let Found::Get(step) = found { Some(step) } else { None }).collect())
}

/// The checksums of all that an app can have fetched here, for whoever clears up.
pub fn downloads(app: &App) -> impl Iterator<Item = &str> {
    app.programs.values().flatten().filter_map(|way| way.sha256.as_deref())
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
        let look = |app: &App, here: &[System]| look_in(app, &dir, "tool-of-no-one", &folder, here);
        let (mac, linux) = ([System::Mac, System::MacArm64], [System::Linux, System::LinuxX64]);
        let download = |chip: &str| format!(r#"{{"on":"{chip}","download":"https://example.com/{chip}.tar.gz","sha256":"{SUM}","file":"t/tool"}}"#);

        let both = app(&format!(r#"[{},{},{{"run":"sh get.sh"}}]"#, download("mac-arm64"), download("mac-x64")));
        assert_eq!(look(&both, &mac), Found::Get(Step::Download { program: "tool-of-no-one".into(), url: "https://example.com/mac-arm64.tar.gz".into(), sha256: SUM.into(), file: Some("t/tool".into()) }));
        assert_eq!(look(&both, &linux), Found::Get(Step::Run { program: "tool-of-no-one".into(), command: "sh get.sh".into() }));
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
    fn a_command_that_changed_counts_as_new() {
        let temp = std::env::temp_dir().join(format!("wdt-ran-{}", std::process::id()));
        let app = App::parse(r#"{"id":"a.b","name":"B","compatibilityDate":"2026-12-01","workers":{"web":{"main":"a.js"}},"services":{"s":{"command":["sh","{socket}"]}},"programs":{"sh":[{"run":"sh -c two"}]}}"#).unwrap();
        let look = || look_in(&app, &temp, "sh", &temp, System::HERE);
        assert!(matches!(look(), Found::Here(_)));
        note(&temp, "a.b", Some(("sh", "sh -c one"))).unwrap();
        assert!(matches!(look(), Found::Get(Step::Run { .. })));
        note(&temp, "a.b", Some(("sh", "sh -c two"))).unwrap();
        assert!(matches!(look(), Found::Here(_)));
        fs::remove_dir_all(temp).unwrap();
    }
}

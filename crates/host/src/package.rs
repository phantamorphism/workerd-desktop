//! Prepares an app to be published on its own: its workers bundled and its config made, so that it
//! needs neither its source nor esbuild.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::config::{App, FILE, Way};
use crate::programs::{self, Found, Kind, Need};
use crate::build;

/// The folder in a published app that holds its workers and config.
pub(crate) const BUILD: &str = "build";

/// The config of a published app. It was made with the app, so where a class has data that had another name here before, this
/// makes one with that key, beside links to the rest.
pub(crate) fn config(made: &Path, out: &Path, moved: &BTreeMap<String, String>) -> Result<PathBuf, String> {
    let plain = made.join(build::CONFIG);
    if moved.is_empty() {
        return Ok(plain);
    }
    let at = |path: &Path| { let path = path.display().to_string(); move |e: std::io::Error| format!("{path}: {e}") };
    let _ = fs::remove_dir_all(out);
    fs::create_dir_all(out).map_err(at(out))?;
    for file in fs::read_dir(made).map_err(at(made))?.flatten().filter(|f| f.file_name() != build::CONFIG) {
        symlink(file.path(), out.join(file.file_name())).map_err(at(out))?;
    }
    let text = fs::read_to_string(&plain).map_err(at(&plain))?;
    let mut parts = text.split(build::KEY);
    let mut new = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (key, rest) = part.split_once('"').unwrap_or((part, ""));
        new += &format!("{}{}\"{rest}", build::KEY, moved.get(key).map_or(key, String::as_str));
    }
    let file = out.join(build::CONFIG);
    fs::write(&file, new).map_err(at(&file))?;
    Ok(file)
}

#[derive(Debug, Serialize)]
pub struct Package {
    pub id: String,
    pub name: String,
    pub version: String,
    pub icon: Option<PathBuf>,
    /// The native programs to ship with it: the name that the published app knows each by, and the file.
    pub programs: BTreeMap<String, PathBuf>,
}

/// Where something that the app names is, if it can be shipped. Its license goes along, from wherever it came.
fn shipped(app: &App, kind: Kind, name: &str, found: Found, dir: &Path, out: &Path) -> Result<PathBuf, String> {
    let at = |why: String| format!("{FILE}, {}.{name}: {why}", if kind == Kind::File { "files" } else { "programs" });
    let file = match found {
        Found::Here(file) => file,
        Found::Get(programs::Step::Download { .. }) => return Err(at(format!("it isn't on this computer yet, so it can't be shipped. `cell get '{}'` gets it", dir.display()))),
        Found::Get(_) => PathBuf::new(),
        Found::No(why) => return Err(at(why)),
    };
    let fetched = programs::folder()?;
    let Some(top) = [dir, &fetched].into_iter().find(|top| file.starts_with(top)) else {
        return Err(at(format!("{} gets it with a command, which a published app can't do yet. Name a download or a file for this system", app.name)));
    };
    for folder in file.ancestors().skip(1).take_while(|folder| *folder != top) {
        for one in fs::read_dir(folder).into_iter().flatten().flatten() {
            let called = one.file_name().to_string_lossy().to_uppercase();
            if ["LICENSE", "LICENCE", "NOTICE", "COPYING"].iter().any(|l| called.starts_with(l)) && one.path().is_file() {
                let to = out.join("licenses").join(name);
                fs::create_dir_all(&to).and_then(|()| fs::copy(one.path(), to.join(one.file_name()))).map_err(|e| format!("{}: {e}", to.display()))?;
            }
        }
    }
    Ok(file)
}

/// A file, or a folder with all that's in it. What a link leads to goes along.
fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    if !from.is_dir() {
        fs::create_dir_all(to.parent().expect("in a folder"))?;
        return fs::copy(from, to).map(drop);
    }
    fs::create_dir_all(to)?;
    fs::read_dir(from)?.try_for_each(|entry| entry.and_then(|e| copy(&e.path(), &to.join(e.file_name()))))
}

/// Writes the app in `dir` to `out`, ready for `Host::start_published`.
pub fn write(dir: &Path, out: &Path, esbuild: &Path) -> Result<Package, String> {
    let mut app = App::load(dir)?;
    if let Some(e) = &app.extends {
        return Err(format!("{} is an extension of {}, so it can't run on its own", app.name, e.app));
    }
    if let Some((a, _)) = app.added().first() {
        return Err(format!("{} uses {} from {}, an extension that a published app can't bring along yet", app.name, a.name, a.from));
    }
    if let Some((id, topic)) = app.follows().first() {
        return Err(format!("{} follows {topic} of {id}, and a published app runs without other apps", app.name));
    }
    if let Some((id, what)) = app.asks().first() {
        return Err(format!("{} asks {id} for {what}, and a published app runs without other apps", app.name));
    }
    if let Some(to) = app.connections().first() {
        return Err(format!("{} uses someone's account at {}, and a published app has no Cell beside it that could link one", app.name, crate::connections::service(to).expect("checked").name));
    }
    if !app.kinds.is_empty() {
        return Err(format!("{} is an extension of Cell, so it can't run on its own", app.name));
    }
    if let Some(i) = app.images().first() {
        return Err(format!("{}: a published app can't bring its containers along yet", i.at()));
    }
    if let Some((name, _)) = app.standing().first() {
        return Err(format!("{FILE}, services.{name}.container: a published app can't bring its containers along yet"));
    }
    build::build(&app, dir, &out.join(BUILD), esbuild, None, None)?;
    build::copy_assets(&app, dir, |name| out.join(BUILD).join("assets").join(name))?;
    let mut programs = BTreeMap::new();
    for Need { kind, name, found, .. } in programs::look(&app, dir)?.into_iter().filter(|n| n.sure && n.kind != Kind::Packages) {
        let file = shipped(&app, kind, &name, found, dir, out)?;
        if kind == Kind::File {
            let to = Path::new("files").join(&name);
            copy(&file, &out.join(&to)).map_err(|e| format!("{}: {e}", file.display()))?;
            app.files.insert(name, vec![Way { file: Some(to.to_string_lossy().into_owned()), ..Way::default() }]);
            continue;
        }
        let commands = app.services.values_mut().map(|s| &mut s.command).chain(app.jobs.values_mut().map(|j| &mut j.command));
        commands.filter(|c| c.first() == Some(&name)).for_each(|c| c[0] = file.to_string_lossy().into_owned());
        app.programs.remove(&name);
        let stands = format!("{{program:{name}}}");
        if app.services.values().flat_map(|s| s.command.iter().chain(s.env.values())).chain(app.jobs.values().flat_map(|j| &j.command)).any(|part| part.contains(&stands)) {
            let called = format!("program-{name}");
            programs.insert(called.clone(), file);
            app.programs.insert(name, vec![Way { file: Some(called), ..Way::default() }]);
        }
    }
    for (name, s) in &mut app.services {
        let shipped = format!("service-{name}");
        let file = dir.join(&s.command[0]);
        if Path::new(&s.command[0]).components().count() < 2 || !file.is_file() {
            return Err(format!("{FILE}, services.{name}.command: {} isn't a program in or near the app's folder, so it can't be shipped", s.command[0]));
        }
        programs.insert(shipped.clone(), file);
        s.command[0] = shipped;
        s.cloudflare = None;
    }
    for (name, j) in &mut app.jobs {
        let shipped = format!("job-{name}");
        let file = dir.join(&j.command[0]);
        if Path::new(&j.command[0]).components().count() < 2 || !file.is_file() {
            return Err(format!("{FILE}, jobs.{name}.command: {} isn't a program in or near the app's folder, so it can't be shipped", j.command[0]));
        }
        if j.command.iter().any(|part| part.contains("{app}")) {
            return Err(format!("{FILE}, jobs.{name}.command: {{app}} stands for the app's folder, which isn't in a published app. Only the program itself is"));
        }
        programs.insert(shipped.clone(), file);
        j.command[0] = format!("./{shipped}");
    }
    app.schema = None;
    // A published app has no extensions.
    app.brings.clear();
    app.build = None;
    let icon = app.icon.take().map(|i| dir.join(i));
    if let Some(icon) = icon.as_ref().filter(|i| !i.is_file()) {
        return Err(format!("{FILE}, icon: there is no file {}", icon.display()));
    }
    // Its notifications and its icon in the tray show these, so they're in the app as well.
    for (name, from) in [("icon.png", icon.clone()), ("tray.png", app.tray.as_ref().and_then(|t| t.icon.as_ref()).map(|i| dir.join(i)))] {
        let Some(from) = from.filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"))) else { continue };
        fs::copy(&from, out.join(name)).map_err(|e| format!("{}: {e}", from.display()))?;
        match &mut app.tray {
            Some(tray) if name == "tray.png" => tray.icon = Some(name.into()),
            _ => app.icon = Some(name.into()),
        }
    }
    let text = serde_json::to_string_pretty(&app).map_err(|e| e.to_string())?;
    fs::write(out.join(FILE), text).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(Package { version: app.version.unwrap_or_else(|| "0.1.0".into()), id: app.id, name: app.name, icon, programs })
}

//! Prepares an app to be published on its own: its workers bundled and its config made, so that it
//! needs neither its source nor esbuild.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::config::{App, FILE};
use crate::programs::{self, Found};
use crate::build;

/// The folder in a published app that holds its workers and config.
pub(crate) const BUILD: &str = "build";

#[derive(Debug, Serialize)]
pub struct Package {
    pub id: String,
    pub name: String,
    pub version: String,
    pub icon: Option<PathBuf>,
    /// The native programs to ship with it: the name that the published app knows each by, and the file.
    pub programs: BTreeMap<String, PathBuf>,
}

/// The file of a program that the app names, if it can be shipped. Its license goes along, from wherever it came.
fn shipped(app: &App, name: &str, found: Found, dir: &Path, out: &Path) -> Result<PathBuf, String> {
    let at = |why: String| format!("{FILE}, programs.{name}: {why}");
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
    if !app.kinds.is_empty() {
        return Err(format!("{} is an extension of Cell, so it can't run on its own", app.name));
    }
    if let Some(i) = app.images().first() {
        return Err(format!("{}: a published app can't bring its containers along yet", i.at()));
    }
    build::build(&app, dir, &out.join(BUILD), esbuild, None, None)?;
    build::copy_assets(&app, dir, |name| out.join(BUILD).join("assets").join(name))?;
    for (name, found) in programs::look(&app, dir)?.into_iter().filter(|(name, _)| app.programs.contains_key(name)).collect::<Vec<_>>() {
        let file = shipped(&app, &name, found, dir, out)?.to_string_lossy().into_owned();
        let commands = app.services.values_mut().map(|s| &mut s.command).chain(app.jobs.values_mut().map(|j| &mut j.command));
        commands.filter(|c| c[0] == name).for_each(|c| c[0].clone_from(&file));
    }
    app.programs.clear();
    let mut programs = BTreeMap::new();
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
    let text = serde_json::to_string_pretty(&app).map_err(|e| e.to_string())?;
    fs::write(out.join(FILE), text).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(Package { version: app.version.unwrap_or_else(|| "0.1.0".into()), id: app.id, name: app.name, icon, programs })
}

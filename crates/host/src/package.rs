//! Prepares an app to be published on its own: its workers bundled and its config made, so that it
//! needs neither its source nor esbuild.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::build;
use crate::config::{App, FILE};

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

//! Starting with the computer: one file where the system looks when its user logs in. On a Mac that's a launch
//! agent, and on Linux a systemd unit of the user's. Whether the file is there is the setting, so taking the file
//! away by hand turns it off as well. It starts the core with no window and no port.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::update::repo_of;
use crate::{Answer, home, replace};

/// What the core needs to know that only the one who starts it can say.
const HANDED_ON: [&str; 7] = ["CELL_DATA", "CELL_NAME", "CELL_SECRETS", "CELL_WORKERD", "CELL_ESBUILD", "XDG_DATA_HOME", "PATH"];

pub struct Login {
    file: PathBuf,
    /// On Linux, the link that turns the unit on.
    link: Option<PathBuf>,
    log: PathBuf,
}

/// For the settings.
#[derive(Debug, Serialize)]
pub struct Shown {
    on: bool,
    file: PathBuf,
    /// Why it can't be turned on here.
    missing: Option<String>,
}

impl Login {
    /// `data` tells one core from another, when there are several.
    pub fn of(data: &Path) -> Answer<Self> {
        let other = if std::env::var_os("CELL_DATA").is_some() { format!("-{:08x}", fnv(&data.to_string_lossy())) } else { String::new() };
        let log = data.join("core.log");
        if cfg!(target_os = "macos") {
            return Ok(Self { file: home()?.join(format!("Library/LaunchAgents/phantamorphism.cell{other}.plist")), link: None, log });
        }
        let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|d| d.is_absolute());
        let units = config.map_or_else(|| home().map(|h| h.join(".config")), Ok)?.join("systemd/user");
        let unit = format!("cell{other}.service");
        Ok(Self { link: Some(units.join("default.target.wants").join(&unit)), file: units.join(unit), log })
    }

    pub fn on(&self) -> bool {
        self.file.exists() && self.link.as_ref().is_none_or(|l| l.symlink_metadata().is_ok())
    }

    pub fn show(&self) -> Shown {
        let systemd = cfg!(target_os = "macos") || Path::new("/run/systemd/system").exists();
        Shown { on: self.on(), file: self.file.clone(), missing: (!systemd).then(|| "This computer has no systemd, which is what would start it.".into()) }
    }

    pub fn set(&self, on: bool) -> Answer<()> {
        let at = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
        if !on {
            for p in self.link.iter().chain([&self.file]) {
                fs::remove_file(p).or_else(|e| if e.kind() == ErrorKind::NotFound { Ok(()) } else { Err(at(p, e)) })?;
            }
            return Ok(());
        }
        let program = std::env::current_exe().map_err(|e| e.to_string())?;
        let env: BTreeMap<_, _> = HANDED_ON.iter().filter_map(|name| Some((*name, std::env::var(name).ok()?))).collect();
        let text = if self.link.is_some() { unit(&program, &env) } else { agent(self.file.file_stem().unwrap_or_default().to_string_lossy().as_ref(), &program, &env, &self.log) };
        let folder = self.file.parent().expect("in a folder");
        fs::create_dir_all(folder).map_err(|e| at(folder, e))?;
        replace(&self.file, text.as_bytes())?;
        if let Some(link) = self.link.as_ref().filter(|l| l.symlink_metadata().is_err()) {
            let folder = link.parent().expect("in a folder");
            fs::create_dir_all(folder).and_then(|()| symlink(&self.file, link)).map_err(|e| at(link, e))?;
        }
        Ok(())
    }

    /// Names this program in the file, when the one there has gone or is another version of the same Cell.
    pub fn refresh(&self) {
        let named = fs::read_to_string(&self.file).ok().and_then(|text| program_in(&text));
        let this = std::env::current_exe().ok();
        let moved = |p: &PathBuf| !p.exists() || Some(p) != this.as_ref() && repo_of(p).is_some_and(|repo| this.as_deref().and_then(repo_of) == Some(repo));
        if self.on() && named.as_ref().is_some_and(moved) {
            let _ = self.set(true);
        }
    }
}

pub(crate) fn fnv(s: &str) -> u32 {
    s.bytes().fold(0x811c_9dc5, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// It's started again when it crashes, and not after Quit or `cell stop`.
fn agent(label: &str, program: &Path, env: &BTreeMap<&str, String>, log: &Path) -> String {
    let env: String = env.iter().map(|(k, v)| format!("    <key>{k}</key><string>{}</string>\n", xml(v))).collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<!-- Written by Cell. "Start when I log in", in its settings, takes this away again. -->
<plist version="1.0"><dict>
  <key>Label</key><string>{label}</string>
  <key>ProgramArguments</key><array><string>{}</string><string>serve-login</string></array>
  <key>EnvironmentVariables</key><dict>
{env}  </dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
  <key>StandardErrorPath</key><string>{}</string>
</dict></plist>
"#,
        xml(&program.to_string_lossy()),
        xml(&log.to_string_lossy()),
    )
}

fn unit(program: &Path, env: &BTreeMap<&str, String>) -> String {
    // systemd reads % and $ in some places, and quotes as a shell would.
    let quoted = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%"));
    let env: String = env.iter().map(|(k, v)| format!("Environment={}\n", quoted(&format!("{k}={v}")))).collect();
    format!(
        "# Written by Cell. \"Start when I log in\", in its settings, takes this away again.\n[Unit]\nDescription=Cell\n\n[Service]\n\
         ExecStart={} serve-login\n{env}Restart=on-failure\nRestartSec=10\n\n[Install]\nWantedBy=default.target\n",
        quoted(&program.to_string_lossy()).replace('$', "$$"),
    )
}

/// The program that such a file starts.
fn program_in(text: &str) -> Option<PathBuf> {
    let named = match text.split_once("<key>ProgramArguments</key><array><string>") {
        Some((_, rest)) => rest.split_once("</string>")?.0.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"),
        None => text.split_once("ExecStart=\"")?.1.split_once("\" serve-login")?.0.replace("$$", "$").replace("%%", "%").replace("\\\"", "\"").replace("\\\\", "\\"),
    };
    Some(named.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_the_setting() {
        let folder = std::env::temp_dir().join(format!("wdt-login-{}", std::process::id()));
        for link in [None, Some(folder.join("default.target.wants/cell.service"))] {
            let login = Login { file: folder.join("cell.service"), link, log: folder.join("core.log") };
            assert!(!login.on());
            login.set(true).unwrap();
            login.set(true).unwrap();
            assert!(login.on());
            assert_eq!(program_in(&fs::read_to_string(&login.file).unwrap()), std::env::current_exe().ok());
            // A program that has gone is replaced with this one.
            let text = fs::read_to_string(&login.file).unwrap().replace(&std::env::current_exe().unwrap().to_string_lossy().into_owned(), "/gone/cell-core");
            fs::write(&login.file, text).unwrap();
            login.refresh();
            assert_eq!(program_in(&fs::read_to_string(&login.file).unwrap()), std::env::current_exe().ok());
            login.set(false).unwrap();
            login.set(false).unwrap();
            assert!(!login.on() && !login.file.exists());
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn odd_paths_come_through() {
        let (odd, env) = (Path::new("/a & b/100% \"c\" $d/cell-core"), BTreeMap::from([("PATH", "/x:<y>".to_owned())]));
        let (agent, unit) = (agent("l", odd, &env, odd), unit(odd, &env));
        assert_eq!((program_in(&agent).as_deref(), program_in(&unit).as_deref()), (Some(odd), Some(odd)));
        assert!(agent.contains("<string>/x:&lt;y&gt;</string>") && unit.contains("Environment=\"PATH=/x:<y>\""));
    }
}

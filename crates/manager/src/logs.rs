//! What the apps print, in one file for each app.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use workerd_host::LogLine;

pub fn file(folder: &Path, id: &str) -> PathBuf {
    folder.join(format!("{id}.log"))
}

struct To {
    folder: PathBuf,
    most: u64,
}

#[derive(Default)]
pub struct Logs {
    /// None when they aren't saved.
    to: Option<To>,
    files: HashMap<String, (File, u64)>,
}

impl Logs {
    pub fn set(this: &Mutex<Self>, folder: Option<PathBuf>, megabytes: u32) {
        let to = folder.map(|folder| To { folder, most: u64::from(megabytes) * 1024 * 1024 });
        *this.lock().unwrap() = Self { to, files: HashMap::new() };
    }

    /// Saving a log is never a reason to stop an app, so what fails here is left out.
    pub fn write(&mut self, id: &str, line: &LogLine) {
        let Some(to) = &self.to else { return };
        let at = OffsetDateTime::now_utc().replace_nanosecond(0).ok().and_then(|t| t.format(&Rfc3339).ok()).unwrap_or_default();
        let text = format!("{at} {}: {}\n", line.source, line.text);
        if !self.files.contains_key(id) {
            let Ok(open) = open(&to.folder, id) else { return };
            self.files.insert(id.to_owned(), open);
        }
        let Some((file, size)) = self.files.get_mut(id) else { return };
        if file.write_all(text.as_bytes()).is_ok() {
            *size += text.len() as u64;
        }
        if *size >= to.most {
            let _ = fs::rename(self::file(&to.folder, id), to.folder.join(format!("{id}.log.1")));
            self.files.remove(id);
        }
    }
}

fn open(folder: &Path, id: &str) -> std::io::Result<(File, u64)> {
    // Logs can hold anything that an app prints, so only this user can read them.
    fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    let file = OpenOptions::new().create(true).append(true).mode(0o600).open(file(folder, id))?;
    let size = file.metadata()?.len();
    Ok((file, size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_file_makes_way_for_a_new_one() {
        let folder = std::env::temp_dir().join(format!("wdt-logs-{}", std::process::id()));
        let logs = Mutex::new(Logs::default());
        let line = |text: String| LogLine { n: 1, source: "worker".into(), text };
        logs.lock().unwrap().write("a.b", &line("nowhere".into()));
        assert!(!folder.exists());
        Logs::set(&logs, Some(folder.clone()), 1);
        logs.lock().unwrap().write("a.b", &line("x".repeat(1024 * 1024)));
        logs.lock().unwrap().write("a.b", &line("after".into()));
        assert!(fs::read_to_string(file(&folder, "a.b")).unwrap().ends_with("Z worker: after\n"));
        assert!(fs::metadata(folder.join("a.b.log.1")).unwrap().len() > 1024 * 1024);
        fs::remove_dir_all(folder).unwrap();
    }
}

//! What has to be known about SQLite: workerd keeps each Durable Object in a database of its own.

use std::fs;
use std::path::Path;

use rusqlite::{Connection, OpenFlags};

/// The file with what was written last. It goes with the database, which isn't whole without it.
pub(crate) const LOG: &str = "-wal";

fn open(file: &Path) -> rusqlite::Result<Connection> {
    Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)
}

/// Makes one whole file of a copied database and its log, and looks it over. An error is what's wrong with it.
pub(crate) fn tidy(file: &Path) -> Result<(), String> {
    // One that no object wrote to yet.
    if fs::metadata(file).is_ok_and(|m| m.len() == 0) {
        return Ok(());
    }
    let check = || -> rusqlite::Result<String> {
        let db = open(file)?;
        db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        db.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
    };
    match check() {
        Ok(said) if said == "ok" => {}
        Ok(said) => return Err(said),
        Err(e) => return Err(e.to_string()),
    }
    // Closing it took the log away. If that's still there, something is in it.
    let log = file.with_file_name(format!("{}{LOG}", file.file_name().unwrap_or_default().to_string_lossy()));
    if log.exists() { Err("what was written last couldn't be added".into()) } else { Ok(()) }
}

/// Has the topics in restored data count on from where the data that it replaces was. Whoever follows one remembers
/// the number of the last event that it saw, and would miss what comes after if the numbers started over.
pub fn count_on(before: &Path, restored: &Path) -> Result<(), String> {
    let folder = Path::new("queues/Topic");
    for entry in fs::read_dir(before.join(folder)).into_iter().flatten().flatten() {
        let (name, old) = (entry.file_name(), entry.path());
        let now = restored.join(folder).join(&name);
        if old.extension().is_none_or(|e| e != "sqlite") || name == "metadata.sqlite" {
            continue;
        }
        const LAST: &str = "SELECT max(seq) FROM sqlite_sequence WHERE name = 'events'";
        // A topic that can't be read any more is no reason to keep someone from their older data.
        let Ok(Some(last)) = open(&old).and_then(|db| {
            db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
            db.query_row(LAST, [], |row| row.get::<_, Option<i64>>(0))
        }) else { continue };
        let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", now.display());
        let is_new = !now.exists();
        if is_new {
            // The topic came later than this data. It starts empty, with its numbers.
            fs::create_dir_all(now.parent().expect("it's in a folder")).and_then(|()| fs::copy(&old, &now)).map_err(|e| fail(&e))?;
        }
        let count = || -> rusqlite::Result<()> {
            let db = open(&now)?;
            if is_new {
                db.execute("DELETE FROM events", [])?;
            }
            if db.execute("UPDATE sqlite_sequence SET seq = max(seq, ?1) WHERE name = 'events'", [last])? == 0 {
                db.execute("INSERT INTO sqlite_sequence (name, seq) SELECT 'events', ?1 WHERE EXISTS (SELECT 1 FROM sqlite_schema WHERE name = 'events')", [last])?;
            }
            db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        };
        count().map_err(|e| fail(&e))?;
    }
    Ok(())
}

//! Apps that are ahead of this Cell: the newest version that it can still run, and what the ones after that wait for.

use std::fs;
use std::path::Path;

use cell_host::config::{FILE, Needs, THIS};
use cell_host::tend::Cancel;
use serde::{Deserialize, Serialize};

use crate::clones::remove;
use crate::git::{self, At, Follows, Refs};
use crate::versions::Version;
use crate::{Answer, Core, plain};

const BIGGEST: u64 = 1024 * 1024;
/// How many versions back to look. Each is a question to the server.
const MOST: usize = 20;

/// The newest version of an app, when it's for a newer Cell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Waits {
    at: String,
    cell: String,
}

impl Waits {
    /// Whether this Cell still can't run it. It may have been updated since.
    pub fn still(&self) -> bool {
        Version::parse(&self.cell).zip(Version::parse(THIS)).is_some_and(|(needs, this)| needs > this)
    }

    pub fn say(&self) -> String {
        plain(&format!("{} is out, and needs Cell {} or later. This is {THIS}.", self.at, self.cell))
    }
}

/// Whether the app in this folder is for a newer Cell.
pub fn is_ahead(dir: &Path) -> bool {
    fs::read_to_string(dir.join(FILE)).is_ok_and(|text| Needs::of(&text, THIS).is_some())
}

impl Core {
    /// The newest version after `had` that this Cell can run, and a newer one that it can't. This gets one file of each
    /// that it looks at. Another fault in there is for whoever gets that version to say.
    pub fn newest_for_this(&self, url: &str, refs: &Refs, follows: &Follows, had: Option<&At>, folder: Option<&str>, cancel: &Cancel) -> Answer<(Option<At>, Option<Waits>)> {
        let file = folder.filter(|f| !f.is_empty()).map_or_else(|| FILE.to_owned(), |f| format!("{f}/{FILE}"));
        let mut waits = None;
        for at in refs.newer(follows, had)?.into_iter().take(MOST) {
            let room = self.clones.room();
            let got = git::one_file(url, &at, &room, &file, BIGGEST, FILE, cancel);
            let _ = remove(&room);
            match got?.ok().and_then(|text| Needs::of(&text, THIS)) {
                Some(needs) => drop(waits.get_or_insert_with(|| Waits { at: at.label(), cell: needs.cell.to_string() })),
                None => return Ok((Some(at), waits)),
            }
        }
        Ok((None, waits))
    }
}

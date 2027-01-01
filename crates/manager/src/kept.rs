//! The program's file was called manager before, and macOS names a folder of web storage after it.

use std::fs;
use std::path::Path;

/// Brings over what apps kept under the old name.
/// All that apps keep there, such as localStorage, moves in one step. `kept` is the Library's WebKit
/// folder. What Cell has is never replaced.
pub fn bring_over_web_storage(kept: &Path) {
    let (old, new) = (kept.join("manager"), kept.join(env!("CARGO_BIN_NAME")));
    if old.is_dir() && !new.exists() && let Err(e) = fs::rename(&old, &new) {
        // The apps' own data is elsewhere, so they can still open.
        eprintln!("can't bring over {}: {e}", old.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_storage_comes_over_once() {
        let root = std::env::temp_dir().join(format!("wdt-moved-web-{}", std::process::id()));
        let write = |file: &str, text: &str| {
            let file = root.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        };
        bring_over_web_storage(&root);
        assert!(!root.exists(), "with nothing to bring over, nothing is made");
        write("manager/WebsiteDataStore/a/kept", "1");
        bring_over_web_storage(&root);
        write("manager/WebsiteDataStore/a/kept", "2");
        bring_over_web_storage(&root);
        assert_eq!(fs::read_to_string(root.join("Cell/WebsiteDataStore/a/kept")).unwrap(), "1");
        fs::remove_dir_all(&root).unwrap();
    }
}

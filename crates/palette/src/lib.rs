//! Palette, the UI library that Cell's own pages are made with: every file that a page loads, as npm
//! installed it. Its version is in package.json, and nothing of it is copied into this repo.

/// A page's files: their names, as the page asks for them, and what is in them.
pub type Files = &'static [(&'static str, &'static [u8])];

/// The library under `palette/`, with its letters and its licences.
pub const FILES: Files = include!(concat!(env!("OUT_DIR"), "/files.rs"));

#[cfg(test)]
mod tests {
    #[test]
    fn what_a_page_loads_is_here() {
        for name in ["palette.css", "palette.js", "fonts.css", "fonts/Geist.woff2", "licenses/geist.txt"] {
            assert!(super::FILES.iter().any(|(n, bytes)| n.strip_prefix("palette/") == Some(name) && !bytes.is_empty()), "{name}");
        }
    }
}

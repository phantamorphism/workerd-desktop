//! Finds Palette where npm put it, and lists its files for the program to hold.

use std::fs;
use std::path::{Path, PathBuf};

/// What a page loads, and what has to come along with it.
const KINDS: [&str; 3] = ["css", "js", "woff2"];

fn main() {
    let here = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    // As Node looks for it: when npm installs this repo itself, the packages are in a folder above.
    let found = here.ancestors().map(|d| d.join("node_modules/@phantamorphism/palette")).find(|d| d.join("dist/palette.css").exists());
    // npm writes this each time. The files themselves say they're from 1985.
    let installed = found.as_ref().and_then(|d| d.ancestors().nth(2)).map_or(here.join("../../node_modules"), Path::to_owned);
    println!("cargo::rerun-if-changed={}", installed.join(".package-lock.json").display());
    let Some(dist) = found.map(|d| d.join("dist")) else {
        println!("cargo::error=Palette, the UI library, isn't installed. Run `npm ci` in {} first.", here.join("../..").canonicalize().unwrap().display());
        return;
    };
    let mut files = Vec::new();
    list(&dist, &mut files);
    files.sort();
    let lines: String = files.iter().map(|f| format!("(\"palette/{}\", include_bytes!({f:?})),\n", f.strip_prefix(&dist).unwrap().to_str().unwrap())).collect();
    fs::write(PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("files.rs"), format!("&[\n{lines}]")).unwrap();
}

fn list(dir: &Path, files: &mut Vec<PathBuf>) {
    println!("cargo::rerun-if-changed={}", dir.display());
    for path in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        let wanted = path.extension().is_some_and(|e| KINDS.iter().any(|k| e == *k)) || dir.ends_with("licenses");
        if path.is_dir() && !path.ends_with("examples") {
            list(&path, files);
        } else if wanted {
            files.push(path);
        }
    }
}

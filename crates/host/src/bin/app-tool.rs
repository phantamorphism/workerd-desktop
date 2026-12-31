//! What the scripts in `scripts/` need from the library. Usage:
//!   app-tool package <app folder> <out> <esbuild>
//!   app-tool cloudflare <app folder> <out> <esbuild>

use std::path::Path;

use workerd_host::{cloudflare, package};

fn run(args: &[String]) -> Result<String, String> {
    let [command, dir, out, esbuild] = args else {
        return Err("usage: app-tool package|cloudflare <app folder> <out> <esbuild>".into());
    };
    let (dir, out, esbuild) = (Path::new(dir), Path::new(out), Path::new(esbuild));
    let dir = dir.canonicalize().map_err(|e| format!("{}: {e}", dir.display()))?;
    let made = match command.as_str() {
        "package" => serde_json::to_string(&package::write(&dir, out, esbuild)?),
        "cloudflare" => serde_json::to_string(&cloudflare::write(&dir, out, esbuild)?),
        _ => return Err(format!("there is no command {command}")),
    };
    made.map_err(|e| e.to_string())
}

fn main() {
    match run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(made) => println!("{made}"),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}

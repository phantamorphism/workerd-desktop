//! Turns an app into what workerd runs: bundled workers and a workerd config.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::config::{Access, App, Binding, Network};

/// Where the environment carries a secret to workerd.
pub fn secret_variable(name: &str) -> String {
    format!("SECRET_{name}")
}

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_ascii_control() => write!(out, "\\x{:02x}", c as u32).unwrap(),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn list(items: impl IntoIterator<Item = String>) -> String {
    format!("[{}]", items.into_iter().collect::<Vec<_>>().join(", "))
}

/// Bundles one worker with esbuild: TypeScript, npm packages, and text files as strings. Gives back
/// the names that it exports.
fn bundle(esbuild: &Path, dir: &Path, main: &str, out: &Path) -> Result<Vec<String>, String> {
    let entry = dir.join(main);
    if !entry.is_file() {
        return Err(format!("{main}: there is no such file in {}", dir.display()));
    }
    let meta = out.with_extension("json");
    let run = Command::new(esbuild)
        .arg(&entry)
        .args(["--bundle", "--format=esm", "--target=esnext", "--platform=neutral", "--log-level=warning", "--color=false"])
        .args(["--conditions=workerd,worker,browser", "--main-fields=module,main"])
        .args(["--external:cloudflare:*", "--external:node:*"])
        .args(["html", "txt", "css", "md", "sql", "svg"].map(|ext| format!("--loader:.{ext}=text")))
        .arg(format!("--outfile={}", out.display()))
        .arg(format!("--metafile={}", meta.display()))
        .current_dir(dir)
        .output()
        .map_err(|e| format!("esbuild: {e}"))?;
    if !run.status.success() {
        return Err(String::from_utf8_lossy(&run.stderr).trim().to_owned());
    }
    let read = || -> Option<Vec<String>> {
        let meta: Value = serde_json::from_slice(&fs::read(&meta).ok()?).ok()?;
        let output = meta["outputs"].as_object()?.values().next()?;
        Some(output["exports"].as_array()?.iter().filter_map(|e| e.as_str().map(str::to_owned)).collect())
    };
    let exports = read().ok_or("esbuild didn't say what it made")?;
    let _ = fs::remove_file(&meta);
    Ok(exports)
}

/// Writes the workers and the workerd config into `out`, and returns the config's path.
pub fn build(app: &App, dir: &Path, out: &Path, esbuild: &Path) -> Result<PathBuf, String> {
    let io = |e: std::io::Error| format!("{}: {e}", out.display());
    fs::create_dir_all(out).map_err(io)?;
    for (name, w) in &app.workers {
        let exports = bundle(esbuild, dir, &w.main, &out.join(format!("{name}.js")))?;
        if let Some(class) = w.objects.keys().find(|class| !exports.contains(class)) {
            return Err(format!("{}, workers.{name}.objects.{class}: {} doesn't export this class", crate::config::FILE, w.main));
        }
    }
    fs::write(out.join(".gate.js"), include_str!("gate.js")).map_err(io)?;
    fs::write(out.join(".windows.js"), include_str!("../../../packages/sdk/windows.desktop.js")).map_err(io)?;
    let file = out.join("workerd.capnp");
    fs::write(&file, config(app)).map_err(io)?;
    Ok(file)
}

fn binding(app: &App, worker: &str, name: &str, b: &Binding) -> String {
    let value = match b {
        Binding::Object(target) => {
            let (owner, class) = app.object(worker, target).expect("checked");
            format!("durableObjectNamespace = (className = {}, serviceName = {})", quote(class), quote(&format!("worker/{owner}")))
        }
        Binding::Worker(target) => format!("service = {}", quote(&format!("worker/{target}"))),
        Binding::Service(target) => format!("service = {}", quote(&format!("service/{target}"))),
        Binding::Windows(_) => "service = (name = \"host/windows\", entrypoint = \"Windows\")".into(),
        Binding::Secret(target) => format!("fromEnvironment = {}", quote(&secret_variable(target))),
        Binding::Value(Value::String(s)) => format!("text = {}", quote(s)),
        Binding::Value(v) => format!("json = {}", quote(&v.to_string())),
    };
    format!("(name = {}, {value})", quote(name))
}

/// The workerd config. Addresses and folders are left out: they are given when workerd starts.
fn config(app: &App) -> String {
    let date = quote(&app.compatibility_date);
    let mut s = String::from("# Made from app.json. Changes here are lost.\nusing Workerd = import \"/workerd/workerd.capnp\";\n\n");
    s += "const config :Workerd.Config = (\n  services = [\n";
    for (name, w) in &app.workers {
        writeln!(s, "    (name = {}, worker = (", quote(&format!("worker/{name}"))).unwrap();
        writeln!(s, "      modules = [(name = {0}, esModule = embed {0})],", quote(&format!("{name}.js"))).unwrap();
        writeln!(s, "      compatibilityDate = {date},").unwrap();
        writeln!(s, "      compatibilityFlags = {},", list(w.compatibility_flags.iter().map(|f| quote(f)))).unwrap();
        writeln!(s, "      bindings = [").unwrap();
        for (key, b) in &w.bindings {
            writeln!(s, "        {},", binding(app, name, key, b)).unwrap();
        }
        writeln!(s, "      ],").unwrap();
        if !w.objects.is_empty() {
            let spaces = w.objects.keys().map(|class| {
                format!("(className = {}, uniqueKey = {}, enableSql = true)", quote(class), quote(&app.storage_key(name, class)))
            });
            writeln!(s, "      durableObjectNamespaces = {},", list(spaces)).unwrap();
            writeln!(s, "      durableObjectStorage = (localDisk = \"objects\"),").unwrap();
        }
        let network = match w.network {
            Network::Public => "internet",
            Network::All => "network/all",
            Network::None => "network/none",
        };
        writeln!(s, "      globalOutbound = \"{network}\",").unwrap();
        s += "    )),\n";
    }
    let entry = quote(&format!("worker/{}", app.entry()));
    if app.access == Access::Windows {
        writeln!(
            s,
            "    (name = \"gate\", worker = (\n      modules = [(name = \"gate.js\", esModule = embed \".gate.js\")],\n      \
             compatibilityDate = \"2026-12-01\",\n      bindings = [(name = \"TOKEN\", fromEnvironment = \"HOST_TOKEN\"), \
             (name = \"APP\", service = {entry})],\n    )),"
        )
        .unwrap();
    }
    if app.uses_windows() {
        s += "    (name = \"host/windows\", worker = (\n      modules = [(name = \"windows.js\", esModule = embed \".windows.js\")],\n      \
              compatibilityDate = \"2026-12-01\",\n      bindings = [(name = \"HOST\", service = \"host\")],\n    )),\n    \
              (name = \"host\", external = (http = ())),\n";
    }
    for name in app.services.keys() {
        writeln!(s, "    (name = {}, external = (http = ())),", quote(&format!("service/{name}"))).unwrap();
    }
    s += "    (name = \"network/all\", network = (allow = [\"public\", \"private\"], tlsOptions = (trustBrowserCas = true))),\n";
    s += "    (name = \"network/none\", network = (allow = [])),\n";
    if app.workers.values().any(|w| !w.objects.is_empty()) {
        s += "    (name = \"objects\", disk = (writable = true)),\n";
    }
    let front = if app.access == Access::Windows { "\"gate\"" } else { &entry };
    write!(s, "  ],\n  sockets = [(name = \"main\", http = (), service = {front})],\n);\n").unwrap();
    s
}

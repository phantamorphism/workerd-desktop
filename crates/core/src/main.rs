//! Cell without a window. The `cell` command and the desktop window start this. Usage:
//!   cell-core serve [app folder]...   the core, until Ctrl-C
//!   cell-core start [app folder]...   the same in the background, until `stop`
//!   cell-core open [app folder]       shows an app in the core that runs, or serves it
//!   cell-core run <app folder>        one app by itself, with no core
//!   cell-core serve-login             the core with no port, as the system starts it when its user logs in
//!   cell-core status | stop
//!   cell-core check                   says whether this build can start with that data, and changes nothing
//!
//! The environment has the rest: CELL_DATA, CELL_PORT, CELL_LISTEN, CELL_NAME, CELL_TOKEN, CELL_SECRETS.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;

use cell_core::client::Client;
use cell_core::{Answer, Hello, data_folder, serve};
use serde_json::{Value, json};

fn many(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn open_all(core: &Client, apps: &[PathBuf]) -> Answer<()> {
    apps.iter().try_for_each(|dir| core.ask::<Value>("open", json!({ "dir": dir })).map(drop))
}

fn start(apps: &[PathBuf]) -> Answer<()> {
    let core = Client::find_or_start(&data_folder()?, &std::env::current_exe().map_err(|e| e.to_string())?, |_| false)?;
    core.ask::<Value>("keep", json!({}))?;
    let port = std::env::var("CELL_PORT").ok().and_then(|p| p.parse::<u16>().ok());
    let address: String = core.ask("listen", json!({ "port": port, "to": std::env::var("CELL_LISTEN").ok().filter(|a| !a.is_empty()) }))?;
    println!("Cell runs in the background. In a browser: {address}\n`cell status` says what runs, and `cell stop` stops all of it.");
    open_all(&core, apps)
}

fn open(apps: Vec<PathBuf>) -> Answer<()> {
    let Some(core) = Client::find(&data_folder()?) else { return serve::serve(apps, false) };
    open_all(&core, &apps)?;
    status()
}

fn status() -> Answer<()> {
    let data = data_folder()?;
    let Some(core) = Client::find(&data) else {
        println!("Cell isn't running, with the data in {}.", data.display());
        return Ok(());
    };
    let hello: Hello = core.ask("hello", json!({}))?;
    let memory: HashMap<String, u64> = core.ask("memory", json!({}))?;
    let window = if hello.window { "with its window open" } else { "with no window" };
    let name = hello.name.map_or(String::new(), |n| format!(" \"{n}\""));
    println!("Cell{name} runs {window}, as process {}.", hello.pid);
    println!("  Data: {}", hello.data.display());
    match hello.address {
        Some(address) => println!("  In a browser: {address}"),
        None => println!("  In a browser: not now. `cell start` opens a port for one."),
    }
    println!("  {}{}", many(hello.running.len(), "app"), if hello.running.is_empty() { " running" } else { " running:" });
    for (id, name) in hello.running {
        println!("    {name} ({id}){}", memory.get(&id).map_or(String::new(), |b| format!(", {} MB", b / 1024 / 1024)));
    }
    Ok(())
}

fn stop() -> Answer<()> {
    let data = data_folder()?;
    let Some(core) = Client::find(&data) else {
        println!("Cell isn't running, with the data in {}.", data.display());
        return Ok(());
    };
    let hello: Hello = core.ask("hello", json!({}))?;
    core.ask::<Value>("quit", json!({}))?;
    println!("Cell has stopped{}.", if hello.running.is_empty() { String::new() } else { format!(", and {} with it", many(hello.running.len(), "app")) });
    Ok(())
}

fn main() -> ExitCode {
    cell_host::init();
    let mut args = std::env::args_os().skip(1);
    let command = args.next().unwrap_or_default();
    let apps: Vec<PathBuf> = args.map(|a| std::path::absolute(&a).unwrap_or_else(|_| a.into())).collect();
    let serves = ["serve", "serve-apart", "serve-login", "open", "run"].iter().any(|c| command == *c);
    if serves {
        serve::hold_signals();
    }
    let done = match (command.to_str().unwrap_or(""), &apps[..]) {
        ("serve", _) => serve::serve(apps, false),
        ("serve-apart", _) => serve::serve(apps, true),
        ("serve-login", []) => serve::serve_login(),
        ("open", _) => open(apps),
        ("run", [app]) => serve::run(app),
        ("start", _) => start(&apps),
        ("status", []) => status(),
        ("stop", []) => stop(),
        // What an update leaves the last steps to.
        ("switch", [new]) => data_folder().and_then(|data| cell_core::update::switch(&data, new)),
        ("check", []) => data_folder().and_then(|data| cell_core::check(&data)),
        _ => Err("usage: cell-core serve|start|open [app folder], run <app folder>, status, stop, or check".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

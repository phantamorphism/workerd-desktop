//! Cell without a window. The `cell` command and the desktop window start this. Usage:
//!   cell-core serve [app folder]...   the core, until Ctrl-C
//!   cell-core start [app folder]...   the same in the background, until `stop`
//!   cell-core open [app folder]       shows an app in the core that runs, or serves it
//!   cell-core run <app folder>        one app by itself, with no core
//!   cell-core serve-login             the core with no port, as the system starts it when its user logs in
//!   cell-core status | stop
//!   cell-core check                   says whether this build can start with that data, and changes nothing
//!   cell-core backup [app] [--to <folder>|off] [--every <hours>] [--days <number>]
//!   cell-core copies <app>            the copies of an app's data
//!   cell-core restore <app> <copy>    puts its data back to how it was then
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

/// The core that runs, or one that's started for this and ends by itself.
fn core() -> Answer<Client> {
    let data = data_folder()?;
    // One of another build does as well, and keeps its apps going.
    Client::find(&data).map_or_else(|| Client::find_or_start(&data, &std::env::current_exe().map_err(|e| e.to_string())?, |_| false), Ok)
}

/// The app that someone means: its id, its name or its folder.
fn find(core: &Client, named: &str) -> Answer<(String, String)> {
    let all: Vec<Value> = core.ask("apps", json!({}))?;
    let dir = std::fs::canonicalize(named).ok();
    let is = |a: &Value, key: &str| a[key].as_str().is_some_and(|v| v.eq_ignore_ascii_case(named));
    let app = all.iter().find(|a| is(a, "id")).or_else(|| all.iter().find(|a| is(a, "name"))).or_else(|| all.iter().find(|a| dir.as_ref().is_some_and(|d| a["dir"] == json!(d))));
    let app = app.ok_or_else(|| format!("{named} isn't in Cell's list. It has: {}", all.iter().filter_map(|a| a["id"].as_str()).collect::<Vec<_>>().join(", ")))?;
    Ok((app["id"].as_str().unwrap_or_default().to_owned(), app["name"].as_str().unwrap_or_default().to_owned()))
}

fn size(bytes: &Value) -> String {
    let (mut n, mut unit) = (bytes.as_f64().unwrap_or(0.0), "bytes");
    for next in ["KB", "MB", "GB", "TB"] {
        if n < 1000.0 {
            break;
        }
        (n, unit) = (n / 1000.0, next);
    }
    if unit == "bytes" || n >= 100.0 { format!("{n:.0} {unit}") } else { format!("{n:.1} {unit}") }
}

/// A time in milliseconds since 1970, on this computer's clock.
fn local(ms: &Value) -> String {
    let seconds = ms.as_i64().unwrap_or(0) / 1000;
    // SAFETY: both structs live here, and localtime_r fills the second.
    let t = unsafe {
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&raw const seconds, &raw mut t);
        t
    };
    format!("{:04}-{:02}-{:02} {:02}:{:02}", t.tm_year + 1900, t.tm_mon + 1, t.tm_mday, t.tm_hour, t.tm_min)
}

/// What came of one app's copy, in a line.
fn told(name: &str, made: &Value) -> String {
    let copy = &made["copy"];
    if copy.is_null() {
        return format!("{name}: no data yet");
    }
    let damaged = match copy["damaged"].as_u64() {
        None | Some(0) => String::new(),
        Some(n) => format!(". {} in it {} damaged already", many(n as usize, "database"), if n == 1 { "was" } else { "were" }),
    };
    let what = if made["same"] == true { "nothing new since" } else { "copied as" };
    let left_out: Vec<_> = made["leftOut"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|l| format!("\n  Left out: {l}")).collect();
    format!("{name}: {what} {} ({}, {}){damaged}{left_out}", copy["check"].as_str().unwrap_or(""), local(&copy["made"]), size(&copy["bytes"]), left_out = left_out.concat())
}

fn backup(args: &[String]) -> Answer<()> {
    let (mut app, mut set) = (None, Vec::new());
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--to" | "--every" | "--days" => set.push((arg.as_str(), args.next().ok_or_else(|| format!("{arg}: what to?"))?)),
            _ if app.is_none() => app = Some(arg),
            _ => return Err("name one app, or none for all of them".into()),
        }
    }
    let core = core()?;
    if !set.is_empty() {
        let mut now: Value = core.ask("backup_settings", json!({}))?;
        for (what, value) in set {
            let number = |most: f64| value.parse::<f64>().ok().filter(|n| *n > 0.0 && *n <= most).ok_or_else(|| format!("{what}: give a number up to {most}"));
            match what {
                "--to" if value == "off" => drop(now.as_object_mut().and_then(|n| n.remove("to"))),
                "--to" => now["to"] = json!({ "folder": std::path::absolute(value).map_err(|e| format!("{value}: {e}"))? }),
                "--every" => now["every"] = json!((number(168.0)? * 60.0).round() as u32),
                _ => now["days"] = json!(number(3650.0)?.round() as u32),
            }
        }
        core.ask::<Value>("set_backup", json!({ "backup": now }))?;
    }
    let now: Value = core.ask("backup_settings", json!({}))?;
    let Some(to) = now["to"]["folder"].as_str() else {
        println!("Backups are off. `cell backup --to <folder>` starts them.");
        return Ok(());
    };
    println!("Backups go to {to}, every {} if something changed, and are kept for {}.", every(&now["every"]), many(now["days"].as_u64().unwrap_or(0) as usize, "day"));
    if let Some(app) = app {
        let (id, name) = find(&core, app)?;
        println!("{}", told(&name, &core.ask("back_up", json!({ "id": id }))?));
        return Ok(());
    }
    let all: HashMap<String, Answer<Value>> = core.ask("back_up_all", json!({ "why": "asked" }))?;
    let mut failed = 0;
    for (id, made) in all {
        match made {
            Ok(made) => println!("{}", told(&id, &made)),
            Err(e) => {
                failed += 1;
                eprintln!("{id}: {e}");
            }
        }
    }
    if failed > 0 { Err(format!("{} couldn't be copied", many(failed, "app"))) } else { Ok(()) }
}

fn every(minutes: &Value) -> String {
    match minutes.as_u64().unwrap_or(0) {
        60 => "hour".into(),
        n if n % 1440 == 0 => many((n / 1440) as usize, "day"),
        n if n % 60 == 0 => many((n / 60) as usize, "hour"),
        n => many(n as usize, "minute"),
    }
}

fn copies(app: &str) -> Answer<()> {
    let core = core()?;
    let (id, name) = find(&core, app)?;
    let shown: Value = core.ask("backups", json!({ "id": id }))?;
    if let Some(e) = shown["failed"].as_str() {
        println!("The last try, at {}, failed: {e}", local(&shown["tried"]));
    }
    let all = shown["copies"].as_array().cloned().unwrap_or_default();
    println!("{name} has {}{}", many(all.len(), "backup"), if all.is_empty() { "." } else { ", the newest first:" });
    for copy in all {
        let why = match copy["why"].as_str() {
            Some("restore") => ", from before another one was put back",
            Some("update") => ", from before an update",
            _ => "",
        };
        let by = if copy["own"] == true { String::new() } else { format!(", by {}", copy["by"].as_str().unwrap_or("")) };
        let damaged = if copy["damaged"] == 0 { "" } else { ", with damage" };
        println!("  {}  {}  {}{why}{by}{damaged}", copy["check"].as_str().unwrap_or(""), local(&copy["made"]), size(&copy["bytes"]));
    }
    Ok(())
}

fn restore(app: &str, check: &str) -> Answer<()> {
    let core = core()?;
    let (id, name) = find(&core, app)?;
    let shown: Value = core.ask("backups", json!({ "id": id }))?;
    let all = shown["copies"].as_array().cloned().unwrap_or_default();
    let fits: Vec<_> = all.iter().filter(|c| check.len() >= 4 && c["check"].as_str().is_some_and(|c| c.starts_with(check))).collect();
    let [copy] = fits[..] else {
        return Err(format!("{check} isn't one of {name}'s backups. `cell copies {id}` lists them"));
    };
    let done: Value = core.ask("restore", json!({ "id": id, "by": copy["by"], "check": copy["check"] }))?;
    println!("{name} has its data from {} again.", local(&copy["made"]));
    if let Some(before) = done["before"]["check"].as_str() {
        println!("What it had until now is a backup too: {before}");
    }
    if let Some(why) = done["aside"][0].as_str() {
        println!("What it had until now is in {}, and becomes a backup the next time. Now that failed: {why}", done["aside"][1].as_str().unwrap_or(""));
    }
    let secrets: Vec<_> = done["secrets"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !secrets.is_empty() {
        println!("It needs these secrets, which backups don't have: {}", secrets.join(", "));
    }
    match done["stopped"].as_str() {
        Some(e) => Err(format!("but it doesn't start: {e}")),
        None => Ok(()),
    }
}

fn main() -> ExitCode {
    cell_host::init();
    let mut args = std::env::args_os().skip(1);
    let command = args.next().unwrap_or_default();
    let args: Vec<_> = args.collect();
    let words: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    let apps: Vec<PathBuf> = args.into_iter().map(|a| std::path::absolute(&a).unwrap_or_else(|_| a.into())).collect();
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
        ("backup", _) => backup(&words),
        ("copies", [_]) => copies(&words[0]),
        ("restore", [_, _]) => restore(&words[0], &words[1]),
        _ => Err("usage: cell-core serve|start|open [app folder], run <app folder>, status, stop, check, backup, copies <app>, or restore <app> <copy>".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

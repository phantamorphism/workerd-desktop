//! Cell without a window. The `cell` command and the desktop window start this. Usage:
//!   cell-core serve [app folder]...   the core, until Ctrl-C
//!   cell-core start [app folder]...   the same in the background, until `stop`
//!   cell-core open [app folder]       shows an app in the core that runs, or serves it
//!   cell-core run <app folder>        one app by itself, with no core
//!   cell-core serve-login             the core with no port, as the system starts it when its user logs in
//!   cell-core install <address> [--yes]   adds an app from a Git repository, and runs it
//!   cell-core update [app] [--yes]        new versions of the apps that came from Git
//!   cell-core get <app or folder> [--yes] [--scripts]   the programs and packages that an app needs on this computer, and with the
//!                                         last also what packages run when they're installed
//!   cell-core secret <app> [name] [--delete]   the secrets an app asks for, or the value of one, from the terminal or stdin
//!   cell-core set <app> [name] [value | --default]   what an app lets you fill in that isn't secret, or a value for one
//!   cell-core restart <app>           the app and the extensions of it that run, with the code they have now
//!   cell-core status | stop
//!   ... --now                         with stop, restart, update and restore: an app that's in the middle of something isn't waited for
//!   cell-core check                   says whether this build can start with that data, and changes nothing
//!   cell-core backup [app] [--to <folder>|<bucket>|off] [--endpoint <address>] [--region <name>] [--every <hours>] [--days <number>]
//!   cell-core copies <app>            the copies of an app's data
//!   cell-core restore <app> <copy>    puts its data back to how it was then
//!   cell-core data <app> [class --delete] [--yes]   what an app stores, or deletes what one of its classes does
//!   cell-core tunnel [tailscale | cloudflare <tunnel>]   what brings calls from the internet
//!   cell-core share [app [port or name]]                 puts an app on the internet, or says which ones are
//!   cell-core unshare <app>
//!   cell-core pass <app> [who [days]]                    makes a pass, or lists them
//!   cell-core end-pass <app> <who>
//!   cell-core connect [service]         links an account, such as the one at GitHub, or lists them and the apps that ask
//!   cell-core disconnect <service>
//!   cell-core allow <app> <service> [--no]   lets an app use it, or not any more
//!
//! The environment has the rest: CELL_DATA, CELL_PORT, CELL_LISTEN, CELL_NAME, CELL_TOKEN, CELL_SECRETS.

mod connect;
mod secret;

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use cell_core::client::Client;
use cell_core::patience::during;
use cell_core::programs::Heard;
use cell_core::{Answer, Hello, already, data_folder, programs, serve};
use cell_host::App;
use cell_host::config::Sort;
use cell_host::programs::Step;
use cell_host::tend::Cancel;
use serde::Deserialize;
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

/// Says in the terminal what someone hears who waits, and how far a download is at each tenth of it.
#[derive(Default)]
struct Far(u64);

impl Far {
    fn hear(&mut self, heard: Heard) {
        match heard {
            Heard::Line(line) => {
                self.0 = 0;
                eprintln!("  {}", plain(line));
            }
            Heard::Part { done, total } => {
                let tenth = done * 10 / total.max(1);
                if tenth > self.0 {
                    self.0 = tenth;
                    eprintln!("  {} of {}", cell_host::programs::size(done), cell_host::programs::size(total));
                }
            }
        }
    }
}

/// The core, and a name for what it does for this command. What it prints on the way shows here, and Ctrl-C
/// cancels it there too.
fn with_job() -> Answer<(Client, String)> {
    let core = Client::find_or_start(&data_folder()?, &std::env::current_exe().map_err(|e| e.to_string())?, |_| false)?;
    let job = cell_host::random_hex()?;
    let (happens, mine) = (core.watch()?, job.clone());
    std::thread::spawn(move || {
        let mut far = Far::default();
        for event in happens.filter(|e| e.event == "git" && e.payload["job"] == mine.as_str()) {
            match (event.payload["line"].as_str(), event.payload["done"].as_u64(), event.payload["total"].as_u64()) {
                (Some(line), ..) => far.hear(Heard::Line(line)),
                (_, Some(done), Some(total)) => far.hear(Heard::Part { done, total }),
                _ => {}
            }
        }
    });
    let (to, mine) = (core.clone(), job.clone());
    serve::on_signal(|| Ok(()), || {}, move || {
        let _ = to.ask::<Value>("git_drop", json!({ "job": mine }));
        std::process::exit(130);
    });
    Ok((core, job))
}

/// Asks in the terminal. Where nobody can answer, `yes` has to come with the command.
fn agrees(question: &str, yes: bool) -> Answer<bool> {
    if yes {
        return Ok(true);
    }
    if !std::io::stdin().is_terminal() {
        return Err("Nobody can answer here. Add --yes to go ahead.".into());
    }
    eprint!("{question} [y/N] ");
    let _ = std::io::stderr().flush();
    let mut said = String::new();
    std::io::stdin().read_line(&mut said).map_err(|e| e.to_string())?;
    Ok(["y", "yes"].contains(&said.trim().to_lowercase().as_str()))
}

/// What gets the programs that an app needs, in words, if anything has to.
fn needed(dir: &Path, scripts: bool) -> Answer<(App, PathBuf, Vec<Step>)> {
    let dir = dir.canonicalize().map_err(|e| format!("{}: {e}", dir.display()))?;
    let app = App::load(&dir)?;
    programs::can(&app, &dir)?;
    let mut steps = cell_host::programs::steps(&app, &dir)?;
    if scripts {
        steps = steps.into_iter().map(Step::with_scripts).collect();
    }
    if !steps.is_empty() {
        say_all(&format!("{}, from {}:", plain(&app.name), dir.display()), &steps.iter().map(programs::words).collect::<Vec<_>>());
        if steps.iter().any(|s| matches!(s, Step::Run { .. })) {
            println!("A command like that can do anything that you can.");
        }
        if steps.iter().any(|s| matches!(s, Step::Packages { scripts, run_scripts: false, .. } if !scripts.is_empty())) {
            println!("Most packages work without their scripts. `cell get '{}' --scripts` runs them too.", dir.display());
        }
    }
    Ok((app, dir, steps))
}

/// Gets the programs that an app needs. This needs no core, so it also works while an image for a container is made.
fn get(named: &str, yes: bool, scripts: bool) -> Answer<()> {
    let listed = || cell_core::listed(&data_folder()?).map(|all| all.into_iter().find(|(id, name, _)| id == named || name.eq_ignore_ascii_case(named)).map(|(_, _, dir)| dir));
    let dir = match PathBuf::from(named) {
        folder if folder.join("app.json").is_file() => folder,
        _ => listed()?.ok_or_else(|| format!("{named} isn't in the list, and it's no folder with an app"))?,
    };
    let (app, dir, steps) = needed(&dir, scripts)?;
    if steps.is_empty() {
        println!("{} has all that it needs here.", plain(&app.name));
        return Ok(());
    }
    if !agrees("Get it?", yes)? {
        return Ok(());
    }
    let cancel = Arc::new(Cancel::default());
    let signal = cancel.clone();
    serve::on_signal(|| Ok(()), || {}, move || signal.cancel());
    let far = RefCell::new(Far::default());
    programs::get(&app, &dir, &steps, &cancel, &|heard| far.borrow_mut().hear(heard))?;
    println!("{} has all that it needs now.", plain(&app.name));
    Ok(())
}

/// The same for apps that are about to start. Without an answer they start anyway, and say themselves what's missing.
fn get_first(apps: &[PathBuf], yes: bool) {
    for dir in apps {
        let Ok((_, dir, steps)) = needed(dir, false) else { continue };
        if steps.is_empty() {
            continue;
        }
        match agrees("Get it?", yes) {
            // In a process of its own, so that Ctrl-C is for it alone.
            Ok(true) => drop(std::env::current_exe().and_then(|me| std::process::Command::new(me).arg("get").arg(dir).arg("--yes").status())),
            Ok(false) => {}
            Err(e) => eprintln!("{e}"),
        }
    }
}

/// Text from a repository. In a terminal it could otherwise wipe out what stands above it.
use cell_core::plain;

fn say_all(title: &str, lines: &[String]) {
    if !lines.is_empty() {
        println!("{title}");
        lines.iter().for_each(|line| println!("  - {}", plain(line)));
    }
}

#[derive(Deserialize)]
struct Offer {
    id: String,
    name: String,
    folder: String,
    reach: Vec<String>,
    secrets: Vec<String>,
    data: bool,
    with: Vec<Offer>,
}

fn install(address: &str, yes: bool) -> Answer<()> {
    #[derive(Deserialize)]
    struct Got {
        address: String,
        at: String,
        apps: Vec<Offer>,
        broken: Vec<String>,
        waits: Option<String>,
    }
    // A folder is named from here, and the core is somewhere else.
    let address = if address.starts_with('.') {
        let (path, rest) = address.split_once('#').map_or((address, None), |(path, rest)| (path, Some(rest)));
        let path = PathBuf::from(path).canonicalize().map_err(|e| format!("{path}: {e}"))?;
        format!("{}{}", path.display(), rest.map_or(String::new(), |r| format!("#{r}")))
    } else {
        address.to_owned()
    };
    let (core, job) = with_job()?;
    let drop_it = || core.ask::<Value>("git_drop", json!({ "job": job })).map(drop);
    let got: Got = core.ask("git_look", json!({ "job": job, "address": address }))?;
    say_all("These can't be read:", &got.broken);
    let app = if got.apps.len() == 1 { got.apps.first() } else { got.apps.iter().find(|a| a.folder.is_empty()) };
    let Some(app) = app else {
        drop_it()?;
        let at = address.split('#').next().unwrap_or_default();
        let named = address.split_once('#').map_or("", |(_, r)| r.split(':').next().unwrap_or(""));
        let all: Vec<_> = got.apps.iter().map(|a| format!("  {}: cell install '{at}#{named}:{}'", plain(&a.name), plain(&a.folder))).collect();
        return Err(format!("There are {} there. Say which one:\n{}", many(got.apps.len(), "app"), all.join("\n")));
    };
    let here: Vec<Value> = core.ask("apps", json!({}))?;
    if let Some(same) = here.iter().find(|a| a["id"] == app.id.as_str()) {
        drop_it()?;
        return Err(already(same["name"].as_str().unwrap_or(&app.name), same["dir"].as_str().unwrap_or_default(), same["git"]["address"].as_str()));
    }
    println!("{} {}, from {}", plain(&app.name), got.at, got.address);
    got.waits.iter().for_each(|waits| println!("{waits}"));
    say_all("What it does and can reach:", &app.reach);
    let nothing = ["Nothing outside the app".to_owned()];
    let had = |o: &Offer| {
        if o.data {
            println!("An app with the same id, {}, left data here. This one gets it, and the secrets saved for it.", o.id);
        }
    };
    had(app);
    // Those that are here already stay as they are.
    let with: Vec<_> = app.with.iter().filter(|w| !here.iter().any(|a| a["id"] == w.id.as_str())).collect();
    for w in &with {
        say_all(&format!("It comes with {}, which does and can reach:", plain(&w.name)), if w.reach.is_empty() { &nothing } else { &w.reach });
        had(w);
    }
    if !agrees(if with.is_empty() { "Install it?" } else { "Install it, with what it comes with?" }, yes).inspect_err(|_| drop(drop_it()))? {
        return drop_it();
    }
    let done: Value = core.ask("git_install", json!({ "job": job, "folder": app.folder, "agreed": true, "with": with.iter().map(|w| &w.folder).collect::<Vec<_>>() }))?;
    let id = done["id"].as_str().unwrap_or_default();
    for failed in done["failed"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        eprintln!("This one couldn't be installed. {failed}");
    }
    for other in done["with"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if let Err(e) = core.ask::<Value>("start", json!({ "id": other })) {
            eprintln!("{other} is installed, and didn't start. {e}");
        }
    }
    if !app.secrets.is_empty() {
        println!("{} is installed. It asks for secrets, so fill them in before you start it, in its settings in Cell.", app.name);
        return status();
    }
    let dir: Value = core.ask::<Vec<Value>>("apps", json!({}))?.into_iter().find(|a| a["id"] == id).map(|a| a["dir"].clone()).unwrap_or_default();
    core.ask::<Value>("open", json!({ "dir": dir })).map_err(|e| format!("{} is installed, and didn't start. {e}", app.name))?;
    println!("{} is installed, and runs.", app.name);
    status()
}

fn update(named: Option<&str>, yes: bool, hurry: bool) -> Answer<()> {
    #[derive(Deserialize)]
    struct Listed {
        id: String,
        name: String,
        at: Option<String>,
        newer: Option<String>,
        waits: Option<String>,
        large: bool,
        git: Option<Value>,
    }
    #[derive(Deserialize)]
    struct Change {
        from: String,
        to: String,
        grown: Vec<String>,
        lost: Vec<String>,
        deletes: Vec<String>,
        changed: Vec<String>,
    }
    let (core, job) = with_job()?;
    let apps = || core.ask::<Vec<Listed>>("apps", json!({}));
    let one = match named {
        Some(named) => Some(apps()?.into_iter().find(|a| a.id == named || a.name.eq_ignore_ascii_case(named)).ok_or_else(|| format!("{named} isn't in the list"))?),
        None => None,
    };
    if let Some(app) = one.as_ref().filter(|a| a.git.is_none()) {
        return Err(format!("{} didn't come from Git. It runs from its own folder, so what's there counts from its next start.", app.name));
    }
    core.ask::<Value>("git_check", json!({ "id": one.as_ref().map(|a| &a.id) }))?;
    let mut failed = false;
    for app in apps()?.into_iter().filter(|a| a.git.is_some() && one.as_ref().is_none_or(|o| o.id == a.id)) {
        let now = app.at.unwrap_or_default();
        if app.newer.is_none() {
            match app.git.as_ref().and_then(|g| g["problem"].as_str()) {
                Some(problem) => { failed = true; eprintln!("{} {now}: {problem}", app.name) }
                None => println!("{} {now} is the newest{}", app.name, app.waits.map_or(".".into(), |w| format!(" that runs here. {w}"))),
            }
            continue;
        }
        let result = (|| -> Answer<()> {
            let Some(change) = core.ask::<Option<Change>>("git_look_update", json!({ "job": job, "id": app.id }))? else { return Ok(()) };
            println!("{} {}, from {}{}", app.name, change.to, change.from, if app.large { ". It may need attention: its maker calls it a large step" } else { "" });
            say_all("New in what it does and can reach:", &change.grown);
            say_all("Kept by the old version, and not used by this one. It stays on the disk:", &change.lost);
            say_all("Deleted for good, once the new version has started:", &change.deletes);
            say_all("You changed these here, and the new version's take their place:", &change.changed);
            if !agrees("Update it?", yes).inspect_err(|_| drop(core.ask::<Value>("git_drop", json!({ "job": job }))))? {
                return core.ask::<Value>("git_drop", json!({ "job": job })).map(drop);
            }
            during(&core, hurry, true, || core.ask::<Value>("git_update", json!({ "job": job, "id": app.id, "agreed": true })))?;
            println!("{} is at {} now.{}", app.name, change.to, app.waits.as_ref().map_or(String::new(), |w| format!(" {w}")));
            Ok(())
        })();
        if let Err(e) = result {
            failed = true;
            eprintln!("{}: {e}", app.name);
        }
    }
    if failed { Err("Not all of it worked.".into()) } else { Ok(()) }
}

/// An app again with the code that's in its folder now, and the extensions of it that run.
fn restart(named: &str, now: bool) -> Answer<()> {
    let core = Client::find(&data_folder()?).ok_or("Cell isn't running. Start it with `cell` or `cell start`")?;
    let (id, name) = find(&core, named)?;
    let done: Value = during(&core, now, false, || core.ask("restart", json!({ "id": id })))?;
    let with: Vec<_> = done["with"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    println!("{name} runs with the code that's in its folder now{}.", if with.is_empty() { String::new() } else { format!(", and so do {}", with.join(", ")) });
    let failed: Vec<_> = done["failed"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if failed.is_empty() { Ok(()) } else { Err(failed.join("\n")) }
}

/// What an app lets someone fill in, and what it has now.
fn filled(app: &str) -> Answer<()> {
    let core = running()?;
    let (id, name) = find(&core, app)?;
    let all: Vec<Value> = core.ask("filled", json!({ "id": id }))?;
    if all.is_empty() {
        println!("{name} has no settings of its own.");
    }
    for s in &all {
        let show = |v: &Value| match v {
            Value::Bool(on) => if *on { "on" } else { "off" }.to_owned(),
            v => plain(v.as_str().map_or_else(|| v.to_string(), str::to_owned).as_str()),
        };
        let now = match (&s["filled"], &s["default"]) {
            (Value::Null, Value::Null) => "not set".into(),
            (Value::Null, own) => format!("{} (the app's own)", show(own)),
            (v, _) => show(v),
        };
        println!("{}: {now}\n    {}", plain(s["name"].as_str().unwrap_or_default()), plain(s["about"].as_str().unwrap_or_default()));
    }
    Ok(())
}

fn fill_in(app: &str, setting: &str, text: Option<&str>) -> Answer<()> {
    let core = running()?;
    let (id, name) = find(&core, app)?;
    let all: Vec<Value> = core.ask("filled", json!({ "id": id }))?;
    let Some(one) = all.iter().find(|s| s["name"] == setting) else {
        let has: Vec<_> = all.iter().filter_map(|s| s["name"].as_str()).collect();
        return Err(format!("{name} has no setting {setting}. {}", if has.is_empty() { "It has none at all".into() } else { format!("It has: {}", has.join(", ")) }));
    };
    let value = text.map(|t| Sort::read(serde_json::from_value(one["kind"].clone()).map_err(|e| e.to_string())?, t)).transpose().map_err(|e| format!("{setting}: {e}"))?;
    core.ask::<Value>("fill_in", json!({ "id": id, "name": setting, "value": value }))?;
    println!("{}", if text.is_some() { format!("{setting} is filled in.") } else { format!("{setting} is the app's own again.") });
    println!("It counts from the app's next start.");
    Ok(())
}

fn status() -> Answer<()> {
    let data = data_folder()?;
    let Some(core) = Client::find(&data) else {
        println!("Cell isn't running, with the data in {}.", data.display());
        return Ok(());
    };
    let hello: Hello = core.ask("hello", json!({}))?;
    let memory: HashMap<String, u64> = core.ask("memory", json!({}))?;
    // A core from before an update doesn't know of these.
    let troubles: HashMap<String, String> = core.ask("container_troubles", json!({})).unwrap_or_default();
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
        if let Some(why) = troubles.get(&id) {
            why.lines().for_each(|line| println!("      {}", plain(line)));
        }
    }
    let kept: Vec<Value> = core.ask("kept", json!({})).unwrap_or_default();
    if !kept.is_empty() {
        println!("  Containers that stay up by themselves:");
        for it in &kept {
            let word = |what: &str| plain(it[what].as_str().unwrap_or_default());
            println!("    {} of {}, from {}", word("service"), word("app"), word("image"));
        }
    }
    if !hello.shared.is_empty() {
        println!("  On the internet, for whoever has a pass:");
        for (id, address) in hello.shared {
            println!("    {id}: {address}");
        }
    }
    Ok(())
}

/// The core that runs. There is nothing to share without one.
fn running() -> Answer<Client> {
    Client::find(&data_folder()?).ok_or_else(|| "Cell isn't running. Start it with `cell` or `cell start`".into())
}

/// An app by its id, its name, or its folder.
fn named(core: &Client, app: &str) -> Answer<String> {
    let all: Vec<Value> = core.ask("apps", json!({}))?;
    let dir = std::path::Path::new(app).canonicalize().ok();
    let is = |a: &&Value| a["id"] == app || a["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(app)) || dir.as_ref().is_some_and(|d| a["dir"].as_str() == d.to_str());
    let found: Vec<_> = all.iter().filter(is).collect();
    match &found[..] {
        [one] => Ok(one["id"].as_str().unwrap_or_default().to_owned()),
        [] => Err(format!("{app} isn't in the list of apps")),
        _ => Err(format!("there are several apps called {app}. Use the id: {}", found.iter().filter_map(|a| a["id"].as_str()).collect::<Vec<_>>().join(", "))),
    }
}

fn day(ms: &Value) -> String {
    let at = ms.as_i64().and_then(|ms| time::OffsetDateTime::from_unix_timestamp(ms / 1000).ok());
    at.map_or_else(|| "never".into(), |t| t.date().to_string())
}

fn shared(core: &Client) -> Answer<()> {
    let said: Value = core.ask("outside", json!({}))?;
    let apps: Vec<_> = said["apps"].as_array().into_iter().flatten().filter(|a| a["on"] == true).collect();
    if apps.is_empty() {
        println!("Nothing is shared.");
    }
    for a in apps {
        let t = &a["tunnel"];
        let state = match t["state"].as_str() {
            Some("up") => "up".to_owned(),
            Some("asks") => format!("waiting for you. {} {}", t["text"].as_str().unwrap_or(""), t["link"].as_str().unwrap_or("")),
            Some("failed") => format!("not up. {}", t["reason"].as_str().unwrap_or("")),
            _ => "starting".to_owned(),
        };
        println!("{}: {}\n  The tunnel is {state}", a["name"].as_str().unwrap_or(""), a["address"].as_str().unwrap_or("no address yet"));
    }
    Ok(())
}

/// Waits until a tunnel is up, or says why it isn't.
fn share(app: &str, at: Option<&str>) -> Answer<()> {
    let core = running()?;
    let id = named(&core, app)?;
    let port = at.and_then(|a| a.parse::<u16>().ok());
    core.ask::<Value>("share", json!({ "id": id, "port": port, "host": at.filter(|_| port.is_none()) }))?;
    for _ in 0..150 {
        let said: Value = core.ask("outside", json!({}))?;
        let state = said["apps"].as_array().into_iter().flatten().find(|a| a["id"] == *id).map(|a| a["tunnel"]["state"].clone());
        if state.is_none_or(|s| s != "starting") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    shared(&core)?;
    println!("Whoever calls needs a pass: cell pass {app} <who>");
    let apps: Vec<Value> = core.ask("apps", json!({}))?;
    let allowed = apps.iter().find(|a| a["id"] == *id).and_then(|a| a["connections"].as_object());
    for service in cell_host::connections::ALL.into_iter().filter(|s| allowed.is_some_and(|all| all.get(*s).is_some_and(|on| on == true))).filter_map(cell_host::connections::service) {
        println!("It can use what you linked at {}, so whoever has a pass can have it do things there.", service.name);
    }
    Ok(())
}

fn pass(app: &str, who: Option<&str>, days: Option<&str>) -> Answer<()> {
    let core = running()?;
    let id = named(&core, app)?;
    let Some(who) = who else {
        let said: Value = core.ask("outside", json!({}))?;
        let passes = said["apps"].as_array().into_iter().flatten().find(|a| a["id"] == *id).and_then(|a| a["passes"].as_array().cloned()).unwrap_or_default();
        if passes.is_empty() {
            println!("There are no passes for {app}.");
        }
        for p in passes {
            println!("{}: until {}, last used {}, {} calls", p["name"].as_str().unwrap_or(""), day(&p["until"]), day(&p["used"]), p["calls"]);
        }
        return Ok(());
    };
    let days = days.map(|d| d.parse::<u32>().map_err(|_| format!("{d} isn't a number of days"))).transpose()?;
    let made: Value = core.ask("make_pass", json!({ "id": id, "name": who, "days": days }))?;
    // On its own line on stdout, for a script. It isn't shown again.
    println!("{}", made["pass"].as_str().unwrap_or(""));
    eprintln!("This is the only time that it's shown. It's good until {}, and `cell end-pass {app} \"{who}\"` ends it.", day(&made["until"]));
    Ok(())
}

fn tunnel(way: Option<&str>, tunnel: Option<&str>) -> Answer<()> {
    let core = running()?;
    if let Some(way) = way {
        if !["tailscale", "cloudflare"].contains(&way) {
            return Err("choose tailscale or cloudflare".into());
        }
        core.ask::<Value>("choose_tunnel", json!({ "way": way, "tunnel": tunnel }))?;
    }
    let said: Value = core.ask("outside", json!({}))?;
    match said["tunnel"].as_str().filter(|_| said["way"] == "cloudflare") {
        Some(name) => println!("Cloudflare, with the tunnel {name}."),
        None => println!("Tailscale."),
    }
    shared(&core)
}

fn stop(now: bool) -> Answer<()> {
    let data = data_folder()?;
    let Some(core) = Client::find(&data) else {
        println!("Cell isn't running, with the data in {}.", data.display());
        return Ok(());
    };
    let hello: Hello = core.ask("hello", json!({}))?;
    during(&core, now, false, || core.quit(&data, now))?;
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

/// A place for copies, as someone types it: a folder, `s3://<bucket>/<folder>` or `r2://<account>/<bucket>/<folder>`.
fn place(text: &str, endpoint: Option<&String>, region: Option<&String>) -> Answer<Value> {
    let named = |variable: &str| std::env::var(variable).ok().filter(|v| !v.is_empty());
    let parts = |rest: &str| {
        let (first, rest) = rest.split_once('/').unwrap_or((rest, ""));
        (first.to_owned(), rest.trim_matches('/').to_owned())
    };
    if let Some(rest) = text.strip_prefix("r2://") {
        let ((account, rest), auto) = (parts(rest), "auto".to_owned());
        let (bucket, prefix) = parts(&rest);
        let endpoint = endpoint.cloned().unwrap_or_else(|| format!("https://{account}.r2.cloudflarestorage.com"));
        return Ok(json!({ "bucket": { "endpoint": endpoint, "region": region.unwrap_or(&auto), "bucket": bucket, "prefix": prefix } }));
    }
    if let Some(rest) = text.strip_prefix("s3://") {
        let (bucket, prefix) = parts(rest);
        let region = region.cloned().or_else(|| named("AWS_REGION")).or_else(|| endpoint.map(|_| "us-east-1".into())).ok_or("--region: say which one the bucket is in, such as eu-west-1")?;
        let endpoint = endpoint.cloned().unwrap_or_else(|| format!("https://s3.{region}.amazonaws.com"));
        return Ok(json!({ "bucket": { "endpoint": endpoint, "region": region, "bucket": bucket, "prefix": prefix } }));
    }
    if endpoint.is_some() || region.is_some() {
        return Err("--endpoint and --region go with a bucket, such as --to s3://my-backups".into());
    }
    Ok(json!({ "folder": std::path::absolute(text).map_err(|e| format!("{text}: {e}"))? }))
}

/// The same the other way round.
fn shown(to: &Value) -> String {
    let b = &to["bucket"];
    match (to["folder"].as_str(), b["bucket"].as_str()) {
        (Some(folder), _) => folder.to_owned(),
        (_, Some(bucket)) => {
            let prefix = b["prefix"].as_str().filter(|p| !p.is_empty()).map_or(String::new(), |p| format!("/{p}"));
            format!("the bucket {bucket}{prefix} at {}", b["endpoint"].as_str().unwrap_or("").split("://").last().unwrap_or(""))
        }
        _ => "somewhere that another version of Cell knows".into(),
    }
}

/// The access key of a bucket: from the environment, where the tools of Amazon and others have it too, or typed.
/// Not as an argument, since others can read those, and the shell keeps them.
fn keys() -> Answer<Option<Value>> {
    let named = |variable: &str| std::env::var(variable).ok().filter(|v| !v.is_empty());
    if let (Some(id), Some(secret)) = (named("AWS_ACCESS_KEY_ID"), named("AWS_SECRET_ACCESS_KEY")) {
        return Ok(Some(json!({ "id": id, "secret": secret })));
    }
    if !std::io::stdin().is_terminal() {
        return Ok(None);
    }
    let line = || {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).map_err(|e| e.to_string())?;
        Ok::<_, String>(line.trim().to_owned())
    };
    eprint!("Access key ID (empty for the one that Cell has): ");
    let id = line()?;
    if id.is_empty() {
        return Ok(None);
    }
    Ok(Some(json!({ "id": id, "secret": secret::typed("Secret access key (it doesn't show): ")?.trim() })))
}

fn backup(args: &[String]) -> Answer<()> {
    let (mut app, mut set) = (None, Vec::new());
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--to" | "--every" | "--days" | "--endpoint" | "--region" => set.push((arg.as_str(), args.next().ok_or_else(|| format!("{arg}: what to?"))?)),
            _ if app.is_none() => app = Some(arg),
            _ => return Err("name one app, or none for all of them".into()),
        }
    }
    let core = core()?;
    if !set.is_empty() {
        let mut now: Value = core.ask("backup_settings", json!({}))?;
        let other = |what: &str| set.iter().find(|(w, _)| *w == what).map(|(_, value)| *value);
        let (to, endpoint, region) = (other("--to"), other("--endpoint"), other("--region"));
        if to.is_none() && (endpoint.is_some() || region.is_some()) {
            return Err("--endpoint and --region go with --to, such as --to s3://my-backups".into());
        }
        for (what, value) in &set {
            let number = |most: f64| value.parse::<f64>().ok().filter(|n| *n > 0.0 && *n <= most).ok_or_else(|| format!("{what}: give a number up to {most}"));
            match *what {
                "--endpoint" | "--region" => {}
                "--to" if *value == "off" => drop(now.as_object_mut().and_then(|n| n.remove("to"))),
                "--to" => now["to"] = place(value, endpoint, region)?,
                "--every" => now["every"] = json!((number(168.0)? * 60.0).round() as u32),
                _ => now["days"] = json!(number(3650.0)?.round() as u32),
            }
        }
        let keys = if to.is_some() && now["to"]["bucket"].is_object() { keys()? } else { None };
        core.ask::<Value>("set_backup", json!({ "backup": now, "keys": keys }))?;
    }
    let now: Value = core.ask("backup_settings", json!({}))?;
    if now["to"].is_null() {
        println!("Backups are off. `cell backup --to <folder>` starts them.");
        return Ok(());
    }
    println!("Backups go to {}, every {} if something changed, and are kept for {}.", shown(&now["to"]), every(&now["every"]), many(now["days"].as_u64().unwrap_or(0) as usize, "day"));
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

/// What an app stores, or one of its classes to delete.
fn data(app: &str, class: Option<&str>, yes: bool) -> Answer<()> {
    let core = core()?;
    let (id, name) = find(&core, app)?;
    let all: Vec<Value> = core.ask("storage", json!({ "id": id }))?;
    let called = |s: &Value| {
        let name = s["name"].as_str().unwrap_or_default();
        s["worker"].as_str().map_or(name.to_owned(), |worker| format!("{worker}.{name}"))
    };
    let Some(class) = class else {
        println!("{name} stores {}", if all.is_empty() { "nothing." } else { "this:" });
        for s in &all {
            let now = match s["now"].as_str() {
                Some("left") => ", of a class that app.json doesn't name",
                Some("deleted") => ", of a class that app.json says is deleted",
                Some("clashes") => ", and another class has data too that should be the same. Delete one of the two",
                _ => "",
            };
            let holds = if s["kind"] == "server" { String::new() } else { format!("{}, ", many(s["count"].as_u64().unwrap_or(0) as usize, s["kind"].as_str().unwrap_or_default())) };
            println!("  {}  {holds}{}{now}", plain(&called(s)), size(&s["bytes"]));
        }
        return Ok(());
    };
    let one = all.iter().find(|s| s["kind"] == "object" && called(s) == class).ok_or_else(|| format!("{name} has no data of a class {class}. `cell data {id}` lists what there is"))?;
    if !agrees(&format!("Delete what {class} of {name} stores, for good? That's {}, {}.", many(one["count"].as_u64().unwrap_or(0) as usize, "object"), size(&one["bytes"])), yes)? {
        return Ok(());
    }
    core.ask::<Value>("delete_class", json!({ "id": id, "name": class }))?;
    println!("What {class} of {name} stored is deleted.");
    Ok(())
}

fn restore(app: &str, check: &str, now: bool) -> Answer<()> {
    let core = core()?;
    let (id, name) = find(&core, app)?;
    let shown: Value = core.ask("backups", json!({ "id": id }))?;
    let all = shown["copies"].as_array().cloned().unwrap_or_default();
    let fits: Vec<_> = all.iter().filter(|c| check.len() >= 4 && c["check"].as_str().is_some_and(|c| c.starts_with(check))).collect();
    let [copy] = fits[..] else {
        return Err(format!("{check} isn't one of {name}'s backups. `cell copies {id}` lists them"));
    };
    let done: Value = during(&core, now, false, || core.ask("restore", json!({ "id": id, "by": copy["by"], "check": copy["check"] })))?;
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
    let mut args: Vec<_> = args.collect();
    let now = ["stop", "restart", "update", "restore"].iter().any(|c| command == *c) && args.iter().position(|a| a == "--now").map(|i| args.remove(i)).is_some();
    let mut words: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    let asks = ["install", "update", "get", "start", "open", "serve", "run", "data"].iter().any(|c| command == *c);
    let scripts = command == "get" && words.iter().position(|w| w == "--scripts").map(|i| words.remove(i)).is_some();
    let yes = asks && words.iter().position(|w| w == "--yes").map(|i| words.remove(i)).is_some();
    let git = ["install", "update", "get"].iter().any(|c| command == *c);
    let apps: Vec<PathBuf> = args.into_iter().filter(|a| !git && !(asks && a == "--yes")).map(|a| std::path::absolute(&a).unwrap_or_else(|_| a.into())).collect();
    let serves = git || ["serve", "serve-apart", "serve-login", "open", "run"].iter().any(|c| command == *c);
    let word = |n: usize| words.get(n).map(String::as_str);
    if serves {
        serve::hold_signals();
    }
    if ["serve", "start", "open", "run"].iter().any(|c| command == *c) {
        get_first(&apps, yes);
    }
    let done = match (command.to_str().unwrap_or(""), &apps[..]) {
        ("serve", _) => serve::serve(apps, false),
        ("serve-apart", _) => serve::serve(apps, true),
        ("serve-login", []) => serve::serve_login(),
        ("open", _) => open(apps),
        ("run", [app]) => serve::run(app),
        ("start", _) => start(&apps),
        ("install", _) if words.len() == 1 => install(&words[0], yes),
        ("get", _) if words.len() == 1 => get(&words[0], yes, scripts),
        ("update", _) if words.len() < 2 => update(words.first().map(String::as_str), yes, now),
        ("secret", _) => {
            let delete = words.iter().position(|w| w == "--delete").map(|i| words.remove(i)).is_some();
            match &words[..] {
                [app] if !delete => secret::run(app, None, false),
                [app, name] => secret::run(app, Some(name), delete),
                // It may be the value, so it isn't said again.
                _ => Err("Give an app, or an app and a secret's name. The value isn't part of the command: it's asked for, or read from stdin.".into()),
            }
        }
        ("set", _) => {
            let usual = words.iter().position(|w| w == "--default").map(|i| words.remove(i)).is_some();
            match &words[..] {
                [app] if !usual => filled(app),
                [app, name] if usual => fill_in(app, name, None),
                [app, name, value] if !usual => fill_in(app, name, Some(value.as_str())),
                _ => Err("Give an app, or an app, a setting's name and its value. `--default` in place of the value is the app's own again.".into()),
            }
        }
        ("restart", [_]) => restart(&words[0], now),
        ("status", []) => status(),
        ("stop", []) => stop(now),
        // What an update leaves the last steps to.
        ("switch", [new]) => data_folder().and_then(|data| cell_core::update::switch(&data, new)),
        ("tunnel", [] | [_] | [_, _]) => tunnel(word(0), word(1)),
        ("share", []) => running().and_then(|core| shared(&core)),
        ("share", [_] | [_, _]) => share(&words[0], word(1)),
        ("unshare", [_]) => running().and_then(|core| core.ask::<Value>("unshare", json!({ "id": named(&core, &words[0])? })).map(drop)),
        ("pass", [_] | [_, _] | [_, _, _]) => pass(&words[0], word(1), word(2)),
        ("end-pass", [_, _]) => running().and_then(|core| core.ask::<Value>("end_pass", json!({ "id": named(&core, &words[0])?, "pass": words[1] })).map(drop)),
        ("connect", []) => connect::list(),
        ("connect", [_]) => connect::link(&words[0]),
        ("disconnect", [_]) => connect::unlink(&words[0]),
        ("allow", [_, _]) => connect::allow(&words[0], &words[1], true),
        ("allow", [_, _, _]) if words[2] == "--no" => connect::allow(&words[0], &words[1], false),
        // It may be a token, so it isn't said again.
        ("connect" | "disconnect", _) => Err("Give a service, such as github. A token isn't part of the command: it's asked for, or read from stdin.".into()),
        ("check", []) => data_folder().and_then(|data| cell_core::check(&data)),
        ("backup", _) => backup(&words),
        ("data", _) => {
            let delete = words.iter().position(|w| w == "--delete").map(|i| words.remove(i)).is_some();
            match &words[..] {
                [app] if !delete => data(app, None, yes),
                [app, class] if delete => data(app, Some(class), yes),
                _ => Err("Give an app, to see what it stores, or an app and a class with --delete".into()),
            }
        }
        ("copies", [_]) => copies(&words[0]),
        ("restore", [_, _]) => restore(&words[0], &words[1], now),
        _ => Err("usage: cell-core serve|start|open [app folder], run <app folder>, install <address>, update [app], get <app or folder>, secret <app> [name], set <app> [name] [value], restart <app>, status, stop, check, backup, copies <app>, restore <app> <copy>, or data <app> [class --delete]".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

//! `cell connect`, `disconnect` and `allow`: accounts that are linked with Cell, from a terminal. A token is typed where
//! it doesn't show, or comes in on stdin, and is never an argument.

use std::io::{self, IsTerminal};

use cell_core::client::Client;
use cell_core::{Answer, data_folder, plain};
use serde_json::{Value, json};

use crate::secret::{piped, typed};
use crate::{day, named};

fn core() -> Answer<Client> {
    Client::find_or_start(&data_folder()?, &std::env::current_exe().map_err(|e| e.to_string())?, |_| false)
}

fn word<'a>(from: &'a Value, what: &str) -> &'a str {
    from[what].as_str().unwrap_or_default()
}

fn service(core: &Client, id: &str) -> Answer<Value> {
    let all: Vec<Value> = core.ask("connections", json!({}))?;
    let known: Vec<_> = all.iter().map(|s| word(s, "id").to_owned()).collect();
    all.into_iter().find(|s| word(s, "id").eq_ignore_ascii_case(id)).ok_or_else(|| format!("Cell links accounts at {}", known.join(" and ")))
}

/// What's linked, and for each the apps that ask for it.
pub fn list() -> Answer<()> {
    let core = core()?;
    let (all, apps): (Vec<Value>, Vec<Value>) = (core.ask("connections", json!({}))?, core.ask("apps", json!({}))?);
    for s in &all {
        let (id, linked) = (word(s, "id"), &s["linked"]);
        match linked["who"].as_str() {
            Some(who) => println!("{}: {}{}{}", word(s, "name"), plain(who), if linked["until"].is_i64() { format!(", until {}", day(&linked["until"])) } else { String::new() }, if linked["refused"] == true { ". It was turned away, so link it again" } else { "" }),
            None => println!("{}: not linked. `cell connect {id}` does that", word(s, "name")),
        }
        for app in apps.iter().filter(|a| a["connects"].as_array().is_some_and(|c| c.iter().any(|c| c == id))) {
            let may = match app["connections"][id].as_bool() {
                Some(true) => "may use it".into(),
                Some(false) => "may not use it".into(),
                None => format!("asks for it. `cell allow {} {id}` lets it", word(app, "id")),
            };
            println!("  {} {may}", plain(word(app, "name")));
        }
    }
    Ok(())
}

pub fn link(id: &str) -> Answer<()> {
    let core = core()?;
    let (s, screen) = (service(&core, id)?, io::stdin().is_terminal());
    let (id, name) = (word(&s, "id"), word(&s, "name"));
    if s["signsIn"] == true && screen {
        // From before it begins, so that its end isn't missed.
        let happens = core.watch()?;
        let doing: Value = core.ask("sign_in", json!({ "service": id }))?;
        println!("Open {} and type this code there: {}\nThis goes on by itself once you have said yes. Ctrl-C leaves it.", word(&doing, "page"), word(&doing, "code"));
        for _ in happens.filter(|e| e.event == "connections") {
            let s = service(&core, id)?;
            if let Some(why) = s["problem"].as_str() {
                return Err(why.into());
            }
            if s["doing"].is_null() {
                return said(&s);
            }
        }
        return Err("Cell has ended".into());
    }
    let token = if screen {
        println!("Make a token here, and choose what it may do. Every app that you let use it can do all of that.\n{}", word(&s, "makes"));
        typed(&format!("Token for {name} (it doesn't show): "))?
    } else {
        piped()?
    };
    core.ask::<Value>("link", json!({ "service": id, "token": token }))?;
    said(&service(&core, id)?)
}

fn said(s: &Value) -> Answer<()> {
    let who = s["linked"]["who"].as_str().ok_or("Nothing was linked")?;
    println!("{} is linked: {}. No app gets it until you let it.", word(s, "name"), plain(who));
    Ok(())
}

pub fn unlink(id: &str) -> Answer<()> {
    let core = core()?;
    let s = service(&core, id)?;
    core.ask::<Value>("unlink", json!({ "service": word(&s, "id") }))?;
    println!("{} isn't linked any more, and no app can use it. To end the key itself, go to {}", word(&s, "name"), word(&s, "manages"));
    Ok(())
}

pub fn allow(app: &str, id: &str, on: bool) -> Answer<()> {
    let core = core()?;
    let (app, s) = (named(&core, app)?, service(&core, id)?);
    core.ask::<Value>("let_use", json!({ "id": app, "service": word(&s, "id"), "on": on }))?;
    println!("{app} {} your {} account{}.", if on { "can use" } else { "can't use" }, word(&s, "name"), if on { " from now on" } else { " any more" });
    Ok(())
}

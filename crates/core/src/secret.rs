//! `cell secret`: a password or key for an app, set from a terminal. The value is typed where it doesn't show, or
//! comes in on stdin. It's never an argument, since others can read those and the shell keeps them.

use std::collections::BTreeMap;
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::path::Path;

use cell_core::client::Client;
use cell_core::{Answer, data_folder, listed, plain, serve};
use cell_host::config::FILE;
use cell_host::{App, secrets};
use serde_json::{Value, json};

/// Longer than any key, and short enough to notice that it's the wrong file.
const LONGEST: u64 = 1 << 20;

/// The app that someone means: its folder, or its id or name in Cell's list.
fn find(named: &str, all: &[(String, String, std::path::PathBuf)]) -> Answer<App> {
    let path = Path::new(named);
    let here = if path.file_name().is_some_and(|f| f == FILE) { path.parent().unwrap_or(path) } else { path };
    if here.join(FILE).is_file() {
        return App::load(here);
    }
    let found: Vec<_> = all.iter().filter(|(id, name, _)| id == named || name.eq_ignore_ascii_case(named)).collect();
    match found.iter().find(|(id, ..)| id == named).or(found.first()) {
        Some((.., dir)) if found.len() == 1 || found.iter().any(|(id, ..)| id == named) => App::load(dir),
        Some(_) => Err(format!("several apps are called {named}. Use the id: {}", found.iter().map(|(id, ..)| id.as_str()).collect::<Vec<_>>().join(", "))),
        None => Err(format!("{named} is neither an app's folder nor in Cell's list. That has: {}", all.iter().map(|(id, ..)| id.as_str()).collect::<Vec<_>>().join(", "))),
    }
}

pub fn run(app: &str, name: Option<&str>, delete: bool) -> Answer<()> {
    let data = data_folder()?;
    let all = listed(&data)?;
    let app = find(app, &all)?;
    let (id, title, names) = (app.id.as_str(), plain(&app.name), app.secrets());
    // The core that runs knows where it keeps them. Without one, or for an app that only runs by itself, this process
    // does the same.
    serve::place_secrets(&data);
    let core = Client::find(&data).filter(|_| all.iter().any(|(listed, ..)| listed == id));
    let have = || -> Answer<BTreeMap<String, bool>> {
        match &core {
            Some(core) => core.ask("secrets", json!({ "id": id, "names": names })),
            None => names.iter().map(|name| Ok((name.clone(), secrets::get(id, name)?.is_some()))).collect(),
        }
    };
    let Some(name) = name else {
        if names.is_empty() {
            println!("{title} asks for no secrets.");
        }
        have()?.iter().for_each(|(name, set)| println!("{name}: {}", if *set { "set" } else { "not set" }));
        return Ok(());
    };
    if !names.iter().any(|n| n == name) {
        let asks = if names.is_empty() { "no secrets".into() } else { names.join(", ") };
        return Err(format!("{title} doesn't ask for {name}. It asks for: {asks}"));
    }
    if delete {
        match &core {
            Some(core) => drop(core.ask::<Value>("delete_secret", json!({ "id": id, "name": name }))?),
            None => secrets::delete(id, name)?,
        }
        println!("{name} of {title} is deleted. {title} goes without it from its next start.");
        return Ok(());
    }
    let value = if io::stdin().is_terminal() { typed(&format!("{name} for {title} (it doesn't show): "))? } else { piped()? };
    if value.is_empty() {
        return Err(format!("Nothing came in, so {name} is as it was."));
    }
    match &core {
        Some(core) => drop(core.ask::<Value>("set_secret", json!({ "id": id, "name": name, "value": value }))?),
        None => secrets::set(id, name, &value)?,
    }
    println!("{name} is set. {title} has it from its next start{}.", if core.is_some() { format!(", such as `cell restart {id}`") } else { String::new() });
    Ok(())
}

/// What a file or another program sends, without the line break at its end.
pub fn piped() -> Answer<String> {
    let mut text = String::new();
    let n = io::stdin().take(LONGEST + 1).read_to_string(&mut text).map_err(|e| match e.kind() {
        io::ErrorKind::InvalidData => "that isn't text".into(),
        _ => e.to_string(),
    })?;
    if n as u64 > LONGEST {
        return Err("that's more than a megabyte, which is too long for a secret".into());
    }
    let end = text.strip_suffix('\n').map_or(&*text, |t| t.strip_suffix('\r').unwrap_or(t)).len();
    text.truncate(end);
    Ok(text)
}

/// A line that someone types or pastes, and that the terminal doesn't show. It may be longer than the terminal
/// itself would take in one line.
pub fn typed(question: &str) -> Answer<String> {
    eprint!("{question}");
    let _ = io::stderr().flush();
    // SAFETY: plain system calls on a struct that lives here, for this process's own terminal.
    let before = unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(0, &raw mut t) != 0 {
            return Err(io::Error::last_os_error().to_string());
        }
        // Ctrl-C comes in as a key too, so that the terminal shows what's typed again before this ends.
        let mut hidden = t;
        hidden.c_lflag &= !(libc::ECHO | libc::ICANON | libc::ISIG | libc::IEXTEN);
        hidden.c_cc[libc::VMIN] = 1;
        hidden.c_cc[libc::VTIME] = 0;
        if libc::tcsetattr(0, libc::TCSADRAIN, &raw const hidden) != 0 {
            return Err(io::Error::last_os_error().to_string());
        }
        t
    };
    let line = keys(io::stdin().lock());
    // SAFETY: as above.
    unsafe { libc::tcsetattr(0, libc::TCSADRAIN, &raw const before) };
    eprintln!();
    match line.map_err(|e| e.to_string())? {
        Some(line) => String::from_utf8(line).map_err(|_| "that isn't text".into()),
        None => std::process::exit(130),
    }
}

/// The keys up to Enter, as a terminal reads them. Nothing when someone pressed Ctrl-C.
fn keys(from: impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    for key in from.bytes() {
        match key? {
            b'\r' | b'\n' => break,
            // Ctrl-D ends it, but only where nothing was typed, so that half a key isn't taken for one.
            4 if line.is_empty() => break,
            3 => return Ok(None),
            // Backspace takes a whole character, and Ctrl-U all of them.
            8 | 127 => while line.pop().is_some_and(|b| b & 0xc0 == 0x80) {},
            21 => line.clear(),
            // No key has others in it, such as those an arrow sends.
            b if b < 32 => {}
            b => line.push(b),
        }
    }
    Ok(Some(line))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_read_as_a_terminal_does() {
        let read = |text: &str| keys(text.as_bytes()).unwrap().map(|l| String::from_utf8(l).unwrap());
        assert_eq!(read("abc\rdef").as_deref(), Some("abc"));
        assert_eq!(read("ab\u{e9}\u{7f}c\n").as_deref(), Some("abc"));
        assert_eq!(read("wrong\u{15}right\n").as_deref(), Some("right"));
        assert_eq!(read("\u{4}").as_deref(), Some(""));
        assert_eq!(read("half\u{3}"), None);
        assert_eq!(read(&"k".repeat(9000)).map(|l| l.len()), Some(9000));
    }
}

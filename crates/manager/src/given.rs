//! An app named on the command line. Only one manager runs at a time, so a second one passes what it
//! was given to the first, over a socket beside the manager's data.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use tauri::{AppHandle, Emitter, EventTarget, Manager};
use tauri_plugin_dialog::DialogExt;
use workerd_desktop::Windows;
use workerd_host::{App, Status};

use crate::{Answer, Entry, Hosting, MAIN, Registry, add, folder, run};

const SOCKET: &str = "manager.sock";

/// The entry of the app in `dir`, which is added if it isn't in the list yet.
pub fn listed(handle: &AppHandle, dir: &Path) -> Answer<Entry> {
    let registry = handle.state::<Registry>();
    let dir = folder(dir)?;
    match registry.all().into_iter().find(|e| e.dir == dir) {
        Some(entry) => Ok(entry),
        None => registry.find(&add(dir, registry.clone())?),
    }
}

/// Selects the app and runs it, or brings its windows to the front if it runs already.
fn show(handle: &AppHandle, dir: &Path) -> Answer<()> {
    let entry = listed(handle, dir)?;
    handle.emit_to(EventTarget::webview(MAIN), "given", &entry.id).map_err(|e| e.to_string())?;
    if let Status::Running { .. } = handle.state::<Hosting>().get().status(&entry.id) {
        return handle.state::<Arc<Windows>>().open_all(&App::load(&entry.dir)?);
    }
    run(handle, &entry)?;
    handle.state::<Registry>().set_on(&entry.id, true)
}

pub fn explain(handle: &AppHandle, problem: &str) {
    eprintln!("{problem}");
    handle.dialog().message(problem).title("This app can't be opened").show(|_| {});
}

/// If a manager is running already, brings it to the front and has it open the app. Gives back how
/// that went, or nothing when this is the only manager.
pub fn hand_over(data: &Path, dir: Option<&Path>) -> Option<Answer<()>> {
    let to = UnixStream::connect(data.join(SOCKET)).ok()?;
    Some(match ask(&to, dir) {
        Ok(answer) => serde_json::from_str(&answer).unwrap_or_else(|_| Err("the manager closed".into())),
        Err(e) => Err(e.to_string()),
    })
}

fn ask(mut to: &UnixStream, dir: Option<&Path>) -> std::io::Result<String> {
    serde_json::to_writer(to, &dir)?;
    to.write_all(b"\n")?;
    let mut answer = String::new();
    BufReader::new(to).read_line(&mut answer)?;
    Ok(answer)
}

/// Answers later managers. Without the socket this one still works, so a failure is only logged.
pub fn listen(handle: &AppHandle, data: &Path) {
    let file = data.join(SOCKET);
    // The host made sure that no other manager uses this data, so a socket that's there is left over.
    let _ = fs::remove_file(&file);
    let listener = match UnixListener::bind(&file) {
        Ok(listener) => listener,
        Err(e) => return eprintln!("{}: {e}", file.display()),
    };
    let handle = handle.clone();
    thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            let handle = handle.clone();
            thread::spawn(move || answer(&handle, stream));
        }
    });
}

fn answer(handle: &AppHandle, mut stream: UnixStream) -> std::io::Result<()> {
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    let dir: Option<PathBuf> = serde_json::from_str(&line)?;
    if let Some(main) = handle.get_window(MAIN) {
        let _ = main.unminimize();
        let _ = main.set_focus();
    }
    let done = dir.map_or(Ok(()), |dir| show(handle, &dir));
    serde_json::to_writer(&stream, &done)?;
    stream.write_all(b"\n")
}

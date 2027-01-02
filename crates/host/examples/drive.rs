//! Drives a host from a script, without windows: one command per line on stdin, one JSON answer per
//! line on stdout. The tests in `test/` use it. Usage: drive <workerd> <esbuild> <state folder>

use std::collections::HashMap;
use std::io::{Write, stdin, stdout};
use std::path::Path;
use std::sync::{Arc, Mutex};

use cell_host::{Chosen, Host, FolderAt, Tools};
use serde_json::json;

fn main() {
    cell_host::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let tools = Tools { workerd: args[0].clone().into(), esbuild: args[1].clone().into() };
    let host = match Host::new(tools, Path::new(&args[2]), |_| {}) {
        Ok(host) => host,
        Err(e) => {
            println!("{}", json!({ "error": e }));
            std::process::exit(1);
        }
    };
    let chosen = Arc::new(Mutex::new(HashMap::<(String, String), Chosen>::new()));
    let now = chosen.clone();
    host.on_folders(move |id, name| now.lock().unwrap().get(&(id.to_owned(), name.to_owned())).cloned());
    println!("{}", json!({ "ok": true }));
    let mut held = None;
    for line in stdin().lines().map_while(Result::ok) {
        let mut words = line.splitn(3, ' ');
        let (command, a, b) = (words.next().unwrap_or(""), words.next().unwrap_or(""), words.next().unwrap_or(""));
        let answer = match command {
            "start" => match host.start(Path::new(a)) {
                Ok(id) => json!({ "id": id, "status": host.status(&id) }),
                Err(e) => json!({ "error": e }),
            },
            // What `app-tool package` made.
            "published" => match host.start_published(Path::new(a), Path::new(a)) {
                Ok(id) => json!({ "id": id, "status": host.status(&id) }),
                Err(e) => json!({ "error": e }),
            },
            "stop" => {
                host.stop(a);
                json!({ "status": host.status(a) })
            }
            "sandbox" => json!(host.sandbox()),
            "status" => json!({ "status": host.status(a) }),
            "url" => match host.window_url(a, b) {
                Ok(url) => json!({ "url": url }),
                Err(e) => json!({ "error": e }),
            },
            "logs" => json!(host.logs(a)),
            "schedules" => json!(host.app(a).map(|app| host.schedules(&app))),
            // A worker, and its expression with _ for each space.
            "run" => {
                let (worker, cron) = b.split_once(' ').unwrap_or((b, ""));
                json!({ "error": host.run_schedule(a, worker, &cron.replace('_', " ")).err() })
            }
            "queues" => json!(host.queues(a)),
            "containers" => json!(host.app(a).map(|app| host.containers(&app))),
            "unsave" => json!({ "error": host.delete_saved(a, b).err() }),
            "forget" => {
                host.delete_images(a);
                json!({})
            }
            "back" => json!(host.send_back(a, b)),
            "empty" => json!(host.empty_queue(a, b)),
            // With a number, it's let go after so many milliseconds.
            "hold" => match (host.hold(a), b.parse()) {
                (Err(e), _) => json!({ "error": e }),
                (Ok(held), Ok(ms)) => {
                    let runs = held.runs();
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(ms));
                        drop(held);
                    });
                    json!({ "runs": runs })
                }
                (Ok(it), Err(_)) => {
                    let runs = it.runs();
                    held = Some(it);
                    json!({ "runs": runs })
                }
            },
            "release" => json!({ "error": held.take().and_then(|h| h.release().err()) }),
            "swap" => match host.swap(a, |_, _| Ok(())) {
                Ok(old) => json!({ "old": old }),
                Err(e) => json!({ "error": e }),
            },
            // A folder's name in app.json, r or w, and its path, or <computer>:<path>. Without a path it's taken away.
            "folder" => {
                let mut words = b.splitn(3, ' ');
                let (key, how) = ((a.to_owned(), words.next().unwrap_or("").to_owned()), words.next().unwrap_or(""));
                let mut chosen = chosen.lock().unwrap();
                match words.next() {
                    Some(path) => {
                        let place = match path.split_once(":/") {
                            Some((host, path)) => FolderAt::There { host: host.into(), path: format!("/{path}") },
                            None => FolderAt::Here(path.into()),
                        };
                        chosen.insert(key, Chosen { place, write: how == "w", refused: None })
                    }
                    None => chosen.remove(&key),
                };
                json!({})
            }
            "memory" => json!(host.memory()),
            _ => json!({ "error": "unknown command" }),
        };
        println!("{answer}");
        let _ = stdout().flush();
    }
}

//! Drives a host from a script, without windows: one command per line on stdin, one JSON answer per
//! line on stdout. The tests in `test/` use it. Usage: drive <workerd> <esbuild> <state folder>

use std::io::{Write, stdin, stdout};
use std::path::Path;

use serde_json::json;
use workerd_host::{Host, Tools};

fn main() {
    workerd_host::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let tools = Tools { workerd: args[0].clone().into(), esbuild: args[1].clone().into() };
    let host = match Host::new(tools, Path::new(&args[2]), |_| {}) {
        Ok(host) => host,
        Err(e) => {
            println!("{}", json!({ "error": e }));
            std::process::exit(1);
        }
    };
    println!("{}", json!({ "ok": true }));
    for line in stdin().lines().map_while(Result::ok) {
        let mut words = line.splitn(3, ' ');
        let (command, a, b) = (words.next().unwrap_or(""), words.next().unwrap_or(""), words.next().unwrap_or(""));
        let answer = match command {
            "start" => match host.start(Path::new(a)) {
                Ok(id) => json!({ "id": id, "status": host.status(&id) }),
                Err(e) => json!({ "error": e }),
            },
            "stop" => {
                host.stop(a);
                json!({ "status": host.status(a) })
            }
            "status" => json!({ "status": host.status(a) }),
            "url" => match host.window_url(a, b) {
                Ok(url) => json!({ "url": url }),
                Err(e) => json!({ "error": e }),
            },
            "logs" => json!(host.logs(a)),
            "memory" => json!(host.memory()),
            _ => json!({ "error": "unknown command" }),
        };
        println!("{answer}");
        let _ = stdout().flush();
    }
}

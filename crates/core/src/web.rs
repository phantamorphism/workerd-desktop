//! What answers over HTTP. On a socket in the data folder, which only its user can open, that's every
//! command. On a port it's the same commands for whoever has the token, Cell's page, and each app under a
//! name of its own.

use std::io::{self, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener};
use std::os::unix::net::UnixListener;
use std::sync::Arc;
use std::sync::mpsc::RecvTimeoutError;
use std::thread;
use std::time::Duration;

use cell_host::http::{Forward, Head, Stream, answer, forward};
use cell_host::{Host, Status};
use cell_palette::Files;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::access::{Access, Site};
use crate::commands::Reply;
use crate::{Answer, Core};

/// The most that a command's arguments can be.
const LONGEST: u64 = 16 * 1024 * 1024;
/// How often a stream of events says something, so that both sides notice when the other has gone.
const BEAT: Duration = Duration::from_secs(15);

/// What the tunnels that Cell knows put in each call. A browser on this computer says none of it.
const TUNNELS: [&str; 4] = ["cf-ray", "cf-connecting-ip", "tailscale-funnel-request", "tailscale-user-login"];

macro_rules! page {
    ($($name:literal),+) => { &[$(($name, include_bytes!(concat!("../ui/", $name)))),+] };
}
const PAGE: Files = page!(
    "index.html", "style.css", "main.js", "art.js", "backups.js", "choose.js", "config.js", "connections.js", "containers.js", "desktop.js", "display.js", "dom.js", "filled.js", "folders.js", "git.js", "internet.js", "jobs.js", "market.js", "microphone.js", "queues.js", "settings.js", "view.js", "waiting.js", "web.js"
);

/// Cell's page, and the library that it's made with. The desktop window shows the same files.
pub const PAGES: &[Files] = &[PAGE, cell_palette::FILES];

/// Scripts come from here alone, and nobody can put the page in a frame. Apps show in frames on it.
const POLICY: &str = "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' blob:; \
    frame-src http://*.cell.localhost:*; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

/// What the pages of an app may ask a browser for, in `Permissions-Policy`: the microphone if someone let the app have it, for its
/// own pages alone, and never the camera. An app by itself has nobody but the browser to ask about it.
const OWN_DEVICES: (&str, &str) = ("Permissions-Policy", "camera=(), microphone=(self)");
const NO_DEVICES: (&str, &str) = ("Permissions-Policy", "camera=(), microphone=()");

/// What a port leads to.
pub trait Inside: Send + Sync + 'static {
    fn host(&self) -> Arc<Host>;
    fn access(&self) -> &Access;
    /// Nothing when one app runs by itself.
    fn core(&self) -> Option<&Arc<Core>>;
}

impl Inside for Arc<Core> {
    fn host(&self) -> Arc<Host> {
        Core::host(self)
    }
    fn access(&self) -> &Access {
        &self.access
    }
    fn core(&self) -> Option<&Arc<Core>> {
        Some(self)
    }
}

/// Answers on a port for as long as the process lives.
pub fn serve_port(listener: TcpListener, inside: Arc<impl Inside>) {
    thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let inside = inside.clone();
            thread::spawn(move || {
                let _ = s.set_nodelay(true);
                let _ = from_browser(&Stream::Tcp(s), &*inside);
            });
        }
    });
}

/// Answers on a socket that only this user can open.
pub fn serve_socket(listener: UnixListener, core: Arc<Core>) {
    thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let core = core.clone();
            thread::spawn(move || {
                let s = Stream::Unix(s);
                let _ = s.patience(Some(Duration::from_secs(5)));
                let mut from = BufReader::new(&s);
                Head::read(&mut from).and_then(|head| command(&s, &head, from, &core, true))
            });
        }
    });
}

impl Core {
    pub(crate) fn devices(&self, id: &str) -> (&'static str, &'static str) {
        if self.registry.microphone(id) == Some(true) { OWN_DEVICES } else { NO_DEVICES }
    }

    /// Opens a port for browsers, or says where that is if there is one.
    pub fn listen(self: &Arc<Self>, to: IpAddr, port: Option<u16>) -> Answer<String> {
        let mut listens = self.listens.lock().unwrap();
        if let Some(at) = *listens {
            return if port.is_none_or(|p| p == at.port()) { Ok(self.access.address(at.port())) } else { Err(format!("Cell is open at port {} already", at.port())) };
        }
        let listener = self.access.bind(to, port)?;
        let at = listener.local_addr().map_err(|e| e.to_string())?;
        serve_port(listener, Arc::new(self.clone()));
        *listens = Some(at);
        Ok(self.access.address(at.port()))
    }
}

fn say(to: &Stream, status: u16, text: &str) -> io::Result<()> {
    answer(to, status, &[("Content-Type", "text/plain; charset=utf-8"), ("X-Content-Type-Options", "nosniff")], text.as_bytes())
}

fn from_browser(s: &Stream, inside: &impl Inside) -> io::Result<()> {
    // A browser may open a connection before it has something to ask.
    s.patience(Some(Duration::from_secs(30)))?;
    let mut from = BufReader::new(s);
    let head = Head::read(&mut from)?;
    let named = head.get("host").unwrap_or("").to_owned();
    let (access, path) = (inside.access(), head.target.split('?').next().unwrap_or(""));
    // A tunnel leads to the door of a shared app, and this isn't one.
    if TUNNELS.iter().any(|name| head.get(name).is_some()) {
        return say(s, 421, "Cell can't be reached through a tunnel. Share an app of it instead.");
    }
    let port = named.rsplit_once(':').filter(|(_, p)| p.parse::<u16>().is_ok()).map_or(String::new(), |(_, p)| format!(":{p}"));
    match (access.site(&named), inside.core()) {
        (Site::Unknown, _) => say(s, 421, &format!(
            "Cell answers at {} only. From another computer, bring its port to yours first: ssh -L 4400:127.0.0.1:4400 <that computer>", Access::home(&port),
        )),
        (Site::App(id), _) => to_app(s, &head, from, inside, &id, &named),
        (Site::Home | Site::Here, Some(core)) if path.starts_with("/api/") => {
            // In a header, so no other site's page can send it, and no app gets it along with its cookies.
            if !head.get("authorization").and_then(|a| a.strip_prefix("Bearer ")).is_some_and(|t| access.allows(t)) {
                return say(s, 401, "This needs Cell's token.");
            }
            command(s, &head, from, core, false)
        }
        (_, _) if head.method != "GET" => say(s, 405, "There is nothing here to change."),
        (Site::Home, Some(_)) => file(s, path),
        (Site::Here, Some(_)) => answer(s, 302, &[("Location", &Access::home(&port))], b""),
        (Site::Home | Site::Here, None) => say(s, 404, "One app runs here by itself. Open the address that the command printed."),
    }
}

fn file(s: &Stream, path: &str) -> io::Result<()> {
    let name = if path == "/" { "index.html" } else { path.trim_start_matches('/') };
    let Some((_, bytes)) = PAGES.iter().copied().flatten().find(|(n, _)| *n == name) else {
        return say(s, 404, "There is no such page.");
    };
    let kind = match name.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("woff2") => "font/woff2",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "image/svg+xml",
    };
    answer(s, 200, &[
        ("Content-Type", kind), ("Content-Security-Policy", POLICY), ("X-Content-Type-Options", "nosniff"), ("Referrer-Policy", "no-referrer"), ("Cache-Control", "no-cache"),
    ], bytes)
}

/// Passes a request on to the app that has this name. The app's own gate decides who gets in.
fn to_app(s: &Stream, head: &Head, from: BufReader<&Stream>, inside: &impl Inside, id: &str, named: &str) -> io::Result<()> {
    let Status::Running { port, .. } = inside.host().status(id) else {
        return say(s, 503, &format!("{id} isn't running."));
    };
    // The rest there is for the host, which asks the app itself.
    if head.target.starts_with("/.host/") && !head.target.starts_with("/.host/open?") {
        return say(s, 404, "There is no such page.");
    }
    forward(head, from, &Forward { port, path: &head.target, says: &[("host", named)], drops: &["host-session", "x-called-by", "cell-caller"], upgrades: true, guards: None, adds: Some(inside.core().map_or(OWN_DEVICES, |core| core.devices(id))) })
}

fn command(s: &Stream, head: &Head, from: BufReader<&Stream>, core: &Arc<Core>, local: bool) -> io::Result<()> {
    let (path, query) = head.target.split_once('?').unwrap_or((&head.target, ""));
    let name = path.strip_prefix("/api/").unwrap_or("");
    if name == "events" && head.method == "GET" {
        return events(s, core, local && query == "window");
    }
    if head.method != "POST" {
        return say(s, 405, "Commands are sent with POST.");
    }
    let body = head.body(from, LONGEST)?;
    let args = if body.is_empty() { Ok(json!({})) } else { serde_json::from_slice(&body).map_err(|e| e.to_string()) };
    let mut quits = false;
    let reply = args.and_then(|args| match name {
        "quit" => core.quit(args["now"] == true).map(|()| {
            quits = true;
            Reply::Json(Value::Null)
        }),
        // Which port is open, and for how long, is for this computer's user to say.
        "listen" | "keep" if local => local_command(name, args, core),
        _ => core.call(name, args),
    });
    let n = core.events.last().to_string();
    let headers = |kind| [("Content-Type", kind), ("Cache-Control", "no-store"), ("X-Cell-Event", n.as_str())];
    let sent = match reply {
        Ok(Reply::Json(value)) => answer(s, 200, &headers("application/json"), value.to_string().as_bytes()),
        Ok(Reply::Bytes(bytes)) => answer(s, 200, &headers("application/octet-stream"), &bytes),
        Err(e) => answer(s, 400, &headers("application/json"), json!(e).to_string().as_bytes()),
    };
    if quits {
        s.end();
        let _ = core.end.send(());
    }
    sent
}

fn local_command(name: &str, args: Value, core: &Arc<Core>) -> Answer<Reply> {
    #[derive(Deserialize)]
    struct Args {
        to: Option<IpAddr>,
        port: Option<u16>,
    }
    if name == "keep" {
        core.keep();
        return Ok(Reply::Json(Value::Null));
    }
    let Args { to, port } = serde_json::from_value(args).map_err(|e| e.to_string())?;
    core.listen(to.unwrap_or(IpAddr::from([127, 0, 0, 1])), port).map(|address| Reply::Json(json!(address)))
}

/// Sends what happens, one JSON object a line, until the other side goes or falls too far behind.
fn events(s: &Stream, core: &Arc<Core>, window: bool) -> io::Result<()> {
    let Some((id, happens)) = core.events.watch(window) else {
        return say(s, 409, "There is a window already.");
    };
    s.patience(None)?;
    let mut to = s;
    thread::scope(|scope| {
        scope.spawn(|| {
            // Nothing comes this way but the end.
            while matches!((&mut &*s).read(&mut [0; 64]), Ok(n) if n > 0) {}
            core.events.leave(id);
        });
        let mut send = || -> io::Result<()> {
            to.write_all(b"HTTP/1.1 200 \r\nContent-Type: application/x-ndjson\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n\n")?;
            loop {
                match happens.recv_timeout(BEAT) {
                    Ok(line) => to.write_all(format!("{line}\n").as_bytes())?,
                    Err(RecvTimeoutError::Timeout) => to.write_all(b"\n")?,
                    Err(RecvTimeoutError::Disconnected) => return Ok(()),
                }
            }
        };
        let sent = send();
        core.events.leave(id);
        s.end();
        sent
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_of_the_page_is_in_the_program() {
        let mut files: Vec<_> = std::fs::read_dir("ui").unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        let mut known: Vec<_> = PAGE.iter().map(|(name, _)| (*name).to_owned()).collect();
        files.sort();
        known.sort();
        assert_eq!(files, known);
    }
}

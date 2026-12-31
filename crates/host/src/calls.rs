//! What workers ask of the host. They reach it over one Unix socket, and the kernel says which
//! workerd is calling, so an app can only ever speak for itself.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

/// The most that a request's head, or a window call, can be.
const LONGEST: u64 = 64 * 1024;

/// A call on a windows binding.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum WindowCall {
    Open { name: String, path: Option<String>, title: Option<String>, width: Option<u32>, height: Option<u32> },
    Close { name: String },
    Focus { name: String },
    SetTitle { name: String, title: String },
    List {},
}

fn peer_pid(s: &UnixStream) -> io::Result<u32> {
    #[cfg(target_os = "macos")]
    let (level, name, mut value) = (libc::SOL_LOCAL, libc::LOCAL_PEERPID, 0 as libc::pid_t);
    #[cfg(target_os = "linux")]
    let (level, name, mut value) = (libc::SOL_SOCKET, libc::SO_PEERCRED, libc::ucred { pid: 0, uid: 0, gid: 0 });
    let mut len = size_of_val(&value) as libc::socklen_t;
    // SAFETY: value and len are live, and len is the size of value.
    if unsafe { libc::getsockopt(s.as_raw_fd(), level, name, (&raw mut value).cast(), &mut len) } != 0 {
        return Err(io::Error::last_os_error());
    }
    #[cfg(target_os = "macos")]
    return Ok(value as u32);
    #[cfg(target_os = "linux")]
    return Ok(value.pid as u32);
}

/// A request up to its body.
pub(crate) struct Head {
    pub method: String,
    pub target: String,
    headers: Vec<(String, String)>,
}

impl Head {
    fn read(from: &mut impl BufRead) -> io::Result<Self> {
        let mut from = from.take(LONGEST);
        let mut line = String::new();
        from.read_line(&mut line)?;
        let mut words = line.split(' ');
        let (method, target) = (words.next().unwrap_or("").to_owned(), words.next().unwrap_or("").to_owned());
        let mut headers = Vec::new();
        loop {
            let mut header = String::new();
            if from.read_line(&mut header)? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            if header == "\r\n" {
                return Ok(Self { method, target, headers });
            }
            if let Some((name, value)) = header.split_once(':') {
                headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
            }
        }
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

/// What to do with a request.
pub(crate) enum Route {
    /// Read a window call from the body and carry it out.
    Window,
    Json(Value),
    Refuse(u16, String),
    /// Pass it on to a worker of another app.
    Forward { port: u16, session: String, worker: String, path: String, by: String },
}

pub(crate) trait Calls: Send + Sync + 'static {
    fn route(&self, pid: u32, head: &Head) -> Route;
    fn window(&self, pid: u32, call: WindowCall) -> Result<Value, String>;
}

fn answer(mut to: &UnixStream, status: u16, body: &str) -> io::Result<()> {
    write!(to, "HTTP/1.1 {status} \r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

/// Passes one request on, and whatever comes back, byte for byte. Bodies stream both ways.
fn forward(head: &Head, mut from: BufReader<&UnixStream>, port: u16, start: &str) -> io::Result<()> {
    let client = *from.get_ref();
    let Ok(server) = TcpStream::connect(("127.0.0.1", port)) else {
        return answer(client, 503, "it isn't running any more");
    };
    let mut out = start.to_owned();
    for (name, value) in &head.headers {
        // The host alone says who is calling. The rest is about this hop.
        if !["host", "host-session", "x-called-by", "connection", "keep-alive"].contains(&name.as_str()) {
            out += &format!("{name}: {value}\r\n");
        }
    }
    out += "connection: close\r\n\r\n";
    (&server).write_all(out.as_bytes())?;
    client.set_read_timeout(None)?;
    thread::scope(|scope| {
        scope.spawn(|| {
            let _ = io::copy(&mut from, &mut &server);
        });
        let sent = io::copy(&mut &server, &mut &*client);
        if matches!(sent, Ok(0)) {
            let _ = answer(client, 502, "it stopped before it answered");
        }
        // Ends the copy the other way as well.
        let _ = client.shutdown(Shutdown::Both);
        let _ = server.shutdown(Shutdown::Both);
    });
    Ok(())
}

fn handle(s: &UnixStream, calls: &impl Calls) -> io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    let pid = peer_pid(s)?;
    let mut from = BufReader::new(s);
    let head = Head::read(&mut from)?;
    match calls.route(pid, &head) {
        Route::Window => {
            let length = head.get("content-length").and_then(|l| l.parse().ok()).unwrap_or(0);
            let mut body = Vec::new();
            from.take(LONGEST.min(length)).read_to_end(&mut body)?;
            match serde_json::from_slice(&body).map_err(|e| e.to_string()).and_then(|call| calls.window(pid, call)) {
                Ok(value) => answer(s, 200, &value.to_string()),
                Err(e) => answer(s, 400, &e),
            }
        }
        Route::Json(value) => answer(s, 200, &value.to_string()),
        Route::Refuse(status, why) => answer(s, status, &why),
        Route::Forward { port, session, worker, path, by } => {
            let start = format!("{} /.host/call/{worker}{path} HTTP/1.1\r\nhost: host\r\nhost-session: {session}\r\nx-called-by: {by}\r\n", head.method);
            forward(&head, from, port, &start)
        }
    }
}

/// Answers calls for as long as the process lives.
pub(crate) fn serve(listener: UnixListener, calls: Arc<impl Calls>) {
    thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let calls = calls.clone();
            thread::spawn(move || {
                let _ = handle(&s, &*calls);
            });
        }
    });
}

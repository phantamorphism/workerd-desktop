//! Stub secrets service: GET /v1/<name> over a Unix socket.
//!
//! Usage: vault <socket path>. Stdin carries one line, the only process id it will answer,
//! and then stays open. When it closes, the vault exits, so it can't outlive its supervisor.

use std::io::{BufRead, BufReader, Read, Write, stdin};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::OnceLock;
use std::time::Duration;
use std::{env, io, process, thread};

static ALLOWED: OnceLock<i32> = OnceLock::new();

fn secret(name: &str) -> Option<&'static str> {
    match name {
        "signing-key" => Some("stub-signing-key-not-a-real-secret"),
        _ => None,
    }
}

/// The kernel's word on who connected. The caller can't choose it.
fn peer_pid(s: &UnixStream) -> io::Result<i32> {
    #[cfg(target_os = "macos")]
    let (level, name, mut value) = (libc::SOL_LOCAL, libc::LOCAL_PEERPID, 0 as libc::pid_t);
    #[cfg(target_os = "linux")]
    let (level, name, mut value) =
        (libc::SOL_SOCKET, libc::SO_PEERCRED, libc::ucred { pid: 0, uid: 0, gid: 0 });
    let mut len = size_of_val(&value) as libc::socklen_t;
    // SAFETY: value and len are live, and len is the size of value.
    let rc = unsafe { libc::getsockopt(s.as_raw_fd(), level, name, (&raw mut value).cast(), &mut len) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    #[cfg(target_os = "macos")]
    return Ok(value);
    #[cfg(target_os = "linux")]
    return Ok(value.pid);
}

fn serve(mut s: UnixStream) -> io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    let pid = peer_pid(&s)?;
    let allowed = ALLOWED.get() == Some(&pid);

    let mut reader = BufReader::new(s.try_clone()?.take(16 * 1024));
    let mut request = String::new();
    reader.read_line(&mut request)?;
    let mut header = String::new();
    while reader.read_line(&mut header)? > 0 && header != "\r\n" {
        header.clear();
    }

    let mut parts = request.split_whitespace();
    let found = match (parts.next(), parts.next()) {
        (Some("GET"), Some(path)) => path.strip_prefix("/v1/").and_then(secret),
        _ => None,
    };
    let (status, body) = match (allowed, found) {
        (false, _) => ("403 Forbidden", "forbidden"),
        (true, None) => ("404 Not Found", "not found"),
        (true, Some(value)) => ("200 OK", value),
    };
    if !allowed {
        eprintln!("vault: refused process {pid}");
    }
    write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn main() {
    let path = env::args().nth(1).expect("usage: vault <socket path>");
    let listener = UnixListener::bind(&path).expect("bind the vault socket");
    println!("ready");

    thread::spawn(|| {
        let mut input = stdin().lines();
        if let Some(Ok(line)) = input.next() {
            let _ = ALLOWED.set(line.trim().parse().expect("a process id on stdin"));
        }
        for _ in input {}
        process::exit(0);
    });

    for stream in listener.incoming().flatten() {
        thread::spawn(move || {
            if let Err(e) = serve(stream) {
                eprintln!("vault: {e}");
            }
        });
    }
}

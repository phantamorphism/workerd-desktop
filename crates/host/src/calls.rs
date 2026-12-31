//! What workers ask of the host. They reach it over one Unix socket, and the kernel says which
//! workerd is calling, so an app can only ever speak for itself.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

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

fn read(s: &UnixStream) -> io::Result<(String, Vec<u8>)> {
    let mut from = BufReader::new(s.take(LONGEST));
    let mut request = String::new();
    from.read_line(&mut request)?;
    let mut length = 0;
    loop {
        let mut header = String::new();
        if from.read_line(&mut header)? == 0 || header == "\r\n" {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = Vec::new();
    from.take(length).read_to_end(&mut body)?;
    Ok((request.split(' ').take(2).collect::<Vec<_>>().join(" "), body))
}

/// Answers calls for as long as the process lives. `answer` gets the caller's process id.
pub(crate) fn serve(listener: UnixListener, answer: impl Fn(u32, WindowCall) -> Result<Value, String> + Send + Sync + 'static) {
    let answer = Arc::new(answer);
    thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            let answer = answer.clone();
            thread::spawn(move || {
                let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                let result = peer_pid(&s).map_err(|e| e.to_string()).and_then(|pid| {
                    let (request, body) = read(&s).map_err(|e| e.to_string())?;
                    if request != "POST /windows" {
                        return Err("no such call".into());
                    }
                    answer(pid, serde_json::from_slice(&body).map_err(|e| e.to_string())?)
                });
                let (status, body) = match result {
                    Ok(value) => ("200 OK", value.to_string()),
                    Err(e) => ("400 Bad Request", e),
                };
                let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
        }
    });
}

//! What workers ask of the host. They reach it over one Unix socket, and the kernel says which
//! workerd is calling, so an app can only ever speak for itself.

use std::io::{self, BufReader};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::http::{Forward, Head, LONGEST, Stream, answer, forward};

/// A call on a windows binding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum WindowCall {
    Open { name: String, path: Option<String>, title: Option<String>, width: Option<u32>, height: Option<u32> },
    Close { name: String },
    Focus { name: String },
    SetTitle { name: String, title: String },
    List {},
}

impl WindowCall {
    /// The answer where there are no windows, which is what the same call gets on Cloudflare.
    pub fn without_windows(&self) -> Value {
        if let Self::List {} = self { json!([]) } else { json!(false) }
    }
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

/// What to do with a request.
pub(crate) enum Route {
    /// Read a window call from the body and carry it out.
    Window,
    Json(Value),
    /// It's about one of the app's jobs.
    Job,
    /// It's about one of the folders that someone chose for the app.
    Folder,
    /// It's about notifications, menus or a file dialog. What it asks for is in the body.
    Native,
    /// It's about a file that someone picked for the app in such a dialog.
    Picked,
    Refuse(u16, String),
    /// Pass it on to a worker of another app.
    Forward { port: u16, session: String, worker: String, path: String, by: String },
}

pub(crate) trait Calls: Send + Sync + 'static {
    fn route(self: &Arc<Self>, pid: u32, head: &Head) -> Route;
    /// Answers what a worker asks of its app's jobs. Files stream in and out.
    fn job(self: &Arc<Self>, pid: u32, head: &Head, from: BufReader<&Stream>) -> io::Result<()>;
    /// The same for its folders.
    fn folder(&self, pid: u32, head: &Head, from: BufReader<&Stream>) -> io::Result<()>;
    fn window(&self, pid: u32, call: WindowCall) -> Result<Value, String>;
    fn native(&self, pid: u32, body: &[u8]) -> Result<Value, String>;
    fn picked(&self, pid: u32, head: &Head, from: BufReader<&Stream>) -> io::Result<()>;
}

fn handle(s: &Stream, calls: &Arc<impl Calls>) -> io::Result<()> {
    s.patience(Some(Duration::from_secs(5)))?;
    let Stream::Unix(peer) = s else { return Ok(()) };
    let pid = peer_pid(peer)?;
    let mut from = BufReader::new(s);
    let head = Head::read(&mut from)?;
    let say = |status, body: &str| answer(s, status, &[], body.as_bytes());
    match calls.route(pid, &head) {
        Route::Window => {
            let body = head.body(from, LONGEST)?;
            match serde_json::from_slice(&body).map_err(|e| e.to_string()).and_then(|call| calls.window(pid, call)) {
                Ok(value) => say(200, &value.to_string()),
                Err(e) => say(400, &e),
            }
        }
        Route::Job => calls.job(pid, &head, from),
        Route::Folder => calls.folder(pid, &head, from),
        Route::Native => match calls.native(pid, &head.body(from, LONGEST)?) {
            Ok(value) => say(200, &value.to_string()),
            Err(e) => say(400, &e),
        },
        Route::Picked => calls.picked(pid, &head, from),
        Route::Json(value) => say(200, &value.to_string()),
        Route::Refuse(status, why) => say(status, &why),
        // The host alone says who is calling.
        Route::Forward { port, session, worker, path, by } => forward(&head, from, &Forward {
            port,
            path: &format!("/.host/call/{worker}{path}"),
            says: &[("host", "host"), ("host-session", &session), ("x-called-by", &by)],
            drops: &[],
            upgrades: false,
            guards: None,
            adds: None,
        }),
    }
}

/// Answers calls for as long as the process lives.
pub(crate) fn serve(listener: UnixListener, calls: Arc<impl Calls>) {
    thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let calls = calls.clone();
            thread::spawn(move || {
                let _ = handle(&Stream::Unix(s), &calls);
            });
        }
    });
}

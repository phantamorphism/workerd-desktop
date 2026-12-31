//! Containers, on the Docker engine that is on this computer already. workerd starts them itself: one
//! for each Durable Object that asks, through `ctx.container`, as on Cloudflare. The host builds the
//! images, stands between workerd and the engine, and takes away whatever a run leaves behind.

use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::App;

/// What workerd runs beside each container, to carry its traffic. The same one as Wrangler 4.177.
pub(crate) const SIDECAR: &str =
    "cloudflare/proxy-everything:3cb1195@sha256:0ef6716c52430096900b150d84a3302057d6cd2319dae7987128c85d0733e3c8";
/// The label that workerd puts on all that it makes in a session.
const LABEL: &str = "dev.workerd.session";
/// The folder, beside the apps' own, with a note for each run whose containers may still be there.
const NOTES: &str = "supervisor.containers";
/// No request of this file's own takes long, so an engine that hangs doesn't keep an app from closing.
const PATIENCE: Duration = Duration::from_secs(15);

/// One run of an app that has containers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Session {
    pub name: String,
    /// The engine's own socket.
    pub engine: PathBuf,
    /// The app's folder of sockets.
    pub sockets: PathBuf,
}

/// The tag of an app's image.
pub(crate) fn tag(app: &App, image: &str) -> String {
    format!("cell/{}/{image}", app.id)
}

/// Where workerd finds the engine: a socket of the host's, and not the engine's own.
pub(crate) fn gate(sockets: &Path) -> PathBuf {
    sockets.join("engine.sock")
}

// --- Before the app starts ---

pub(crate) struct Docker {
    program: PathBuf,
    pub socket: PathBuf,
}

impl Docker {
    /// Finds the command and its engine. An app opened from the Dock has a short PATH, so the usual
    /// places are tried too.
    pub fn find() -> Result<Self, String> {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let path = std::env::var_os("PATH").unwrap_or_default();
        let usual = ["/usr/local/bin".into(), "/opt/homebrew/bin".into(), home.join(".orbstack/bin"), home.join(".docker/bin")];
        let program = std::env::split_paths(&path)
            .chain(usual)
            .map(|dir| dir.join("docker"))
            .find(|p| p.is_file())
            .ok_or("this app runs containers, and Docker isn't on this computer. OrbStack, Docker Desktop and Colima all bring it")?;
        let named = std::env::var("DOCKER_HOST").ok().filter(|h| !h.is_empty());
        let address = match named {
            Some(host) => host,
            None => run(&program, &["context", "inspect", "--format", "{{.Endpoints.docker.Host}}"], None)?.trim().to_owned(),
        };
        let socket = address.strip_prefix("unix://").map(PathBuf::from).ok_or_else(|| format!("the container engine is at {address}, and only one on this computer can be used"))?;
        match call(&socket, "GET", "/_ping") {
            Ok((200, _)) => Ok(Self { program, socket }),
            _ => Err(format!("this app runs containers, and no container engine answers at {}. Start OrbStack, Docker Desktop or what you use", socket.display())),
        }
    }

    /// Builds the app's images, and fetches the sidecar the first time. What Docker has already takes
    /// well under a second.
    pub fn prepare(&self, app: &App, dir: &Path, say: &dyn Fn(String)) -> Result<(), String> {
        for (at, image, spec) in app.images() {
            let tag = tag(app, image);
            let id = || run(&self.program, &["image", "inspect", "--format", "{{.Id}}", &tag], None).ok();
            let file = dir.join(&spec.dockerfile);
            let context = file.parent().filter(|_| file.is_file()).ok_or_else(|| format!("{at}.dockerfile: there is no file {}", file.display()))?;
            let before = id();
            say(format!("building the image {image}"));
            let name = file.to_string_lossy();
            run(&self.program, &["build", "--quiet", "--tag", &tag, "--file", &name, &context.to_string_lossy()], Some(&self.socket))
                .map_err(|e| format!("{at}: {e}"))?;
            // A new build leaves the last one behind without a name.
            if let Some(old) = before.filter(|old| Some(old) != id().as_ref()) {
                let _ = run(&self.program, &["image", "rm", old.trim()], Some(&self.socket));
            }
        }
        if run(&self.program, &["image", "inspect", "--format", "{{.Id}}", SIDECAR], Some(&self.socket)).is_err() {
            say("fetching the image that carries containers' traffic".into());
            run(&self.program, &["pull", "--quiet", SIDECAR], Some(&self.socket))?;
        }
        Ok(())
    }
}

fn run(program: &Path, args: &[&str], socket: Option<&Path>) -> Result<String, String> {
    let mut command = Command::new(program);
    if let Some(socket) = socket {
        command.env("DOCKER_HOST", format!("unix://{}", socket.display()));
    }
    let out = command.args(args).output().map_err(|e| format!("{}: {e}", program.display()))?;
    if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).into_owned()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()) }
}

// --- While it runs: what workerd asks of the engine goes through here ---

/// Serves the gate for as long as the supervisor lives. Its folder goes when the app stops.
pub(crate) fn serve(sockets: &Path, engine: PathBuf) -> io::Result<()> {
    let listener = UnixListener::bind(gate(sockets))?;
    thread::spawn(move || {
        for from in listener.incoming().map_while(Result::ok) {
            let engine = engine.clone();
            thread::spawn(move || pass(from, &engine));
        }
    });
    Ok(())
}

/// One request and its answer. Each has a connection of its own, so that nothing after the first
/// request goes by unread.
fn pass(from: UnixStream, engine: &Path) -> io::Result<()> {
    let mut reader = BufReader::new(from.try_clone()?);
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if reader.read_until(b'\n', &mut head)? == 0 || head.len() > 64 << 10 {
            return Ok(());
        }
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    let field = |name: &str| text.lines().skip(1).filter_map(|l| l.split_once(':')).find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_owned());
    let first = text.lines().next().unwrap_or_default();
    let creates = first.starts_with("POST ") && first.split(' ').nth(1).and_then(|t| t.split('?').next()).is_some_and(|p| p.ends_with("/containers/create"));
    let upgrades = field("connection").is_some_and(|c| c.to_ascii_lowercase().contains("upgrade"));

    let mut body = Vec::new();
    if creates {
        let length = field("content-length").and_then(|l| l.parse().ok()).filter(|l| *l <= 1 << 20);
        let Some(length) = length else { return refuse(from, "a container's settings need a length") };
        reader.by_ref().take(length).read_to_end(&mut body)?;
        match serde_json::from_slice(&body) {
            Ok(mut settings) => {
                keep_local(&mut settings);
                body = settings.to_string().into_bytes();
            }
            Err(_) => return refuse(from, "a container's settings aren't JSON"),
        }
    }
    let mut out = format!("{first}\r\n");
    for line in text.lines().skip(1).filter(|l| !l.is_empty()) {
        let name = line.split(':').next().unwrap_or_default();
        if !(creates && name.eq_ignore_ascii_case("content-length") || !upgrades && name.eq_ignore_ascii_case("connection")) {
            out += &format!("{line}\r\n");
        }
    }
    if creates {
        out += &format!("Content-Length: {}\r\n", body.len());
    }
    out += if upgrades { "\r\n" } else { "Connection: close\r\n\r\n" };

    let Ok(mut to) = UnixStream::connect(engine) else { return refuse(from, "the container engine has stopped") };
    to.write_all(out.as_bytes())?;
    to.write_all(&body)?;
    let (mut back, mut answer) = (from.try_clone()?, to.try_clone()?);
    let up = thread::spawn(move || {
        let _ = io::copy(&mut reader, &mut to);
        let _ = to.shutdown(Shutdown::Write);
    });
    let _ = io::copy(&mut answer, &mut back);
    let _ = back.shutdown(Shutdown::Both);
    let _ = up.join();
    Ok(())
}

fn refuse(mut to: UnixStream, why: &str) -> io::Result<()> {
    let body = json!({ "message": why }).to_string();
    write!(to, "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

/// workerd has the sidecar's port published on every address of this computer, and the sidecar asks
/// nobody who they are: anyone on the same network could call the container. This leaves it to this
/// computer.
fn keep_local(settings: &mut Value) {
    let ports: Vec<_> = settings["ExposedPorts"].as_object().into_iter().flatten().map(|(port, _)| port.clone()).collect();
    let Some(host) = settings.get_mut("HostConfig").and_then(Value::as_object_mut) else { return };
    let all = host.insert("PublishAllPorts".into(), false.into()) == Some(true.into());
    let mut bindings = host.remove("PortBindings").filter(Value::is_object).unwrap_or_else(|| json!({}));
    for port in ports.iter().filter(|_| all) {
        if bindings[port].as_array().is_none_or(Vec::is_empty) {
            bindings[port] = json!([{ "HostPort": "" }]);
        }
    }
    for binding in bindings.as_object_mut().into_iter().flat_map(|b| b.values_mut()).filter_map(Value::as_array_mut).flatten() {
        binding["HostIp"] = "127.0.0.1".into();
    }
    host.insert("PortBindings".into(), bindings);
}

// --- After it, and after a crash ---

/// Takes a run's containers away when its owner returns. workerd does that too when it's told to
/// stop, but not when it's killed.
pub(crate) struct Sweep {
    session: Session,
    note: PathBuf,
}

impl Sweep {
    /// Notes the run first, for the next supervisor in case this one is killed.
    pub fn new(state: &Path, session: &Session) -> io::Result<Self> {
        fs::create_dir_all(state.join(NOTES))?;
        let note = state.join(NOTES).join(&session.name);
        fs::write(&note, serde_json::to_vec(session)?)?;
        Ok(Self { session: session.clone(), note })
    }
}

impl Drop for Sweep {
    fn drop(&mut self) {
        if sweep(&self.session).is_ok() {
            let _ = fs::remove_file(&self.note);
        }
    }
}

/// Clears up after supervisors that were killed. Without the engine the notes stay for the next time.
pub(crate) fn sweep_old(state: &Path) {
    let notes: Vec<_> = fs::read_dir(state.join(NOTES)).into_iter().flatten().flatten().map(|f| f.path()).collect();
    if notes.is_empty() {
        return;
    }
    thread::spawn(move || {
        for note in notes {
            match fs::read(&note).ok().and_then(|n| serde_json::from_slice::<Session>(&n).ok()) {
                Some(session) => {
                    let sweep = Sweep { session, note };
                    if sweep.session.sockets.file_name().is_some_and(|n| n.to_string_lossy().starts_with("wd-")) {
                        let _ = fs::remove_dir_all(&sweep.session.sockets);
                    }
                }
                None => drop(fs::remove_file(note)),
            }
        }
    });
}

fn sweep(session: &Session) -> io::Result<()> {
    let filters = percent(&json!({ "label": [format!("{LABEL}={}", session.name)] }).to_string());
    let get = |what: &str| -> io::Result<Value> {
        let (status, body) = call(&session.engine, "GET", &format!("/{what}filters={filters}"))?;
        if status == 200 { Ok(serde_json::from_str(&body)?) } else { Err(io::Error::other(body)) }
    };
    let mut left = false;
    let mut delete = |path: String| left |= !matches!(call(&session.engine, "DELETE", &path), Ok((200..=299 | 404, _)));
    for c in get("containers/json?all=1&")?.as_array().into_iter().flatten() {
        delete(format!("/containers/{}?force=1&v=1", c["Id"].as_str().unwrap_or_default()));
    }
    for v in get("volumes?")?["Volumes"].as_array().into_iter().flatten() {
        delete(format!("/volumes/{}", percent(v["Name"].as_str().unwrap_or_default())));
    }
    if left { Err(io::Error::other("some are left")) } else { Ok(()) }
}

fn percent(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// A plain request. HTTP/1.0, so that the answer comes whole and the connection closes after it.
fn call(socket: &Path, method: &str, path: &str) -> io::Result<(u16, String)> {
    let mut s = UnixStream::connect(socket)?;
    s.set_read_timeout(Some(PATIENCE))?;
    s.set_write_timeout(Some(PATIENCE))?;
    write!(s, "{method} {path} HTTP/1.0\r\nHost: engine\r\n\r\n")?;
    let mut answer = String::new();
    s.read_to_string(&mut answer)?;
    let status = answer.split(' ').nth(1).and_then(|s| s.parse().ok()).ok_or_else(|| io::Error::other("not HTTP"))?;
    Ok((status, answer.split_once("\r\n\r\n").map_or("", |(_, body)| body).to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_open_to_this_computer_only() {
        let made = |mut settings: Value| {
            keep_local(&mut settings);
            (settings["HostConfig"]["PublishAllPorts"].clone(), settings["HostConfig"]["PortBindings"].clone())
        };
        let local = |port: &str| json!({ "39001/tcp": [{ "HostIp": "127.0.0.1", "HostPort": port }] });
        // As workerd asks for it now, and as it might.
        assert_eq!(made(json!({ "ExposedPorts": { "39001/tcp": {} }, "HostConfig": { "PublishAllPorts": true } })), (false.into(), local("")));
        for ip in ["", "0.0.0.0", "::"] {
            let asked = json!({ "HostConfig": { "PortBindings": { "39001/tcp": [{ "HostIp": ip, "HostPort": "7" }] } } });
            assert_eq!(made(asked), (false.into(), local("7")));
        }
        assert_eq!(made(json!({ "ExposedPorts": { "80/tcp": {} }, "HostConfig": {} })), (false.into(), json!({})));
    }
}

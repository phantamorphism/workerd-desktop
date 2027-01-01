//! Runs apps made of Workers and Durable Objects on workerd, one process per app.
//!
//! ```no_run
//! // First thing in main: the host starts this same program again as its supervisor.
//! cell_host::init();
//!
//! let tools = cell_host::Tools::beside_this_program();
//! let host = cell_host::Host::new(tools, "state".as_ref(), |event| println!("{event:?}"))?;
//! let id = host.start("examples/notes".as_ref())?;
//! println!("{}", host.window_url(&id, "/")?);
//! # Ok::<(), String>(())
//! ```

mod build;
mod calls;
pub mod cloudflare;
pub mod config;
pub mod http;
pub mod package;
pub mod secrets;
mod supervisor;

use std::collections::{HashMap, VecDeque};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixListener;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use std::{env, thread};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use calls::Route;
use config::Gives;
pub use calls::WindowCall;
pub use config::App;
pub use supervisor::touch;
use supervisor::{Order, Report, Spec};

const SUPERVISE: &str = "--cell-host-supervise";
const START: Duration = Duration::from_secs(30);
const LOG_LINES: usize = 2000;

/// Call this first in `main`. In the supervisor process it doesn't return.
pub fn init() {
    let mut args = env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new(SUPERVISE)) {
        return;
    }
    // A program that waits for signals in a thread of its own holds them back elsewhere, and its children start
    // like that. What runs from here has to hear SIGTERM.
    // SAFETY: plain system calls on a set that lives here, with no other thread yet.
    unsafe {
        let mut none = std::mem::zeroed();
        libc::sigemptyset(&raw mut none);
        libc::pthread_sigmask(libc::SIG_SETMASK, &raw const none, std::ptr::null_mut());
    }
    let state = PathBuf::from(args.next().expect("a state folder"));
    let sockets = PathBuf::from(args.next().expect("a folder for sockets"));
    if let Err(e) = supervisor::supervise(&state, &sockets) {
        eprintln!("{e}");
        std::process::exit(1);
    }
    std::process::exit(0);
}

/// The programs that the host starts.
#[derive(Debug, Clone)]
pub struct Tools {
    pub workerd: PathBuf,
    pub esbuild: PathBuf,
}

impl Tools {
    /// Where Tauri puts bundled programs, in development and in a finished app.
    pub fn beside_this_program() -> Self {
        let exe = env::current_exe().expect("own path");
        let dir = exe.parent().expect("own folder");
        Self { workerd: dir.join("workerd"), esbuild: dir.join("esbuild") }
    }

    /// The ones that the environment names, as the command from npm does, or else those beside this
    /// program.
    pub fn from_env() -> Self {
        let beside = Self::beside_this_program();
        let named = |name, other| env::var_os(name).map_or(other, PathBuf::from);
        Self {
            workerd: named("CELL_WORKERD", beside.workerd),
            esbuild: named("CELL_ESBUILD", beside.esbuild),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum Status {
    Stopped,
    Starting,
    Running { pid: u32, port: u16 },
    Stopping,
    Failed { reason: String },
}

/// Where an app's window is, in a program that shows many apps in one window of its own.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Place {
    /// In that program's window.
    Inside,
    /// In a window of its own.
    Own,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogLine {
    /// Counts up for as long as the host lives, so a reader can tell what it has already seen.
    pub n: u64,
    /// `worker` for the app's own console, `workerd`, `host`, or a service's name.
    pub source: String,
    pub text: String,
}

#[derive(Debug, Clone)]
pub enum Event {
    Status { id: String, status: Status },
    Log { id: String, line: LogLine },
}

#[derive(Default)]
struct Running {
    status: Option<Status>,
    app: Option<Arc<App>>,
    pid: u32,
    token: String,
    /// What gets the host and the app's windows past its gate, for this launch.
    session: Option<String>,
    logs: VecDeque<LogLine>,
    lines: u64,
}

struct Inner {
    apps: Mutex<HashMap<String, Running>>,
    changed: Condvar,
    orders: Mutex<Option<ChildStdin>>,
    on_event: Box<dyn Fn(Event) + Send + Sync>,
    windows: OnceLock<Box<WindowHandler>>,
}

type WindowHandler = dyn Fn(&App, WindowCall) -> Result<Value, String> + Send + Sync;

/// Runs apps side by side. Dropping it stops them all.
pub struct Host {
    inner: Arc<Inner>,
    supervisor: Mutex<Child>,
    tools: Tools,
    state: PathBuf,
    socket: PathBuf,
}

/// 256 random bits, as text.
pub fn random_hex() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).map_err(|e| e.to_string())?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// A folder that only this user can enter. macOS caps a socket's path at 104 bytes, so this is short
/// and in the temporary folder.
pub fn socket_dir() -> Result<PathBuf, String> {
    let dir = env::temp_dir().join(format!("wd-{}", &random_hex()?[..12]));
    fs::DirBuilder::new().mode(0o700).create(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

/// The last port if it's free, so that the app's web origin and what it keeps there stay the same.
fn choose_port(state: &Path, fixed: Option<u16>) -> Result<u16, String> {
    let free = |port| TcpListener::bind(("127.0.0.1", port)).is_ok();
    if let Some(port) = fixed {
        return if free(port) { Ok(port) } else { Err(format!("port {port} is in use")) };
    }
    let last = fs::read_to_string(state.join("port")).ok().and_then(|p| p.trim().parse().ok());
    Ok(last.filter(|&p| p != 0 && free(p)).unwrap_or(0))
}

fn get(port: u16, path: &str) -> std::io::Result<(u16, String)> {
    let mut s = TcpStream::connect(("127.0.0.1", port))?;
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n")?;
    let mut answer = String::new();
    s.read_to_string(&mut answer)?;
    let status = answer.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    Ok((status, answer.split_once("\r\n\r\n").map_or("", |(_, body)| body).to_owned()))
}

impl Inner {
    fn apps(&self) -> MutexGuard<'_, HashMap<String, Running>> {
        self.apps.lock().unwrap()
    }

    fn set(&self, id: &str, status: Status) {
        self.apps().entry(id.to_owned()).or_default().status = Some(status.clone());
        self.changed.notify_all();
        (self.on_event)(Event::Status { id: id.to_owned(), status });
    }

    fn log(&self, id: &str, source: &str, text: String) {
        let line = {
            let mut apps = self.apps();
            let app = apps.entry(id.to_owned()).or_default();
            app.lines += 1;
            let line = LogLine { n: app.lines, source: source.to_owned(), text };
            if app.logs.len() == LOG_LINES {
                app.logs.pop_front();
            }
            app.logs.push_back(line.clone());
            line
        };
        (self.on_event)(Event::Log { id: id.to_owned(), line });
    }

    fn order(&self, order: &Order) -> Result<(), String> {
        let mut line = serde_json::to_string(order).map_err(|e| e.to_string())?;
        line.push('\n');
        let mut orders = self.orders.lock().unwrap();
        let to = orders.as_mut().ok_or("the host is closing")?;
        to.write_all(line.as_bytes()).map_err(|e| format!("the supervisor has gone: {e}"))
    }

    fn listening(&self, id: &str, port: u16) {
        let (pid, token) = {
            let mut apps = self.apps();
            let app = apps.entry(id.to_owned()).or_default();
            (app.pid, std::mem::take(&mut app.token))
        };
        match get(port, &format!("/.host/session?token={token}")) {
            Ok((200, session)) => self.apps().get_mut(id).unwrap().session = Some(session),
            other => {
                let _ = self.order(&Order::Stop { id: id.to_owned() });
                return self.log(id, "host", format!("the app's gate didn't answer: {other:?}"));
            }
        }
        // It may have been told to stop meanwhile.
        if self.apps()[id].status == Some(Status::Starting) {
            self.set(id, Status::Running { pid, port });
        }
    }

    /// The running app that a process is.
    fn caller(&self, pid: u32) -> Option<Arc<App>> {
        self.apps().values().find(|a| pid != 0 && a.pid == pid).and_then(|a| a.app.clone())
    }

    /// What running extensions add at a point of an app.
    fn extensions(&self, app: &str, point: &str) -> Vec<Value> {
        let mut all = Vec::new();
        for ext in self.apps().values().filter(|a| matches!(a.status, Some(Status::Running { .. }))).filter_map(|a| a.app.as_ref()) {
            let Some(extends) = ext.extends.as_ref().filter(|e| e.app == app) else { continue };
            for (i, a) in extends.adds.iter().enumerate().filter(|(_, a)| a.to == point) {
                all.push(json!({ "key": format!("{}/{i}", ext.id), "id": ext.id, "name": ext.name, "info": a.info }));
            }
        }
        all.sort_by(|a, b| a["key"].as_str().cmp(&b["key"].as_str()));
        all
    }

    fn pass_on(&self, to: &str, worker: &str, path: &str, by: &str) -> Route {
        match self.apps().get(to) {
            Some(Running { status: Some(Status::Running { port, .. }), session: Some(session), .. }) => Route::Forward {
                port: *port,
                session: session.clone(),
                worker: worker.to_owned(),
                path: if path.starts_with('/') { path.to_owned() } else { format!("/{path}") },
                by: by.to_owned(),
            },
            _ => Route::Refuse(503, format!("{to} isn't running")),
        }
    }

    /// Passes on what an app asks of a kind that an extension adds. Both may be starting with the manager, so
    /// this waits for an extension that is.
    fn added(&self, app: &App, from: &str, name: &str, path: &str) -> Route {
        let asked = |a: &config::Added| a.from == from && a.name == name;
        let given: Vec<_> = app.added().into_iter().filter(|(a, _)| asked(a)).map(|(_, gives)| gives).collect();
        let (id, kind) = from.split_once('/').unwrap_or((from, ""));
        if given.is_empty() {
            return Route::Refuse(403, format!("{} has no binding to {name} from {from}", app.id));
        }
        self.wait(id, START, |s| *s != Status::Starting);
        let ext = self.apps().get(id).filter(|a| matches!(a.status, Some(Status::Running { .. }))).and_then(|a| a.app.clone());
        let route = match (&ext, ext.as_ref().and_then(|e| e.kinds.get(kind))) {
            (None, _) => Route::Refuse(503, format!("{name} comes from the extension {id}, which isn't running")),
            (Some(e), None) => Route::Refuse(503, format!("{} doesn't add the kind \"{kind}\"", e.name)),
            (Some(e), Some(k)) if !given.contains(&k.gives) => Route::Refuse(503, format!("{} in {} isn't what the binding to {name} says", k.name, e.name)),
            (Some(_), Some(k)) => {
                let to = k.bucket.as_ref().map(|b| build::bucket_call(b)).or(k.worker.clone()).expect("checked");
                // A bucket's requests have its name in them already.
                let path = if k.gives == Gives::Bucket { path.to_owned() } else { format!("{name}/{path}") };
                self.pass_on(id, &to, &path, &app.id)
            }
        };
        if let Route::Refuse(_, why) = &route {
            // A bucket's binding says only that something went wrong.
            self.log(&app.id, "host", why.clone());
        }
        route
    }

    /// Waits until an app's status is one of these, and gives it back.
    fn wait(&self, id: &str, limit: Duration, done: impl Fn(&Status) -> bool) -> Option<Status> {
        let end = Instant::now() + limit;
        let mut apps = self.apps();
        loop {
            let status = apps.get(id).and_then(|a| a.status.clone()).unwrap_or(Status::Stopped);
            if done(&status) {
                return Some(status);
            }
            let left = end.checked_duration_since(Instant::now())?;
            apps = self.changed.wait_timeout(apps, left).unwrap().0;
        }
    }

    fn report(self: &Arc<Self>, report: Report, state: &Path) {
        match report {
            Report::Started { id, pid } => self.apps().entry(id).or_default().pid = pid,
            Report::Listening { id, port } => {
                let _ = fs::write(state.join(&id).join("port"), port.to_string());
                let inner = self.clone();
                thread::spawn(move || inner.listening(&id, port));
            }
            Report::Log { id, source, line } => self.log(&id, &source, line),
            Report::Stopped { id, reason } => {
                {
                    let mut apps = self.apps();
                    let app = apps.entry(id.clone()).or_default();
                    (app.session, app.pid) = (None, 0);
                }
                self.set(&id, reason.map_or(Status::Stopped, |reason| Status::Failed { reason }));
            }
        }
    }
}

impl calls::Calls for Inner {
    fn route(&self, pid: u32, head: &http::Head) -> Route {
        let Some(app) = self.caller(pid) else {
            return Route::Refuse(403, "this process isn't a running app".into());
        };
        let mut parts = head.target.splitn(4, '/').skip(1);
        let (kind, name, rest) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next());
        match (kind, rest) {
            ("windows", None) if head.method == "POST" => Route::Window,
            // An app hears only about what extends it, at a point that it accepts.
            ("extensions", None) if app.accepts.iter().any(|p| p == name) => Route::Json(self.extensions(&app.id, name).into()),
            ("extensions", Some(rest)) if app.accepts.iter().any(|p| p == name) => {
                let (key, path) = rest.split_once('/').unwrap_or((rest, ""));
                let key = key.replace("%2F", "/");
                let Some((id, i)) = key.split_once('/') else {
                    return Route::Refuse(404, "there is no such extension".into());
                };
                let ext = self.apps().get(id).and_then(|a| a.app.clone());
                let added = ext.as_ref().and_then(|e| e.extends.as_ref()).filter(|e| e.app == app.id);
                match added.and_then(|e| e.adds.get(i.parse::<usize>().ok()?)).filter(|a| a.to == name) {
                    Some(a) => self.pass_on(id, &a.worker, path, &app.id),
                    None => Route::Refuse(503, "there is no such extension any more".into()),
                }
            }
            // An extension reaches only what the app that it extends offers.
            ("offered", Some(path)) => {
                let Some(extends) = &app.extends else {
                    return Route::Refuse(403, "this app extends nothing".into());
                };
                let Some(to) = self.apps().get(&extends.app).and_then(|a| a.app.clone()) else {
                    return Route::Refuse(503, format!("{} isn't running", extends.app));
                };
                match to.offers.get(name) {
                    Some(worker) => self.pass_on(&extends.app, worker, path, &app.id),
                    None => Route::Refuse(403, format!("{} doesn't offer {name}", extends.app)),
                }
            }
            // An app reaches only what it has a binding to, by the name in that binding.
            ("added", Some(rest)) => {
                let mut parts = rest.splitn(3, '/');
                let (kind, what, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
                self.added(&app, &format!("{name}/{kind}"), what, path)
            }
            _ => Route::Refuse(404, "no such call".into()),
        }
    }

    fn window(&self, pid: u32, call: WindowCall) -> Result<Value, String> {
        let app = self.caller(pid).ok_or("this process isn't a running app")?;
        match self.windows.get() {
            Some(windows) => windows(&app, call),
            None => Ok(call.without_windows()),
        }
    }
}

impl Host {
    /// `state` holds every app's data. Only one host at a time can use it.
    pub fn new(tools: Tools, state: &Path, on_event: impl Fn(Event) + Send + Sync + 'static) -> Result<Self, String> {
        fs::create_dir_all(state).map_err(|e| format!("{}: {e}", state.display()))?;
        let state = state.canonicalize().map_err(|e| e.to_string())?;
        let sockets = socket_dir()?;
        let socket = sockets.join("host.sock");
        let listener = UnixListener::bind(&socket).map_err(|e| format!("{}: {e}", socket.display()))?;
        let mut supervisor = Command::new(env::current_exe().map_err(|e| e.to_string())?)
            .arg(SUPERVISE)
            .arg(&state)
            .arg(&sockets)
            // Ctrl-C in a terminal reaches only the app. The supervisor then sees its stdin close.
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut reports = BufReader::new(supervisor.stdout.take().unwrap());
        let mut first = String::new();
        reports.read_line(&mut first).map_err(|e| e.to_string())?;
        if first.trim() != "ready" {
            let _ = supervisor.wait();
            return Err(format!("another copy is already running with the data in {}", state.display()));
        }
        let inner = Arc::new(Inner {
            apps: Mutex::default(),
            changed: Condvar::new(),
            orders: Mutex::new(supervisor.stdin.take()),
            on_event: Box::new(on_event),
            windows: OnceLock::new(),
        });
        calls::serve(listener, inner.clone());
        let (to, at) = (inner.clone(), state.clone());
        thread::spawn(move || {
            for line in reports.lines().map_while(Result::ok) {
                if let Ok(report) = serde_json::from_str(&line) {
                    to.report(report, &at);
                }
            }
        });
        Ok(Self { inner, supervisor: Mutex::new(supervisor), tools, state, socket })
    }

    /// Says who carries out what workers ask of their app's windows. Only the first call counts.
    pub fn on_windows(&self, handler: impl Fn(&App, WindowCall) -> Result<Value, String> + Send + Sync + 'static) {
        let _ = self.inner.windows.set(Box::new(handler));
    }

    /// The app as it was when it last started.
    pub fn app(&self, id: &str) -> Option<Arc<App>> {
        self.inner.apps().get(id)?.app.clone()
    }

    /// Builds the app in `dir`, starts it and waits until it answers. Gives back its id.
    pub fn start(&self, dir: &Path) -> Result<String, String> {
        self.run(dir, None)
    }

    /// Starts a published app: what `package::write` made, with its native programs in `programs`.
    pub fn start_published(&self, dir: &Path, programs: &Path) -> Result<String, String> {
        self.run(dir, Some(programs))
    }

    fn run(&self, dir: &Path, programs: Option<&Path>) -> Result<String, String> {
        let dir = dir.canonicalize().map_err(|e| format!("{}: {e}", dir.display()))?;
        let app = App::load(&dir)?;
        let id = app.id.clone();
        {
            let mut apps = self.inner.apps();
            let running = apps.entry(id.clone()).or_default();
            if matches!(running.status, Some(Status::Starting | Status::Running { .. } | Status::Stopping)) {
                return Err(format!("{id} is already running"));
            }
            running.status = Some(Status::Starting);
            running.app = Some(Arc::new(app.clone()));
        }
        self.inner.set(&id, Status::Starting);
        let spec = self.prepare(&app, &dir, programs).and_then(|spec| self.inner.order(&Order::Start(Box::new(spec))));
        if let Err(reason) = spec {
            self.inner.log(&id, "host", reason.clone());
            self.inner.set(&id, Status::Failed { reason: reason.clone() });
            return Err(reason);
        }
        match self.inner.wait(&id, START, |s| *s != Status::Starting) {
            Some(Status::Running { .. }) => Ok(id),
            Some(Status::Failed { reason }) => Err(reason),
            Some(_) => Err("it was stopped while starting".into()),
            None => {
                self.stop(&id);
                Err("it didn't start in time".into())
            }
        }
    }

    fn prepare(&self, app: &App, dir: &Path, programs: Option<&Path>) -> Result<Spec, String> {
        let state = self.state.join(&app.id);
        let mut services: std::collections::BTreeMap<_, _> = app.services.iter().map(|(name, s)| (name.clone(), s.command.clone())).collect();
        let config = match programs {
            None => build::build(app, dir, &state.join("build"), &self.tools.esbuild)?,
            Some(programs) => {
                fs::create_dir_all(&state).map_err(|e| format!("{}: {e}", state.display()))?;
                for command in services.values_mut() {
                    command[0] = programs.join(&command[0]).to_string_lossy().into_owned();
                }
                dir.join(package::BUILD).join(build::CONFIG)
            }
        };
        let token = random_hex()?;
        let mut vars = std::collections::BTreeMap::new();
        for name in app.secrets() {
            let value = secrets::get(&app.id, &name).map_err(|e| {
                // Which one it was is for the app's own log.
                self.inner.log(&app.id, "host", e);
                "its secrets can't be read. Its log says why"
            })?;
            match value {
                Some(value) => drop(vars.insert(build::secret_variable(&name), value)),
                None => self.inner.log(&app.id, "host", format!("the secret {name} isn't set, so workers get null for it")),
            }
        }
        vars.insert("HOST_TOKEN".into(), token.clone());
        self.inner.apps().get_mut(&app.id).unwrap().token = token;
        Ok(Spec {
            id: app.id.clone(),
            workerd: self.tools.workerd.clone(),
            config,
            port: choose_port(&state, app.port)?,
            state,
            sockets: socket_dir()?,
            host: app.calls_host().then(|| self.socket.clone()),
            cwd: dir.to_owned(),
            services,
            has_objects: app.workers.values().any(|w| !w.objects.is_empty()),
            has_buckets: !app.buckets().is_empty(),
            experimental: !app.buckets().is_empty() || app.added().iter().any(|(_, gives)| *gives == Gives::Bucket),
            env: vars,
        })
    }

    /// Stops an app and waits for it. The other apps go on as they were.
    pub fn stop(&self, id: &str) {
        if !matches!(self.status(id), Status::Starting | Status::Running { .. } | Status::Stopping) {
            return;
        }
        self.inner.set(id, Status::Stopping);
        if self.inner.order(&Order::Stop { id: id.to_owned() }).is_ok() {
            self.inner.wait(id, START, |s| matches!(s, Status::Stopped | Status::Failed { .. }));
        }
    }

    pub fn status(&self, id: &str) -> Status {
        self.inner.apps().get(id).and_then(|a| a.status.clone()).unwrap_or(Status::Stopped)
    }

    pub fn logs(&self, id: &str) -> Vec<LogLine> {
        self.inner.apps().get(id).map(|a| a.logs.iter().cloned().collect()).unwrap_or_default()
    }

    /// The address that opens a window on `path`. It holds the session, so give it to a webview only.
    pub fn window_url(&self, id: &str, path: &str) -> Result<String, String> {
        let (port, path) = self.way_in(id, path)?;
        Ok(format!("http://127.0.0.1:{port}{path}"))
    }

    /// The port of a running app, and the path there that lets a browser in and leads it on to `path`.
    /// It holds the session.
    pub fn way_in(&self, id: &str, path: &str) -> Result<(u16, String), String> {
        let Status::Running { port, .. } = self.status(id) else {
            return Err(format!("{id} isn't running"));
        };
        let apps = self.inner.apps();
        let session = apps.get(id).and_then(|a| a.session.as_ref()).ok_or_else(|| format!("{id} isn't running"))?;
        Ok((port, format!("/.host/open?session={session}&to={}", encode(path))))
    }

    /// An app's own folder of data. Its Durable Objects are in `objects`, and
    /// each of its buckets has a folder in `buckets`.
    pub fn state_dir(&self, id: &str) -> PathBuf {
        self.state.join(id)
    }

    /// The memory of each running app's workerd, in bytes, as the system counts it. Pages of the
    /// workerd program itself are shared between them but counted for each.
    pub fn memory(&self) -> HashMap<String, u64> {
        let running = self.inner.apps();
        let pids: HashMap<u32, String> = running.iter().filter_map(|(id, a)| if let Some(Status::Running { pid, .. }) = a.status { Some((pid, id.clone())) } else { None }).collect();
        drop(running);
        if pids.is_empty() { HashMap::new() } else { resident(pids) }
    }

    /// Stops everything and waits for it.
    pub fn close(&self) {
        drop(self.inner.orders.lock().unwrap().take());
        let _ = self.supervisor.lock().unwrap().wait();
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(target_os = "linux")]
fn resident(pids: HashMap<u32, String>) -> HashMap<String, u64> {
    // From the kernel, since a small container may have no ps.
    let bytes = |pid| fs::read_to_string(format!("/proc/{pid}/status")).ok()?.lines().find_map(|l| l.strip_prefix("VmRSS:")?.trim().strip_suffix(" kB")?.parse::<u64>().ok());
    pids.into_iter().filter_map(|(pid, id)| Some((id, bytes(pid)? * 1024))).collect()
}

#[cfg(not(target_os = "linux"))]
fn resident(mut pids: HashMap<u32, String>) -> HashMap<String, u64> {
    let list = pids.keys().map(u32::to_string).collect::<Vec<_>>().join(",");
    let Ok(out) = Command::new("ps").args(["-o", "pid=,rss=", "-p", &list]).output() else {
        return HashMap::new();
    };
    let lines = String::from_utf8_lossy(&out.stdout).into_owned();
    lines
        .lines()
        .filter_map(|l| {
            let (pid, rss) = l.trim().split_once(char::is_whitespace)?;
            Some((pids.remove(&pid.parse().ok()?)?, rss.trim().parse::<u64>().ok()? * 1024))
        })
        .collect()
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

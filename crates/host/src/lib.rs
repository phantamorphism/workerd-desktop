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
mod classes;
mod clock;
pub mod cloudflare;
pub mod config;
pub mod connections;
mod cron;
mod engine;
mod folders;
pub mod http;
mod jobs;
pub mod keeper;
pub mod native;
pub mod package;
pub mod packages;
pub mod programs;
mod reach;
pub mod secrets;
mod service;
mod sftp;
pub mod sites;
mod supervisor;
mod swap;
pub mod tend;
pub mod versions;
mod waits;

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixListener;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use std::{env, thread};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use calls::Route;
use config::Gives;
pub use calls::WindowCall;
pub use classes::{Class, Now};
use clock::{Clock, Run};
pub use clock::{Ran, Shown as Schedule};
pub use config::App;
use engine::Engine;
pub use engine::{Box as ContainerShown, Built, Image as ImageShown, Kept, Shown as Containers};
pub use folders::{Chosen, FolderAt};
pub use native::Press;
use jobs::Jobs;
pub use jobs::{Run as JobRun, Shown as JobShown, State as JobState};
pub use supervisor::touch;
pub use swap::{Replaced, STAYS};
use service::{At, Task};
use supervisor::{Order, Report, Spec};
use waits::Wait;
pub use waits::{KEPT, Ready, StopsFor, Waiting, Work};

const SUPERVISE: &str = "--cell-host-supervise";
/// What starting an app says when someone told it to stop meanwhile.
pub const STOPPED: &str = "it was stopped while starting";
const START: Duration = Duration::from_secs(30);
const LOG_LINES: usize = 2000;
/// The longest pause before an app that fell over starts again. The first is a second, and each one after it is
/// twice the one before, until the app has stayed up for as long as this.
const LONGEST_PAUSE: Duration = Duration::from_secs(5 * 60);
/// How long a worker has for one scheduled run, as on Cloudflare.
const RUN: Duration = Duration::from_secs(15 * 60);
/// How often to look at the time when nothing is due. A computer that wakes up is noticed within this.
const LOOK: Duration = Duration::from_secs(30);

/// Call this first in `main`. In the supervisor process it doesn't return.
pub fn init() {
    let mut args = env::args_os().skip(1);
    let role = args.next();
    if jobs::is_keeper(role.as_deref()) {
        jobs::keep();
        std::process::exit(0);
    }
    if service::is_keeper(role.as_deref()) {
        service::keep();
        std::process::exit(0);
    }
    if keeper::is_keeper(role.as_deref()) {
        listen_to_signals();
        keeper::keep(args);
        std::process::exit(0);
    }
    if role.as_deref() == Some(OsStr::new(tend::TEND)) {
        std::process::exit(tend::keep(args).into());
    }
    if role.as_deref() != Some(OsStr::new(SUPERVISE)) {
        return;
    }
    listen_to_signals();
    let state = PathBuf::from(args.next().expect("a state folder"));
    let sockets = PathBuf::from(args.next().expect("a folder for sockets"));
    if let Err(e) = supervisor::supervise(&state, &sockets) {
        eprintln!("{e}");
        std::process::exit(1);
    }
    std::process::exit(0);
}

/// A program that waits for signals in a thread of its own holds them back elsewhere, and its children start
/// like that. What runs from here has to hear SIGTERM.
fn listen_to_signals() {
    // SAFETY: plain system calls on a set that lives here, with no other thread yet.
    unsafe {
        let mut none = std::mem::zeroed();
        libc::sigemptyset(&raw mut none);
        libc::pthread_sigmask(libc::SIG_SETMASK, &raw const none, std::ptr::null_mut());
    }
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
    Failed {
        reason: String,
        /// When it starts again by itself, in milliseconds since 1970.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        again: Option<i64>,
    },
}

impl Status {
    fn failed(reason: String) -> Self {
        Self::Failed { reason, again: None }
    }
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
    /// A scheduled run of this app started or ended.
    Schedules { id: String },
    /// Something about this app's containers is different, such as an image that's ready.
    Containers { id: String },
    /// This app changed its menus or its icon in the tray. See `Host::menus`.
    Menus { id: String },
    /// An app that's about to stop is in the middle of something, or no longer. See `Host::waiting`.
    Waiting,
}

/// What an app that runs was made of, to tell when someone saves another version of that.
#[derive(Debug, Clone)]
pub struct Sources {
    /// Its process, which is another one after each start.
    pub pid: u32,
    /// When it began to be made.
    pub began: SystemTime,
    /// The files of its own that are in its workers.
    pub files: Vec<PathBuf>,
    /// The app, as its app.json said it then.
    pub app: Arc<App>,
}

/// What to start, and on what terms.
#[derive(Debug, Clone, Default)]
pub struct Start {
    /// The app's folder.
    pub dir: PathBuf,
    /// The folder with its native programs, for a published app.
    pub programs: Option<PathBuf>,
    /// The folder that all of its code has to be in, for an app that someone else wrote.
    pub within: Option<PathBuf>,
    /// Whether it counts as started only once its first window's page has an answer that isn't an error. Until then
    /// no schedule of it runs. For a new version, which may have to give way to the old one.
    pub proves: bool,
    /// What it may not ask of other apps, although it has a binding to it, as in that binding.
    pub silent: BTreeSet<String>,
    /// Addresses in the house that it uses in place of those in its bindings.
    pub moved: BTreeMap<String, String>,
}

#[derive(Default)]
struct Running {
    status: Option<Status>,
    app: Option<Arc<App>>,
    pid: u32,
    token: String,
    /// What Cell's own part of its workers' way out says to get the key of a linked account.
    asks_keys: String,
    /// What gets the host and the app's windows past its gate, for this launch.
    session: Option<String>,
    logs: VecDeque<LogLine>,
    lines: u64,
    /// How it last started.
    from: Option<Start>,
    /// What it was made of.
    sources: Option<Sources>,
    /// Why it was told to stop, when it wasn't by someone who wanted that.
    refused: Option<String>,
    /// Counts starts and stops, so that whoever waits to start it again can tell that someone else did something.
    turn: u64,
    up_since: Option<Instant>,
    /// How often in a row it fell over.
    falls: u32,
    /// Whether someone holds it: how far that is while it runs, or that it can't start while it's stopped.
    hold: Option<Hold>,
    wait: Wait,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Hold {
    Asked,
    Still,
    /// It's stopped, and waits with starting.
    Off,
    /// It isn't still, or not any more.
    Broken,
}

struct Inner {
    apps: Mutex<HashMap<String, Running>>,
    changed: Condvar,
    orders: Mutex<Option<ChildStdin>>,
    on_event: Box<dyn Fn(Event) + Send + Sync>,
    windows: OnceLock<Box<WindowHandler>>,
    connections: OnceLock<Box<ConnectionHandler>>,
    folders: OnceLock<Box<FolderHandler>>,
    native: OnceLock<Box<dyn native::Native>>,
    desk: native::Desk,
    /// To other computers that have such folders.
    lines: sftp::Lines,
    clock: Clock,
    jobs: Arc<Jobs>,
    engine: Arc<Engine>,
    /// Whoever notes which class has which data, or deletes some.
    classes: Mutex<()>,
    /// Wakes the thread that looks at the clock.
    look: (Mutex<bool>, Condvar),
    closing: AtomicBool,
    tools: Tools,
    state: PathBuf,
    socket: PathBuf,
}

type WindowHandler = dyn Fn(&App, WindowCall) -> Result<Value, String> + Send + Sync;
/// Gives an app, by its id, the key of an account at a service, or says why it doesn't get that.
type ConnectionHandler = dyn Fn(&str, &str) -> Result<String, String> + Send + Sync;
type FolderHandler = dyn Fn(&str, &str) -> Option<Chosen> + Send + Sync;

/// An app that's held still. Nothing of its data changes until this goes, whether it runs or not.
pub struct Held {
    inner: Arc<Inner>,
    id: String,
    over: bool,
    /// The lock on its data, when it doesn't run.
    _lock: Option<File>,
}

impl Held {
    /// Whether the app runs, and only waits.
    pub fn runs(&self) -> bool {
        self.inner.apps().get(&self.id).is_some_and(|a| a.hold != Some(Hold::Off))
    }

    /// Lets the app go on. It's an error when it did that by itself meanwhile, or stopped: what was read then may
    /// not fit together.
    pub fn release(mut self) -> Result<(), String> {
        self.let_go()
    }

    fn let_go(&mut self) -> Result<(), String> {
        if std::mem::replace(&mut self.over, true) {
            return Ok(());
        }
        let inner = &self.inner;
        let thawed = inner.engine.freeze(&self.id, false);
        // Apart from the match, which would keep the lock.
        let hold = inner.apps().get(&self.id).and_then(|a| a.hold);
        let still = match hold {
            Some(Hold::Off) => true,
            Some(Hold::Still) => {
                let asked = inner.order(&Order::Release { id: self.id.clone() }).is_ok();
                asked && inner.held(&self.id, |h| h != Hold::Still) == Some(Hold::Asked)
            }
            _ => false,
        };
        if let Some(app) = inner.apps().get_mut(&self.id) {
            app.hold = None;
        }
        inner.changed.notify_all();
        if still { thawed } else { Err(format!("{} stopped, or went on too soon", self.id)) }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.let_go();
    }
}

/// Runs apps side by side. Dropping it stops them all.
pub struct Host {
    inner: Arc<Inner>,
    supervisor: Mutex<Child>,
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

/// Where everything of Cell's is kept, unless the environment says otherwise.
pub fn data_folder() -> Result<PathBuf, String> {
    if let Some(dir) = env::var_os("CELL_DATA") {
        return std::path::absolute(dir).map_err(|e| e.to_string());
    }
    let home = home()?;
    let usual = if cfg!(target_os = "macos") { home.join("Library/Application Support") } else { home.join(".local/share") };
    let named = env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|dir| cfg!(target_os = "linux") && dir.is_absolute());
    Ok(named.unwrap_or(usual).join("cell"))
}

pub fn home() -> Result<PathBuf, String> {
    env::home_dir().filter(|dir| dir.is_absolute()).ok_or_else(|| "there is no home folder. Name one for the data in CELL_DATA".into())
}

/// Fills in what a server is told at its start.
fn server(name: &str, s: &config::Service, dir: &Path, state: &Path, sockets: &Path, key: &str) -> Result<Task, String> {
    let data = state.join("services").join(name);
    let at = if s.command.iter().chain(s.env.values()).any(|part| part.contains("{port}")) {
        // It's free again when this returns, for the server to take.
        At::Port(TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port())
    } else {
        At::Socket(supervisor::socket_path(sockets, name))
    };
    let (socket, port) = match &at {
        At::Socket(path) => (path.to_string_lossy().into_owned(), String::new()),
        At::Port(port) => (String::new(), port.to_string()),
    };
    let texts = [("{socket}", socket), ("{port}", port), ("{data}", data.to_string_lossy().into_owned()), ("{key}", key.to_owned()), ("{app}", dir.to_string_lossy().into_owned())];
    let fill = |part: &String| texts.iter().fold(part.clone(), |part, (name, text)| part.replace(name, text));
    let folders = s.command.iter().filter(|part| part.starts_with("{data}/") && part.ends_with('/')).map(|part| fill(part).into()).collect();
    let mut command: Vec<_> = s.command.iter().map(fill).collect();
    // "./server" is in the app's folder; a bare name is looked up as usual.
    if Path::new(&command[0]).components().count() > 1 {
        command[0] = dir.join(&command[0]).to_string_lossy().into_owned();
    }
    let env = s.env.iter().map(|(name, value)| (name.clone(), fill(value))).collect();
    Ok(Task { command, env, at, data, folders })
}

/// Asks an app's gate for something, with the session once there is one.
fn get(port: u16, path: &str, session: &str, patience: Duration) -> std::io::Result<(u16, String)> {
    ask(port, "GET", path, session, "", patience)
}

fn ask(port: u16, method: &str, path: &str, session: &str, body: &str, patience: Duration) -> std::io::Result<(u16, String)> {
    let mut s = TcpStream::connect(("127.0.0.1", port))?;
    s.set_read_timeout(Some(patience))?;
    // To workerd even a length of 0 is a body, which a GET can't have.
    let length = if method == "GET" { String::new() } else { format!("Content-Length: {}\r\n", body.len()) };
    write!(s, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nhost-session: {session}\r\n{length}Connection: close\r\n\r\n{body}")?;
    let mut answer = String::new();
    s.read_to_string(&mut answer)?;
    let status = answer.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    Ok((status, answer.split_once("\r\n\r\n").map_or("", |(_, body)| body).to_owned()))
}

/// What an app's first window gets: the status, and nothing of the page.
fn first_page(app: &App, port: u16, session: &str) -> Result<u16, String> {
    let path = app.windows.values().find(|w| w.open).or_else(|| app.windows.values().next()).map_or("/", |w| w.path.as_str());
    let ask = || -> std::io::Result<String> {
        let mut s = TcpStream::connect(("127.0.0.1", port))?;
        s.set_read_timeout(Some(START / 2))?;
        write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nCookie: host-session={session}\r\nConnection: close\r\n\r\n")?;
        let mut first = String::new();
        BufReader::new(s).read_line(&mut first)?;
        Ok(first)
    };
    let said = ask().map_err(|e| format!("its page {path} doesn't answer: {e}"))?;
    said.split(' ').nth(1).and_then(|s| s.parse().ok()).ok_or_else(|| format!("its page {path} doesn't answer"))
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

    fn listening(self: &Arc<Self>, id: &str, port: u16) {
        let (pid, token) = {
            let mut apps = self.apps();
            let app = apps.entry(id.to_owned()).or_default();
            (app.pid, std::mem::take(&mut app.token))
        };
        match get(port, &format!("/.host/session?token={token}"), "", Duration::from_secs(10)) {
            Ok((200, session)) => self.apps().get_mut(id).unwrap().session = Some(session),
            other => {
                let _ = self.order(&Order::Stop { id: id.to_owned() });
                return self.log(id, "host", format!("the app's gate didn't answer: {other:?}"));
            }
        }
        let (app, proves, session) = {
            let apps = self.apps();
            let it = &apps[id];
            (it.app.clone(), it.from.as_ref().is_some_and(|f| f.proves), it.session.clone().unwrap_or_default())
        };
        if let Some(app) = app.filter(|app| proves && !app.windows.is_empty()) {
            let refused = match first_page(&app, port, &session) {
                Ok(status) if status < 500 => None,
                Ok(status) => Some(format!("its first page answers with the error {status}")),
                Err(e) => Some(e),
            };
            if let Some(why) = refused {
                self.log(id, "host", why.clone());
                {
                    let mut apps = self.apps();
                    let it = apps.get_mut(id).unwrap();
                    // Someone may have stopped it meanwhile, and then that's why.
                    if it.status == Some(Status::Starting) {
                        it.refused = Some(why);
                    }
                }
                let _ = self.order(&Order::Stop { id: id.to_owned() });
                return;
            }
        }
        // It may have been told to stop meanwhile.
        let app = {
            let mut apps = self.apps();
            let it = apps.get_mut(id).unwrap();
            if it.status != Some(Status::Starting) {
                return;
            }
            it.up_since = Some(Instant::now());
            it.app.clone()
        };
        if let Some(app) = &app {
            self.clock.follow(app, &self.state.join(id), clock::now());
        }
        self.set(id, Status::Running { pid, port });
        let from = self.apps().get(id).and_then(|a| a.from.clone());
        if let (Some(app), Some(Start { dir, programs, .. })) = (&app, from) {
            self.jobs.follow(app, programs.as_deref().unwrap_or(&dir), &self.state.join(id));
        }
        self.look();
        self.wake_queues(id, None);
        // Those that follow its topics may have been waiting for it.
        self.published(id, None);
    }

    /// An app's port and session, while it runs.
    fn way_to(&self, id: &str) -> Option<(u16, String)> {
        match self.apps().get(id) {
            Some(Running { status: Some(Status::Running { port, .. }), session: Some(session), .. }) => Some((*port, session.clone())),
            _ => None,
        }
    }

    /// Asks the part of an app that has its queues.
    fn ask_queues(&self, id: &str, what: &str) -> Result<Value, String> {
        let (port, session) = self.way_to(id).ok_or("start the app first")?;
        match get(port, &format!("/.host/queues/{what}"), &session, Duration::from_secs(30)) {
            Ok((200, said)) => serde_json::from_str(&said).map_err(|e| e.to_string()),
            Ok((_, why)) => Err(why),
            Err(e) => Err(format!("its queues don't answer: {e}")),
        }
    }

    /// Puts a message of the host's own in one of an app's queues.
    fn send(&self, id: &str, queue: &str, what: &Value) -> Result<(), String> {
        let (port, session) = self.way_to(id).ok_or("the app isn't running")?;
        match ask(port, "POST", &format!("/.host/queues/send?queue={}", encode(queue)), &session, &what.to_string(), Duration::from_secs(30)) {
            Ok((200, said)) => match serde_json::from_str::<Value>(&said).ok().and_then(|v| v["full"].as_str().map(str::to_owned)) {
                Some(full) => Err(full),
                None => Ok(()),
            },
            Ok((_, why)) => Err(why),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Has an app's queues look at what's due: all of them, or those that follow a topic of another app.
    fn wake_queues(self: &Arc<Self>, id: &str, topic: Option<String>) {
        if self.apps().get(id).and_then(|a| a.app.clone()).is_none_or(|app| app.queues.is_empty()) {
            return;
        }
        let (inner, id) = (self.clone(), id.to_owned());
        thread::spawn(move || {
            let what = topic.map_or("wake".into(), |t| format!("wake?topic={}", encode(&t)));
            // An app that stopped meanwhile looks when it starts.
            if let Err(e) = inner.ask_queues(&id, &what)
                && inner.way_to(&id).is_some()
            {
                inner.log(&id, "host", e);
            }
        });
    }

    /// Tells every app that follows a topic of this one that there may be something new. With no topic, any of them.
    fn published(self: &Arc<Self>, by: &str, topic: Option<&str>) {
        let apps: Vec<_> = self.apps().values().filter(|a| matches!(a.status, Some(Status::Running { .. }))).filter_map(|a| a.app.clone()).collect();
        for app in apps {
            for (_, name) in app.follows().into_iter().filter(|(id, name)| *id == by && topic.is_none_or(|t| t == *name)) {
                self.wake_queues(&app.id, Some(format!("{by}/{name}")));
            }
        }
    }

    fn look(&self) {
        *self.look.0.lock().unwrap() = true;
        self.look.1.notify_all();
    }

    /// Starts what the clock says, until the host closes.
    fn watch_clock(self: &Arc<Self>) {
        let mut last = (clock::now(), Instant::now());
        while !self.closing.load(Ordering::SeqCst) {
            let now = clock::now();
            // More time went by than this program saw: the computer slept, and timers in the apps are behind.
            if now - last.0 > last.1.elapsed().as_millis() as i64 + 2000 {
                let up: Vec<_> = self.apps().keys().cloned().collect();
                up.iter().for_each(|id| self.wake_queues(id, None));
            }
            last = (now, Instant::now());
            let (runs, wake) = self.clock.due(now);
            for run in runs {
                self.carry_out(run);
            }
            let left = Duration::from_millis(wake.saturating_sub(clock::now()).max(0) as u64).min(LOOK);
            let told = self.look.0.lock().unwrap();
            let (mut told, _) = self.look.1.wait_timeout_while(told, left, |told| !*told).unwrap();
            *told = false;
        }
    }

    /// Calls a worker's `scheduled()`, in a thread of its own.
    fn carry_out(self: &Arc<Self>, run: Run) {
        let inner = self.clone();
        thread::spawn(move || {
            (inner.on_event)(Event::Schedules { id: run.app.clone() });
            let (failed, again) = inner.scheduled(&run);
            let why = failed.clone();
            let again = inner.clock.ended(&run, clock::now(), failed, again);
            if let Some(why) = why {
                let next = again.map_or(String::new(), |ms| format!(". It's tried again in {} s", ms / 1000));
                inner.log(&run.app, "host", format!("the schedule {} of {} failed: {why}{next}", run.cron, run.worker));
            }
            (inner.on_event)(Event::Schedules { id: run.app.clone() });
            inner.look();
        });
    }

    /// Why a run failed, if it did, and whether the worker lets it be tried again.
    fn scheduled(&self, run: &Run) -> (Option<String>, bool) {
        let Some(to) = self.way_to(&run.app) else { return (Some("the app isn't running".into()), true) };
        let path = format!("/.host/scheduled?worker={}&cron={}&time={}", run.worker, encode(&run.cron), run.scheduled);
        match get(to.0, &path, &to.1, RUN) {
            Ok((200, said)) => {
                let said: Value = serde_json::from_str(&said).unwrap_or_default();
                let failed = (said["outcome"] != "ok").then(|| match said["outcome"].as_str() {
                    Some("exception") | None => "the worker threw an error".into(),
                    Some(other) => other.to_owned(),
                });
                (failed, said["noRetry"] != true)
            }
            Ok((_, why)) => (Some(why), true),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => (Some("it took longer than 15 minutes".into()), true),
            Err(_) => (Some("the app stopped".into()), true),
        }
    }

    /// The folder that an app started from.
    fn dir_of(&self, id: &str) -> Option<PathBuf> {
        self.apps().get(id)?.from.as_ref().map(|f| f.dir.clone())
    }

    /// Takes away what a stopped app had on the desktop.
    fn put_away(&self, id: &str) {
        let (notes, app) = (self.desk.leave(id), self.apps().get(id).and_then(|a| a.app.clone()));
        if let (Some(native), Some(app)) = (self.native.get(), app) {
            notes.iter().for_each(|note| native.remove(&app, note));
        }
    }

    /// Tells an app what someone pressed. That may take as long as the app likes, and what goes wrong is in its log.
    fn press(self: &Arc<Self>, id: &str, press: Press) -> Result<(), String> {
        let app = self.way_to(id).and_then(|_| self.apps().get(id)?.app.clone()).ok_or_else(|| format!("{id} isn't running"))?;
        let dir = self.dir_of(id).unwrap_or_default();
        let (mut press, mut brings) = (press, None);
        match &mut press {
            Press::Notification { id: note, button, data } => {
                let note = self.desk.pressed(id, note, button.as_deref())?;
                // It may also show somewhere else.
                if let Some(native) = self.native.get() {
                    native.remove(&app, &note.id);
                }
                data.clone_from(&note.data);
                brings = button.is_none().then_some(note);
            }
            other if self.desk.shown(&app, &dir).is_some_and(|s| s.has(other)) => {}
            _ => return Err("the app doesn't have that in its menus any more".into()),
        }
        let inner = self.clone();
        let id = id.to_owned();
        thread::spawn(move || {
            if let Some(note) = brings {
                inner.bring(&app, &note);
            }
            let Some((port, session)) = inner.way_to(&id) else { return };
            let what = serde_json::to_string(&press).unwrap_or_default();
            let wrong = match ask(port, "POST", "/.host/pressed", &session, &what, RUN) {
                Ok((200, said)) => serde_json::from_str::<Option<String>>(&said).ok().flatten(),
                Ok((_, why)) => Some(why),
                // It stopped meanwhile.
                Err(_) => None,
            };
            if let Some(why) = wrong {
                inner.log(&id, "host", format!("someone pressed {}, and {} didn't take it: {why}", match &press {
                    Press::Notification { .. } => "a notification",
                    Press::Menu { .. } => "a menu",
                    Press::Tray { .. } => "its icon's menu",
                }, app.entry()));
            }
        });
        Ok(())
    }

    /// Someone pressed a notification, and wants to see what it's about.
    fn bring(&self, app: &App, note: &native::Note) {
        let usual = app.windows.iter().find(|(_, w)| w.open).or_else(|| app.windows.iter().next()).map(|(name, _)| name.clone());
        let name = note.window.clone().or(usual);
        if let (Some(windows), Some(name)) = (self.windows.get(), &name) {
            let call = WindowCall::Open { name: name.clone(), path: note.path.clone(), title: None, width: None, height: None };
            match windows(app, call) {
                Ok(Value::Bool(true)) => return,
                Ok(_) => {}
                Err(e) => return self.log(&app.id, "host", format!("the window {name} doesn't open for a notification: {e}")),
            }
        }
        if let Some(native) = self.native.get() {
            native.come(app, name.as_deref(), note);
        }
    }

    /// Starts an app again that fell over, after a pause.
    fn start_again(self: &Arc<Self>, id: String, reason: String) {
        let (turn, pause) = {
            let mut apps = self.apps();
            let app = apps.entry(id.clone()).or_default();
            if app.up_since.take().is_some_and(|since| since.elapsed() >= LONGEST_PAUSE) {
                app.falls = 0;
            }
            let pause = Duration::from_secs(1 << app.falls.min(20)).min(LONGEST_PAUSE);
            app.falls += 1;
            (app.turn, pause)
        };
        self.set(&id, Status::Failed { reason, again: Some(clock::now() + pause.as_millis() as i64) });
        self.log(&id, "host", format!("it starts again in {} s", pause.as_secs()));
        let inner = self.clone();
        thread::spawn(move || {
            let end = Instant::now() + pause;
            let ours = |inner: &Self, turn| !inner.closing.load(Ordering::SeqCst) && inner.apps()[&id].turn == turn;
            let mut apps = inner.apps();
            while let Some(left) = end.checked_duration_since(Instant::now()) {
                if apps[&id].turn != turn || inner.closing.load(Ordering::SeqCst) {
                    return;
                }
                apps = inner.changed.wait_timeout(apps, left).unwrap().0;
            }
            let from = apps[&id].from.clone();
            drop(apps);
            let Some(from) = from.filter(|_| ours(&inner, turn)) else { return };
            if let Err(reason) = inner.run(&Start { proves: false, ..from }, Some(turn))
                && ours(&inner, turn + 1)
            {
                inner.start_again(id, reason);
            }
        });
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
        match self.way_to(to) {
            Some((port, session)) => Route::Forward {
                port,
                session,
                worker: worker.to_owned(),
                path: if path.starts_with('/') { path.to_owned() } else { format!("/{path}") },
                by: by.to_owned(),
            },
            None => Route::Refuse(503, format!("{to} isn't running")),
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

    fn ask_app(&self, app: &App, to: &str, what: &str, path: &str) -> Route {
        if !app.asks().contains(&(to, what)) {
            return Route::Refuse(403, format!("{} has no binding to {to}/{what}", app.id));
        }
        if self.apps().get(&app.id).and_then(|a| a.from.as_ref()).is_some_and(|f| f.silent.contains(&format!("{to}/{what}"))) {
            return Route::Refuse(403, format!("someone switched off in Cell that {} asks {to} for {what}", app.id));
        }
        // It may be starting with the manager.
        self.wait(to, START, |s| *s != Status::Starting);
        let Some(by) = self.way_to(to).and_then(|_| self.apps().get(to)?.app.clone()) else {
            return Route::Refuse(503, format!("{to} isn't running"));
        };
        match by.offers.get(what).filter(|o| o.is_shared()) {
            Some(offer) => self.pass_on(to, offer.worker(), path, &app.id),
            None => Route::Refuse(403, format!("{to} doesn't offer {what} to other apps")),
        }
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

    /// Waits until the hold on an app is one of these. Nothing if that takes too long.
    fn held(&self, id: &str, done: impl Fn(Hold) -> bool) -> Option<Hold> {
        let end = Instant::now() + START;
        let mut apps = self.apps();
        loop {
            let hold = apps.get(id).and_then(|a| a.hold).unwrap_or(Hold::Broken);
            if done(hold) {
                return Some(hold);
            }
            let left = end.checked_duration_since(Instant::now())?;
            apps = self.changed.wait_timeout(apps, left).unwrap().0;
        }
    }

    fn hold(self: &Arc<Self>, id: &str) -> Result<Held, String> {
        let end = Instant::now() + START * 2;
        let mut apps = self.apps();
        // One that's on its way up or down gets there first, and so does whoever else holds it.
        let runs = loop {
            let app = apps.entry(id.to_owned()).or_default();
            let moves = matches!(app.status, Some(Status::Starting | Status::Stopping));
            if !moves && app.hold.is_none() {
                let runs = matches!(app.status, Some(Status::Running { .. }));
                app.hold = Some(if runs { Hold::Asked } else { Hold::Off });
                break runs;
            }
            let left = end.checked_duration_since(Instant::now()).ok_or_else(|| format!("{id} is busy"))?;
            apps = self.changed.wait_timeout(apps, left).unwrap().0;
        };
        drop(apps);
        let mut held = Held { inner: self.clone(), id: id.to_owned(), over: false, _lock: None };
        if runs {
            self.order(&Order::Hold { id: id.to_owned() })?;
            if self.held(id, |h| h != Hold::Asked) != Some(Hold::Still) {
                // It may still come to that.
                let _ = self.order(&Order::Release { id: id.to_owned() });
                return Err(format!("{id} couldn't be held still"));
            }
        } else {
            // A workerd whose supervisor was killed can still be at it. This ends that one.
            let state = self.state.join(id);
            if state.exists() {
                held._lock = Some(supervisor::lock(&state).map_err(|e| format!("{id}: {e}"))?);
            }
        }
        // One of its containers may run without it. If this fails, `held` lets go of all of it.
        self.engine.freeze(id, true)?;
        Ok(held)
    }

    /// Starts an app because someone asked for it.
    fn start(&self, from: &Start) -> Result<String, String> {
        let id = self.run(from, None)?;
        self.apps().get_mut(&id).unwrap().falls = 0;
        Ok(id)
    }

    /// With `after`, only if nobody has started or stopped it since that turn. If someone has, there's nothing to do.
    fn run(&self, from: &Start, after: Option<u64>) -> Result<String, String> {
        let dir = from.dir.canonicalize().map_err(|e| format!("{}: {e}", from.dir.display()))?;
        let began = SystemTime::now();
        let mut app = App::load(&dir)?;
        let said = Arc::new(app.clone());
        // A published app's config is made already.
        if from.programs.is_none() {
            app.move_addresses(&from.moved);
        }
        let id = app.id.clone();
        {
            let mut apps = self.apps();
            // Someone reads or replaces its data.
            apps = self.changed.wait_while(apps, |apps| apps.get(&id).is_some_and(|a| a.hold == Some(Hold::Off))).unwrap();
            let running = apps.entry(id.clone()).or_default();
            if after.is_some_and(|turn| turn != running.turn) {
                return Ok(id);
            }
            if matches!(running.status, Some(Status::Starting | Status::Running { .. } | Status::Stopping)) {
                return Err(format!("{id} is already running"));
            }
            running.status = Some(Status::Starting);
            running.turn += 1;
            running.wait.anew();
            running.from = Some(Start { dir: dir.clone(), ..from.clone() });
            running.refused = None;
            running.sources = Some(Sources { pid: 0, began, files: Vec::new(), app: said });
            running.app = Some(Arc::new(app.clone()));
        }
        self.set(&id, Status::Starting);
        let filled = programs::fill(&mut app, &dir, from.programs.as_deref());
        let spec = filled.and_then(|()| {
            let settled = {
                let _alone = self.classes.lock().unwrap();
                classes::settle(&mut app, &self.state.join(&id))?
            };
            // Its jobs start from this one.
            self.apps().get_mut(&id).unwrap().app = Some(Arc::new(app.clone()));
            let spec = self.prepare(&app, &dir, from, &settled.moved)?;
            // Only now that this version can be built.
            settled.note(&self.state.join(&id))?;
            settled.said.into_iter().for_each(|line| self.log(&id, "host", line));
            Ok(spec)
        });
        let spec = spec.and_then(|spec| self.order(&Order::Start(Box::new(spec))));
        if let Err(reason) = spec {
            self.engine.leave(&id);
            self.log(&id, "host", reason.clone());
            self.set(&id, Status::failed(reason.clone()));
            return Err(reason);
        }
        // One that someone stops is down before this says so.
        match self.wait(&id, START, |s| !matches!(s, Status::Starting | Status::Stopping)) {
            Some(Status::Running { .. }) => Ok(id),
            Some(Status::Failed { reason, .. }) => Err(reason),
            Some(_) => Err(STOPPED.into()),
            None => {
                self.stop(&id);
                Err("it didn't start in time".into())
            }
        }
    }

    fn prepare(&self, app: &App, dir: &Path, from: &Start, moved: &BTreeMap<String, String>) -> Result<Spec, String> {
        let state = self.state.join(&app.id);
        let token = random_hex()?;
        let asked = app.worker_secrets();
        let mut vars = BTreeMap::new();
        for name in app.secrets() {
            let value = secrets::get(&app.id, &name).map_err(|e| {
                // Which one it was is for the app's own log.
                self.log(&app.id, "host", e);
                "its secrets can't be read. Its log says why"
            })?;
            match value {
                Some(value) => drop(vars.insert(name, value)),
                None if asked.contains(&name) => self.log(&app.id, "host", format!("the secret {name} isn't set, so workers get null for it")),
                // Its container says so.
                None => {}
            }
        }
        let gate = match app.has_containers() {
            false => None,
            true => Some(self.engine.open(app, dir, from.within.as_deref(), &vars)?),
        };
        let config = match &from.programs {
            None => {
                let (config, files) = build::build(app, dir, &state.join("build"), &self.tools.esbuild, from.within.as_deref(), gate.as_ref())?;
                if let Some(sources) = self.apps().get_mut(&app.id).and_then(|a| a.sources.as_mut()) {
                    sources.files = files;
                }
                config
            }
            Some(_) => {
                fs::create_dir_all(&state).map_err(|e| format!("{}: {e}", state.display()))?;
                package::config(&dir.join(package::BUILD), &state.join("build"), moved)?
            }
        };
        let mut assets = BTreeMap::new();
        for (name, a) in app.workers.iter().filter_map(|(name, w)| Some((name, w.assets.as_ref()?))) {
            assets.insert(name.clone(), match from.programs {
                None => build::assets(name, a, dir)?,
                Some(_) => dir.join(package::BUILD).join("assets").join(name),
            });
        }
        // A secret that only a container needs stays away from the workers.
        let given = std::mem::take(&mut vars).into_iter().filter(|(name, _)| asked.contains(name));
        for (name, value) in given {
            // Another one at each start, so that nobody can write it into what the app sends.
            vars.insert(build::stand_in_variable(&name), format!("key_{name}_{}", &random_hex()?[..16]));
            vars.insert(build::secret_variable(&name), value);
        }
        let asks_keys = random_hex()?;
        for service in app.connections() {
            vars.insert(build::connection_variable(service), format!("key_{service}_{}", &random_hex()?[..16]));
        }
        vars.insert("HOST_TOKEN".into(), token.clone());
        if !app.connections().is_empty() {
            vars.insert(build::ASKS_KEYS.into(), asks_keys.clone());
        }
        {
            let mut apps = self.apps();
            let running = apps.get_mut(&app.id).unwrap();
            (running.token, running.asks_keys) = (token, asks_keys);
        }
        let port = choose_port(&state, app.port)?;
        let sockets = socket_dir()?;
        let (mut services, mut servers, mut keys) = <(BTreeMap<_, _>, BTreeMap<_, _>, Vec<_>)>::default();
        for (name, s) in app.services.iter().filter(|(_, s)| s.container.is_none()) {
            let mut s = s.clone();
            if let Some(programs) = &from.programs {
                s.command[0] = programs.join(&s.command[0]).to_string_lossy().into_owned();
            }
            if s.is_server() {
                let key = random_hex()?;
                servers.insert(name.clone(), server(name, &s, dir, &state, &sockets, &key)?);
                keys.push((build::key_variable(name), key));
            } else {
                services.insert(name.clone(), s.command);
            }
        }
        vars.extend(keys);
        Ok(Spec {
            id: app.id.clone(),
            workerd: self.tools.workerd.clone(),
            config,
            port,
            state,
            sockets,
            host: app.calls_host().then(|| self.socket.clone()),
            cwd: dir.to_owned(),
            services,
            servers,
            doors: gate.as_ref().map(|g| g.doors.clone()).unwrap_or_default(),
            has_objects: app.has_objects(),
            has_buckets: !app.buckets().is_empty(),
            has_queues: app.has_queues(),
            experimental: app.kept().iter().any(|(_, k)| !k.seen) || !app.connections().is_empty() || !assets.is_empty() || !app.buckets().is_empty() || !app.handlers().is_empty() || app.has_queues() || app.loads_code() || app.added().iter().any(|(_, gives)| *gives == Gives::Bucket),
            assets,
            containers: gate.map(|g| g.session),
            env: vars,
        })
    }

    fn stop(&self, id: &str) {
        {
            let mut apps = self.apps();
            let Some(app) = apps.get_mut(id) else { return };
            app.turn += 1;
            app.falls = 0;
            match app.status {
                Some(Status::Starting | Status::Running { .. } | Status::Stopping) => {}
                // It was about to start again by itself.
                Some(Status::Failed { again: Some(_), .. }) => {
                    drop(apps);
                    self.engine.leave(id);
                    return self.set(id, Status::Stopped);
                }
                _ => return,
            }
        }
        // Whoever asks again doesn't want to wait for its containers.
        if self.apps().get(id).is_some_and(|a| a.status == Some(Status::Stopping)) {
            self.engine.hurry(id);
        }
        self.set(id, Status::Stopping);
        self.engine.finish(id, None);
        if self.order(&Order::Stop { id: id.to_owned() }).is_ok() {
            self.wait(id, START, |s| matches!(s, Status::Stopped | Status::Failed { .. }));
        }
    }

    fn note_hold(&self, id: &str, from: Hold, to: Hold) {
        if let Some(app) = self.apps().get_mut(id)
            && app.hold == Some(from)
        {
            app.hold = Some(to);
        }
        self.changed.notify_all();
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
            Report::Held { id, still } => self.note_hold(&id, Hold::Asked, if still { Hold::Still } else { Hold::Broken }),
            // Back to Asked says that it was still until now.
            Report::Released { id, still } => self.note_hold(&id, Hold::Still, if still { Hold::Asked } else { Hold::Broken }),
            Report::Stopped { id, reason } => {
                let (was_up, refused) = {
                    let mut apps = self.apps();
                    let app = apps.entry(id.clone()).or_default();
                    (app.session, app.pid) = (None, 0);
                    if matches!(app.hold, Some(Hold::Asked | Hold::Still)) {
                        app.hold = Some(Hold::Broken);
                    }
                    (matches!(app.status, Some(Status::Running { .. })), app.refused.take())
                };
                let reason = reason.or(refused);
                self.clock.leave(&id);
                self.put_away(&id);
                self.jobs.leave(&id);
                match reason {
                    Some(reason) if was_up && !self.closing.load(Ordering::SeqCst) => {
                        self.engine.orphan(&id);
                        self.start_again(id, reason);
                    }
                    reason => {
                        self.engine.leave(&id);
                        self.set(&id, reason.map_or(Status::Stopped, Status::failed));
                    }
                }
            }
        }
    }
}

impl calls::Calls for Inner {
    fn route(self: &Arc<Self>, pid: u32, head: &http::Head) -> Route {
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
                    Some(offer) => self.pass_on(&extends.app, offer.worker(), path, &app.id),
                    None => Route::Refuse(403, format!("{} doesn't offer {name}", extends.app)),
                }
            }
            // An app asks another only what it has a binding to, and only what that one offers to every app.
            ("app", Some(rest)) => {
                let (what, path) = rest.split_once('/').unwrap_or((rest, ""));
                let (to, what) = (name, what.split('?').next().unwrap_or(what));
                let route = self.ask_app(&app, to, what, path);
                if let Route::Refuse(_, why) = &route {
                    self.log(&app.id, "host", why.clone());
                }
                route
            }
            // Only what Cell puts on the way out of a worker asks for this, and it alone can say `cell-asks`. Code of the app that
            // got hold of the way to the host still gets no key.
            ("connection", None) if app.connections().contains(&name) => {
                if !self.apps().get(&app.id).is_some_and(|a| !a.asks_keys.is_empty() && head.get("cell-asks") == Some(a.asks_keys.as_str())) {
                    return Route::Refuse(403, "that isn't for the app's own code".into());
                }
                match self.connections.get().map(|gives| gives(&app.id, name)) {
                    Some(Ok(key)) => Route::Json(json!({ "key": key })),
                    Some(Err(why)) => Route::Refuse(403, why),
                    None => Route::Refuse(403, "Accounts are linked in Cell's manager, and this app runs without it.".into()),
                }
            }
            // An app reaches only what it has a binding to, by the name in that binding.
            ("added", Some(rest)) => {
                let mut parts = rest.splitn(3, '/');
                let (kind, what, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
                self.added(&app, &format!("{name}/{kind}"), what, path)
            }
            // An app follows only the topics in its own app.json, and only those that are shared.
            ("topics", Some(rest)) => {
                let (topic, query) = rest.split_once('?').unwrap_or((rest, ""));
                if !app.follows().contains(&(name, topic)) {
                    return Route::Refuse(403, format!("{} doesn't follow {name}/{topic}", app.id));
                }
                // It may be starting with the manager.
                self.wait(name, START, |s| *s != Status::Starting);
                let Some(by) = self.way_to(name).and_then(|_| self.apps().get(name)?.app.clone()) else {
                    return Route::Refuse(503, format!("{name} isn't running"));
                };
                if !by.shares().any(|t| t == topic) {
                    return Route::Refuse(403, format!("{name} doesn't share a topic called {topic}"));
                }
                self.pass_on(name, &build::topic_call(topic), &format!("/?{query}"), &app.id)
            }
            ("jobs", Some(_)) if app.jobs.contains_key(name) => Route::Job,
            ("notifications", None) if app.notifies() && head.method == "POST" => Route::Native,
            ("menus", None) if app.changes_menus() && head.method == "POST" => Route::Native,
            ("dialogs", None) if app.asks_for_files() && head.method == "POST" => Route::Native,
            ("dialogs", Some(_)) if app.asks_for_files() => Route::Picked,
            ("folders", Some(_)) if app.folders.contains_key(name) => Route::Folder,
            ("published", None) => {
                self.published(&app.id, Some(name));
                Route::Json(Value::Null)
            }
            _ => Route::Refuse(404, "no such call".into()),
        }
    }

    fn job(self: &Arc<Self>, pid: u32, head: &http::Head, from: BufReader<&http::Stream>) -> std::io::Result<()> {
        let to = *from.get_ref();
        let say = |said: Result<Value, String>| match said {
            Ok(value) => http::answer(to, 200, &[("Content-Type", "application/json")], value.to_string().as_bytes()),
            Err(e) => http::answer(to, 400, &[], e.as_bytes()),
        };
        let Some(app) = self.caller(pid) else { return say(Err("this process isn't a running app".into())) };
        // Files can be large, and come from somewhere slow.
        to.patience(None)?;
        let (path, query) = head.target.split_once('?').unwrap_or((&head.target, ""));
        let parts: Vec<_> = path.split('/').skip(2).map(decode).collect();
        let parts: Vec<_> = parts.iter().map(String::as_str).collect();
        let (jobs, id) = (&self.jobs, app.id.as_str());
        let done = |r: Result<(), String>| say(r.map(|()| Value::Null));
        match (head.method.as_str(), &parts[..]) {
            ("POST", [job, "create"]) => {
                let asked = |name: &str| query.split('&').filter_map(|p| p.split_once('=')).find(|(n, _)| *n == name).map(|(_, v)| decode(&v.replace('+', " ")));
                let mut params = Vec::new();
                head.stream(from).read_to_end(&mut params)?;
                let args = serde_json::from_str(&asked("args").unwrap_or_default()).unwrap_or_default();
                say(jobs.create(id, job, asked("id"), args, &params).map(Value::from))
            }
            ("PUT", [job, run, "files", name]) => match head.whole(head.stream(from)) {
                Ok(mut body) => {
                    done(jobs.put(id, job, run, name, &mut body))?;
                    // Closing with some of it unread would cut off the answer.
                    std::io::copy(&mut body, &mut std::io::sink()).map(drop)
                }
                Err(e) => say(Err(e)),
            },
            ("GET", [job, run, "files", name]) => match jobs.open(id, job, run, name) {
                Ok(Some(file)) => http::send_file(to, file),
                Ok(None) => http::answer(to, 404, &[], b"there is no such file"),
                Err(e) => say(Err(e)),
            },
            ("GET", [job, run, "files"]) => say(jobs.list(id, job, run)),
            ("GET", [job, run, "status"]) => say(jobs.status(id, job, run, false)),
            ("GET", [job, run, "wait"]) => say(jobs.status(id, job, run, true)),
            ("POST", [job, run, "go"]) => done(jobs.go(id, job, run)),
            ("POST", [job, run, "terminate"]) => done(jobs.terminate(id, job, run)),
            ("POST", [job, run, "delete"]) => done(jobs.remove(id, job, run)),
            _ => say(Err("no such call".into())),
        }
    }

    fn folder(&self, pid: u32, head: &http::Head, from: BufReader<&http::Stream>) -> std::io::Result<()> {
        let app = self.caller(pid);
        let name = head.target.split('/').nth(2).unwrap_or("");
        match app.as_ref().and_then(|app| Some((&app.id, app.folders.get(name)?))) {
            Some((id, asks)) => folders::Call { name, asks, chosen: &|| self.folders.get().and_then(|f| f(id, name)), lines: &self.lines }.answer(head, from),
            None => http::answer(*from.get_ref(), 403, &[], b"this process isn't a running app"),
        }
    }

    fn native(&self, pid: u32, body: &[u8]) -> Result<Value, String> {
        let app = self.caller(pid).ok_or("this process isn't a running app")?;
        let dir = self.dir_of(&app.id).unwrap_or_default();
        let native = self.native.get();
        // A worker with one of these bindings has the whole app's.
        match serde_json::from_slice(body).map_err(|e| e.to_string())? {
            native::Call::Show { mut note } if app.notifies() => {
                if note.id.is_empty() {
                    note.id = random_hex()?[..16].to_owned();
                }
                self.desk.note(&app.id, &note)?;
                let icon = app.icon.as_ref().and_then(|i| native::within(&dir, i));
                let shown = native.map_or_else(|| Err("nothing here shows notifications".into()), |n| n.show(&app, icon.as_deref(), &note));
                if let Err(why) = &shown {
                    self.desk.take(&app.id, &note.id);
                    self.log(&app.id, "host", format!("a notification didn't show: {why}"));
                }
                Ok(shown.is_ok().into())
            }
            native::Call::Remove { id } if app.notifies() => {
                let had = self.desk.take(&app.id, &id).is_some();
                if let Some(native) = native.filter(|_| had) {
                    native.remove(&app, &id);
                }
                Ok(had.into())
            }
            native::Call::SetMenu { menu } if app.changes_menus() => {
                self.desk.set_menu(&app, menu)?;
                (self.on_event)(Event::Menus { id: app.id.clone() });
                Ok(native.is_some().into())
            }
            native::Call::SetTray { tray } if app.changes_menus() => {
                self.desk.set_tray(&app, tray)?;
                (self.on_event)(Event::Menus { id: app.id.clone() });
                Ok(native.is_some().into())
            }
            native::Call::Available {} if app.asks_for_files() => Ok(native.is_some_and(|n| n.has_dialogs()).into()),
            native::Call::Ask(ask) if app.asks_for_files() => {
                ask.check()?;
                let _one = self.desk.ask(&app.id)?;
                let picked = native.map_or(Ok(None), |n| n.ask(&app, &ask))?.unwrap_or_default();
                let files = picked.iter().map(|path| self.desk.pick(&app.id, path, ask.save)).collect::<Result<Vec<_>, _>>()?;
                Ok(json!(files))
            }
            _ => Err("this app has no binding for that".into()),
        }
    }

    fn picked(&self, pid: u32, head: &http::Head, from: BufReader<&http::Stream>) -> std::io::Result<()> {
        let to = *from.get_ref();
        let Some(app) = self.caller(pid) else { return http::answer(to, 403, &[], b"this process isn't a running app") };
        let file = self.desk.file(&app.id, head.target.split(['/', '?']).nth(2).unwrap_or(""));
        let Some(file) = file else { return http::answer(to, 404, &[], b"nobody picked such a file since the app started") };
        if head.method == "PUT" && !file.write {
            return http::answer(to, 400, &[], format!("{} was opened to read. To write there, ask where to save with save()", file.name).as_bytes());
        }
        let chosen = Chosen { place: FolderAt::Here(file.folder.clone()), write: file.write, refused: None };
        let asks = config::Folder { about: String::new(), write: file.write };
        folders::Call { name: &file.name, asks: &asks, chosen: &|| Some(chosen.clone()), lines: &self.lines }.answer_one(&file.name, head, from)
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
        // Only the one host with this data gets here.
        swap::recover(&state)?;
        let inner = Arc::new_cyclic(|this: &std::sync::Weak<Inner>| {
            let (tells, logs) = (this.clone(), this.clone());
            let (notes, news) = (this.clone(), this.clone());
            let gone = || "the host is closing".to_owned();
            Inner {
            apps: Mutex::default(),
            changed: Condvar::new(),
            orders: Mutex::new(supervisor.stdin.take()),
            on_event: Box::new(on_event),
            windows: OnceLock::new(),
            connections: OnceLock::new(),
            folders: OnceLock::new(),
            native: OnceLock::new(),
            desk: native::Desk::default(),
            lines: sftp::Lines::default(),
            clock: Clock::default(),
            jobs: Jobs::new(
                move |app, queue, what| tells.upgrade().ok_or_else(gone)?.send(app, queue, &what),
                move |app, source, text| if let Some(inner) = logs.upgrade() { inner.log(app, source, text) },
            ),
            engine: Engine::new(
                &state,
                &sockets,
                move |app, text| if let Some(inner) = notes.upgrade() { text.lines().for_each(|line| inner.log(app, "host", line.to_owned())) },
                // They may be about to finish, or done with that.
                move |app| if let Some(inner) = news.upgrade() {
                    (inner.on_event)(Event::Containers { id: app.to_owned() });
                    (inner.on_event)(Event::Waiting);
                },
            ),
            classes: Mutex::default(),
            look: (Mutex::new(false), Condvar::new()),
            closing: AtomicBool::new(false),
            tools,
            state: state.clone(),
            socket,
            }
        });
        let watches = inner.clone();
        thread::spawn(move || watches.watch_clock());
        let engine = inner.engine.clone();
        thread::spawn(move || engine.clear_up_old());
        calls::serve(listener, inner.clone());
        let (to, at) = (inner.clone(), state.clone());
        thread::spawn(move || {
            for line in reports.lines().map_while(Result::ok) {
                if let Ok(report) = serde_json::from_str(&line) {
                    to.report(report, &at);
                }
            }
        });
        Ok(Self { inner, supervisor: Mutex::new(supervisor) })
    }

    /// Says who carries out what workers ask of their app's windows. Only the first call counts.
    pub fn on_windows(&self, handler: impl Fn(&App, WindowCall) -> Result<Value, String> + Send + Sync + 'static) {
        let _ = self.inner.windows.set(Box::new(handler));
    }

    /// Says who gives an app the key of an account that's linked with Cell. It's asked each time that the app uses it. Only
    /// the first call counts.
    pub fn on_connections(&self, handler: impl Fn(&str, &str) -> Result<String, String> + Send + Sync + 'static) {
        let _ = self.inner.connections.set(Box::new(handler));
    }

    /// Says which folder someone chose for an app, by the app's id and the folder's name in `app.json`. It's asked at
    /// every call, so what it says counts at once. Without it nothing is chosen. Only the first call counts.
    pub fn on_folders(&self, handler: impl Fn(&str, &str) -> Option<Chosen> + Send + Sync + 'static) {
        let _ = self.inner.folders.set(Box::new(handler));
    }

    /// Says who shows notifications and file dialogs. Only the first call counts.
    pub fn on_native(&self, shows: impl native::Native) {
        let _ = self.inner.native.set(Box::new(shows));
    }

    /// The menus and tray icons of the apps that run, for those that have any.
    pub fn menus(&self) -> native::Menus {
        let up: Vec<_> = self.inner.apps().values().filter(|a| matches!(a.status, Some(Status::Running { .. }))).filter_map(|a| Some((a.app.clone()?, a.from.as_ref()?.dir.clone()))).collect();
        up.iter().filter_map(|(app, dir)| Some((app.id.clone(), self.inner.desk.shown(app, dir)?))).collect()
    }

    /// Someone pressed something of an app's that isn't on a page: a notification, or something in a menu. Its entry
    /// worker hears of it. An error says that it's no longer there to press.
    pub fn press(&self, id: &str, press: Press) -> Result<(), String> {
        self.inner.press(id, press)
    }

    /// Looks for a folder on another computer, over SSH. Gives back where it really is, and the home folder there.
    pub fn look_there(&self, host: &str, path: &str) -> Result<(String, String), String> {
        folders::look_there(&self.inner.lines, host, path)
    }

    /// Ends the lines to all computers but these.
    pub fn keep_lines(&self, hosts: &[String]) {
        self.inner.lines.keep(hosts);
    }

    /// The app as it was when it last started.
    pub fn app(&self, id: &str) -> Option<Arc<App>> {
        self.inner.apps().get(id)?.app.clone()
    }

    /// Builds the app in `dir`, starts it and waits until it answers. Gives back its id.
    pub fn start(&self, dir: &Path) -> Result<String, String> {
        self.inner.start(&Start { dir: dir.to_owned(), ..Start::default() })
    }

    /// The same, on other terms.
    pub fn start_as(&self, from: &Start) -> Result<String, String> {
        self.inner.start(from)
    }

    /// Whether the app in `dir` can be built, without running any of it. This leaves an app with the same id alone.
    pub fn try_build(&self, dir: &Path, within: Option<&Path>) -> Result<(), String> {
        let out = socket_dir()?;
        let made = App::load(dir).and_then(|app| build::build(&app, dir, &out, &self.inner.tools.esbuild, within, None));
        let _ = fs::remove_dir_all(&out);
        made.map(drop)
    }

    /// What an app that runs was made of.
    pub fn sources(&self, id: &str) -> Option<Sources> {
        let apps = self.inner.apps();
        let app = apps.get(id)?;
        let Some(Status::Running { pid, .. }) = app.status else { return None };
        app.sources.clone().map(|sources| Sources { pid, ..sources })
    }

    /// Whether the app in a folder would be another one than what runs, if it started now. An error says why it can't
    /// be built. Comments and the like make no difference.
    pub fn is_new(&self, id: &str, from: &Start) -> Result<bool, String> {
        let Some(had) = self.sources(id) else { return Ok(false) };
        let app = App::load(&from.dir)?;
        let out = socket_dir()?;
        let made = build::build(&app, &from.dir, &out, &self.inner.tools.esbuild, from.within.as_deref(), None);
        let same = |worker: &String| {
            let file = format!("{worker}.js");
            matches!((fs::read(out.join(&file)), fs::read(self.state_dir(id).join("build").join(&file))), (Ok(new), Ok(old)) if new == old)
        };
        let value = |app: &App| serde_json::to_value(app).ok();
        let new = made.map(|_| value(&app) != value(&had.app) || !app.workers.iter().filter(|(_, w)| !w.main.is_empty()).all(|(name, _)| same(name)));
        let _ = fs::remove_dir_all(&out);
        new
    }

    /// Says something in an app's log.
    pub fn note(&self, id: &str, text: &str) {
        text.lines().filter(|line| !line.is_empty()).for_each(|line| self.inner.log(id, "host", line.to_owned()));
    }

    /// Whether an app that runs gives its first window a page that isn't an error.
    pub fn shows(&self, id: &str) -> bool {
        let Status::Running { port, .. } = self.status(id) else { return false };
        let (app, session) = match self.inner.apps().get(id) {
            Some(Running { app: Some(app), session: Some(session), .. }) => (app.clone(), session.clone()),
            _ => return false,
        };
        first_page(&app, port, &session).is_ok_and(|status| status < 500)
    }

    /// Starts a published app: what `package::write` made, with its native programs in `programs`.
    pub fn start_published(&self, dir: &Path, programs: &Path) -> Result<String, String> {
        self.inner.start(&Start { dir: dir.to_owned(), programs: Some(programs.to_owned()), ..Start::default() })
    }

    /// Waits until none of these apps is in the middle of something, as they say themselves, and has them begin nothing
    /// new until what this gives back goes. Stop them before that. It's for whoever is about to stop an app for someone:
    /// `stop` and `close` themselves wait for nothing. An error says that someone chose to let them go on.
    pub fn settle(&self, ids: &[String], stops_for: StopsFor) -> Result<Ready, String> {
        self.inner.settle(ids, stops_for)
    }

    /// The apps that stop once they're done with something, and what that is.
    pub fn waiting(&self) -> Vec<Waiting> {
        self.inner.waiting()
    }

    /// Stops waiting for an app, or for all of them: it stops right away.
    pub fn stop_now(&self, id: Option<&str>) {
        self.inner.end_wait(id, true);
    }

    /// Lets an app that's waited for go on, or all of them.
    pub fn keep(&self, id: Option<&str>) {
        self.inner.end_wait(id, false);
    }

    /// Has every app's containers finish what they do, for as long as app.json gives them. `close` waits only a moment.
    pub fn finish(&self) {
        self.inner.engine.finish_all(true);
    }

    /// Stops an app and waits for it. The other apps go on as they were.
    /// Switches off, or on again, what an app may ask of other apps. It counts at once.
    pub fn silence(&self, id: &str, silent: BTreeSet<String>) {
        if let Some(from) = self.inner.apps().get_mut(id).and_then(|a| a.from.as_mut()) {
            from.silent = silent;
        }
    }

    pub fn stop(&self, id: &str) {
        self.inner.stop(id);
    }

    /// Holds an app still, so that its data on disk is as if it had been killed at this moment, which SQLite recovers
    /// from. Requests wait meanwhile. One that doesn't run can't start until this is over.
    pub fn hold(&self, id: &str) -> Result<Held, String> {
        self.inner.hold(id)
    }

    /// Holds an app that was stopped, once nothing that it started runs any more.
    pub fn at_rest(&self, id: &str) -> Result<Held, String> {
        if !self.inner.jobs.over(id) {
            return Err(format!("a program that {id} started doesn't end"));
        }
        self.hold(id).and_then(|held| if held.runs() { Err(format!("{id} is running")) } else { Ok(held) })
    }

    /// Where the new data for an app is made ready: fill any other folder in here, and rename it to `new` when it's
    /// whole and on the disk.
    pub fn room(&self, id: &str) -> PathBuf {
        swap::room(&self.inner.state, id)
    }

    /// Gives an app the data that's ready in its `room`, and stops it first if it runs. `mend` gets the folders of the
    /// old data and the new, once nobody writes to either. Gives back where the data is that it had, if it had any.
    pub fn swap(&self, id: &str, mend: impl FnOnce(&Path, &Path) -> Result<(), String>) -> Result<Option<PathBuf>, String> {
        for _ in 0..3 {
            self.stop(id);
            self.inner.engine.stop_kept(id, None)?;
            if !self.inner.jobs.over(id) {
                return Err(format!("a program that {id} started doesn't end"));
            }
            let held = self.hold(id)?;
            // Someone may have started it between the two.
            if !held.runs() {
                return swap::swap(&self.inner.state, id, clock::now(), mend);
            }
        }
        Err(format!("{id} keeps starting"))
    }

    /// The data that swaps put aside and nobody took away since, the oldest first.
    pub fn replaced(&self) -> Vec<Replaced> {
        swap::replaced(&self.inner.state)
    }

    /// When each of an app's workers is called by the clock, and how that went last.
    pub fn schedules(&self, app: &App) -> Vec<Schedule> {
        self.inner.clock.show(app, &self.state_dir(&app.id))
    }

    /// Starts a scheduled run now. How it goes shows in `schedules`.
    pub fn run_schedule(&self, id: &str, worker: &str, cron: &str) -> Result<(), String> {
        let run = self.inner.clock.by_hand(id, worker, cron, clock::now())?;
        self.inner.carry_out(run);
        Ok(())
    }

    /// An app's jobs, each with its latest runs.
    pub fn jobs(&self, app: &App) -> Vec<JobShown> {
        self.inner.jobs.show(app, &self.state_dir(&app.id))
    }

    /// Ends a run, or takes it out of the line.
    pub fn end_run(&self, id: &str, job: &str, run: &str) -> Result<(), String> {
        self.inner.jobs.terminate(id, job, run)
    }

    /// Builds the images of the app in `dir`, without running any of it. Where there is no Docker, they wait.
    pub fn build_images(&self, dir: &Path, within: Option<&Path>, cancel: &tend::Cancel, heard: &dyn Fn(&str)) -> Result<(), String> {
        self.inner.engine.build(&App::load(dir)?, dir, within, cancel, heard)
    }

    /// What an app has of containers: whether there is an engine for them, its images, and those that run.
    pub fn containers(&self, app: &App) -> Containers {
        self.inner.engine.show(app)
    }

    /// What keeps an app that runs from having its containers, in words.
    pub fn container_trouble(&self, id: &str) -> Option<String> {
        self.inner.engine.trouble(id)
    }

    /// The containers that stay up by themselves, of every app in this host's data.
    pub fn kept(&self) -> Vec<Kept> {
        self.inner.engine.kept(None)
    }

    /// Stops what an app keeps up while it's stopped itself. Their folders stay.
    pub fn stop_kept(&self, id: &str) -> Result<(), String> {
        if !matches!(self.status(id), Status::Stopped | Status::Failed { .. }) {
            return Err(format!("{id} is running. Stop it first"));
        }
        self.inner.engine.stop_kept(id, None)
    }

    /// The folders that an app's containers keep: the service, the folder, and its bytes.
    pub fn volumes(&self, id: &str) -> Vec<(String, String, u64)> {
        engine::volumes(&self.inner.state, id)
    }

    /// Deletes all of those, once the app and its containers are stopped.
    pub fn delete_volumes(&self, id: &str) -> Result<(), String> {
        self.stop_kept(id)?;
        self.inner.engine.delete_volumes(id)
    }

    /// Deletes what one of an app's containers was saved as.
    pub fn delete_saved(&self, id: &str, name: &str) -> Result<(), String> {
        self.inner.engine.delete_saved(id, name)
    }

    /// Takes away the images that were built for an app. What its containers were saved as stays, as its data does.
    pub fn delete_images(&self, id: &str) {
        self.inner.engine.forget(id);
    }

    /// What's in each of an app's queues and topics. Nothing while it's stopped.
    pub fn queues(&self, id: &str) -> Result<Value, String> {
        match self.app(id) {
            Some(app) if app.has_queues() && self.inner.way_to(id).is_some() => self.inner.ask_queues(id, "state"),
            _ => Ok(Value::Null),
        }
    }

    /// Gives the messages that were given up on back to the queues they came from. Says how many.
    pub fn send_back(&self, id: &str, queue: &str) -> Result<Value, String> {
        self.inner.ask_queues(id, &format!("back?queue={}", encode(queue)))
    }

    /// Deletes what waits in a queue. Says how many that were.
    pub fn empty_queue(&self, id: &str, queue: &str) -> Result<Value, String> {
        self.inner.ask_queues(id, &format!("empty?queue={}", encode(queue)))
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

    /// The port of a running app, and the session that lets the host itself through its gate there. Only for
    /// whoever has checked who is asking.
    pub fn gate(&self, id: &str) -> Option<(u16, String)> {
        self.inner.way_to(id)
    }

    /// What each Durable Object class of an app has, with this app.json: its own classes, and what's left of others.
    pub fn classes(&self, app: &App) -> Result<Vec<Class>, String> {
        classes::show(app, &self.state_dir(&app.id))
    }

    /// Whether the app gives the data of one class to another from its next start.
    pub fn moves_classes(&self, app: &App) -> bool {
        classes::moves(app, &self.state_dir(&app.id))
    }

    /// Why the app couldn't start with the data that's here, if its classes don't fit that.
    pub fn check_classes(&self, app: &App) -> Result<(), String> {
        classes::check(app, &self.state_dir(&app.id))
    }

    /// Deletes what a class stored, for good. The app has to be stopped if it has that class.
    pub fn delete_class(&self, app: &App, name: &str) -> Result<(), String> {
        let _alone = self.inner.classes.lock().unwrap();
        let used = |app: &App| name.split_once('.').is_some_and(|(worker, class)| app.object(worker, class).is_some());
        let runs = !matches!(self.status(&app.id), Status::Stopped | Status::Failed { again: None, .. });
        if runs && (used(app) || self.app(&app.id).is_none_or(|app| used(&app))) {
            return Err(format!("{} uses {name}. Stop it first", app.name));
        }
        classes::delete(app, &self.state_dir(&app.id), name)
    }

    /// An app's own folder of data. Its Durable Objects are in `objects`, and
    /// each of its buckets has a folder in `buckets`.
    pub fn state_dir(&self, id: &str) -> PathBuf {
        self.inner.state.join(id)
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
        self.inner.closing.store(true, Ordering::SeqCst);
        self.inner.look();
        self.inner.changed.notify_all();
        self.inner.jobs.close();
        self.inner.engine.finish_all(false);
        drop(self.inner.orders.lock().unwrap().take());
        let _ = self.supervisor.lock().unwrap().wait();
        self.inner.engine.close();
        self.inner.lines.keep(&[]);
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

fn decode(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| u8::from_str_radix(s.get(i + 1..i + 3)?, 16).ok()).flatten();
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

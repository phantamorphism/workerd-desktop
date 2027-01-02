//! The life of the program that runs without a window: as Cell's core, or with one app by itself.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::Write;
use std::net::IpAddr;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::thread;
use std::time::{Duration, Instant};

use cell_host::native::{Ask, Native, Note};
use cell_host::{App, Event, Host, Press, Status, StopsFor, Tools, secrets};
use cell_notify::{Notice, Notifier};
use serde_json::json;

use crate::client::{FOUND, Found};
use crate::patience::told;
use crate::web::{Inside, serve_port, serve_socket};
use crate::{Access, Answer, Core, data_folder};

/// How long a core with nothing to do waits for someone, before it ends.
const IDLE: Duration = Duration::from_secs(10);
/// The longest path of a socket that every system takes.
const SOCKET_PATH: usize = 100;
/// What Ctrl-C does while this waits for its apps.
const AGAIN: &str = "Press Ctrl-C again to stop it now.";

fn named(variable: &str) -> Option<String> {
    std::env::var(variable).ok().filter(|v| !v.is_empty())
}

/// The address and port that the environment asks for, and whether it asks at all.
fn asked_address() -> Answer<(bool, IpAddr, Option<u16>)> {
    let (to, port) = (named("CELL_LISTEN"), named("CELL_PORT"));
    Ok((
        to.is_some() || port.is_some(),
        to.map_or(Ok(IpAddr::from([127, 0, 0, 1])), |a| a.parse()).map_err(|_| "--listen: give an address, such as 0.0.0.0")?,
        port.map(|p| p.parse::<u16>().ok().filter(|p| *p != 0).ok_or("--port: give a number up to 65535")).transpose()?,
    ))
}

/// Keeps secrets in a file, when the environment asks for that.
pub fn place_secrets(data: &Path) {
    match named("CELL_SECRETS").as_deref() {
        None | Some("keychain") => {}
        Some("file") => secrets::keep_in(data.join("secrets.json")),
        Some(file) => secrets::keep_in(std::path::absolute(file).unwrap_or_else(|_| file.into())),
    }
}

/// Call this before anything starts a thread. From then on, a signal to end is news for `on_signal`.
pub fn hold_signals() {
    // SAFETY: plain system calls on a set that lives here.
    unsafe {
        let set = signals();
        libc::pthread_sigmask(libc::SIG_BLOCK, &raw const set, std::ptr::null_mut());
    }
}

fn signals() -> libc::sigset_t {
    // SAFETY: sigemptyset makes the set that it's given.
    unsafe {
        let mut set = std::mem::zeroed();
        libc::sigemptyset(&raw mut set);
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            libc::sigaddset(&raw mut set, signal);
        }
        set
    }
}

/// Where a program stands that got a signal to end.
enum Ending {
    No,
    /// It waits for what its apps are in the middle of.
    Waits(Instant),
    Ends(Instant),
}

/// Runs `end` when a signal says to. Ctrl-C comes from someone who's there, so `ready` can wait first, and say why not
/// to end at all. Once more, and it waits no longer. The system's own signals never wait: it would only kill this.
/// A signal that comes while this ends already makes it end at once, and its supervisor then stops what it ran.
/// Ctrl-C can come twice at the same time: from the terminal, and from the `cell` command.
pub fn on_signal<T>(ready: impl Fn() -> Answer<T> + Send + Sync + 'static, hurry: impl Fn() + Send + 'static, end: impl Fn() + Send + Sync + 'static) {
    const TWICE: Duration = Duration::from_secs(1);
    let stands = Arc::new(Mutex::new(Ending::No));
    let does = Arc::new((ready, end));
    thread::spawn(move || loop {
        let (set, mut signal) = (signals(), 0);
        // SAFETY: both live until this returns.
        unsafe { libc::sigwait(&raw const set, &raw mut signal) };
        let asks = signal == libc::SIGINT;
        let mut now = stands.lock().unwrap();
        match *now {
            Ending::No if asks => {
                *now = Ending::Waits(Instant::now());
                let (stands, does) = (stands.clone(), does.clone());
                thread::spawn(move || {
                    let held = does.0();
                    let mut now = stands.lock().unwrap();
                    // Another signal may have ended it meanwhile.
                    if !matches!(*now, Ending::Waits(_)) {
                        return;
                    }
                    if let Err(why) = held {
                        *now = Ending::No;
                        eprintln!("{why}");
                        return;
                    }
                    *now = Ending::Ends(Instant::now());
                    drop(now);
                    does.1();
                });
            }
            Ending::Waits(since) if asks && since.elapsed() < TWICE => {}
            Ending::No | Ending::Waits(_) => {
                *now = Ending::Ends(Instant::now());
                hurry();
                let does = does.clone();
                thread::spawn(move || does.1());
            }
            Ending::Ends(since) if since.elapsed() < TWICE => {}
            Ending::Ends(_) => std::process::exit(1),
        }
    });
}

fn lock(file: &Path) -> Answer<Option<File>> {
    let at = |e: std::io::Error| format!("{}: {e}", file.display());
    let lock = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(file).map_err(at)?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(at(e)),
    }
}

/// Whether a core runs with this data, or is still on its way out.
pub(crate) fn is_held(data: &Path) -> bool {
    matches!(lock(&data.join("core.lock")), Ok(None))
}

/// A socket in the data folder, or where that path is too long, in a folder of its own.
fn open_socket(data: &Path) -> Answer<(PathBuf, UnixListener)> {
    let mut socket = data.join("core.sock");
    if socket.as_os_str().len() > SOCKET_PATH {
        socket = cell_host::socket_dir()?.join("core.sock");
    }
    let at = |e: std::io::Error| format!("{}: {e}", socket.display());
    // This core has the lock, so a socket that's there is left over.
    let _ = fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket).map_err(at)?;
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).map_err(at)?;
    Ok((socket, listener))
}

/// Runs the core because its user logged in. If one runs already, this has nothing to do, and saying so as an
/// error would only have the system try again.
pub fn serve_login() -> Answer<()> {
    let data = data_folder()?;
    if fs::create_dir_all(&data).is_ok() && lock(&data.join("core.lock"))?.is_none() {
        return Ok(());
    }
    begin(Vec::new(), true, true)
}

/// Runs the core until it's told to stop. `apart` is for one that another program starts and leaves: it says
/// how that went in one line, and ends by itself once it has nothing to do.
pub fn serve(apps: Vec<PathBuf>, apart: bool) -> Answer<()> {
    begin(apps, apart, !apart || named("CELL_KEEP").is_some())
}

/// Lets this process have as many files as it may. What a Mac starts at login gets 256, and a connection takes two or more.
fn more_files() {
    // SAFETY: both calls get a struct that lives here.
    unsafe {
        let mut limit = std::mem::zeroed::<libc::rlimit>();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) == 0 && limit.rlim_cur < 10_240 {
            // macOS says no to more than this, also when it says that there's no limit.
            limit.rlim_cur = limit.rlim_max.min(10_240);
            libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit);
        }
    }
}

fn begin(apps: Vec<PathBuf>, apart: bool, kept: bool) -> Answer<()> {
    more_files();
    let data = data_folder()?;
    let (asked, to, port) = asked_address()?;
    let (end, ended) = mpsc::channel();
    let start = |end: Sender<()>| -> Answer<_> {
        fs::create_dir_all(&data).map_err(|e| format!("{}: {e}", data.display()))?;
        let lock = lock(&data.join("core.lock"))?.ok_or_else(|| format!("Cell runs already, with the data in {}", data.display()))?;
        place_secrets(&data);
        let core = Core::new(data.clone(), named("CELL_NAME"), kept, end)?;
        let (socket, listener) = open_socket(&data)?;
        serve_socket(listener, core.clone());
        let address = if asked || !apart { Some(core.listen(to, port)?) } else { None };
        let found = json!(Found { socket: socket.clone(), pid: std::process::id() }).to_string();
        crate::replace(&data.join(FOUND), found.as_bytes())?;
        Ok((lock, core, socket, address))
    };
    let started = start(end.clone());
    if apart {
        println!("{}", json!(started.as_ref().map(drop)));
        // Whoever started this stops listening now.
        if let Ok(nowhere) = OpenOptions::new().write(true).open("/dev/null") {
            // SAFETY: both are open files of this process.
            unsafe { libc::dup2(nowhere.as_raw_fd(), libc::STDOUT_FILENO) };
        }
    }
    let (_lock, core, socket, address) = started?;
    if let Some(address) = address {
        println!("Cell runs. In a browser: {address}\nWhoever has that address can do anything here that you can. Ctrl-C stops Cell and its apps.");
    }

    let closing = core.clone();
    let (waits, hurries) = (core.clone(), core.clone());
    on_signal(
        move || told(|| waits.host().waiting(), AGAIN, || waits.ready_to_quit()),
        move || hurries.host().stop_now(None),
        move || {
            closing.close();
            let _ = end.send(());
        },
    );
    let given: Vec<_> = apps.iter().filter_map(|dir| core.listed(dir).inspect_err(|e| eprintln!("{e}")).ok()).collect();
    let resume = core.store.get().resume;
    core.run_all(core.registry.all().into_iter().filter(|e| (resume && e.on) || given.iter().any(|g| g.id == e.id)).collect());
    let copying = core.clone();
    thread::spawn(move || copying.watch_backups());
    let saving = core.clone();
    thread::spawn(move || saving.watch_saves());
    core.settle_outside();
    let watching = core.clone();
    let folder = socket.parent().filter(|f| *f != data).map(Path::to_owned);
    thread::spawn(move || watch(&watching, folder.as_deref()));
    core.look_every_day();

    let _ = ended.recv();
    let _ = fs::remove_file(data.join(FOUND));
    let _ = fs::remove_file(&socket);
    if let Some(folder) = socket.parent().filter(|f| *f != data) {
        let _ = fs::remove_dir(folder);
    }
    Ok(())
}

/// Ends a core that nobody uses, so that none is left behind.
fn watch(core: &Arc<Core>, sockets: Option<&Path>) {
    let (mut used, mut touched) = (Instant::now(), Instant::now());
    let daily = core.clone();
    thread::spawn(move || loop {
        // Not at once, so that it doesn't slow down the apps that start now.
        thread::sleep(Duration::from_secs(60));
        daily.clones.tidy();
        // A list that's slow to come holds up nothing else.
        let lists = daily.clone();
        thread::spawn(move || lists.check_markets_daily());
        daily.check_daily();
    });
    loop {
        thread::sleep(Duration::from_secs(1));
        core.watch_outside();
        if core.in_use() {
            used = Instant::now();
        } else if used.elapsed() > IDLE {
            core.close();
            let _ = core.end.send(());
            return;
        }
        if let Some(folder) = sockets.filter(|_| touched.elapsed() > Duration::from_secs(60 * 60)) {
            cell_host::touch(folder);
            touched = Instant::now();
        }
    }
}

/// Shows notifications for one app that runs by itself. Its page is in a browser, so there's nothing else of the desktop.
struct Speaks {
    notifier: Notifier,
    /// Where a browser finds it, once it runs.
    at: Arc<OnceLock<(Weak<Host>, String)>>,
}

impl Speaks {
    fn new(host: &Arc<Host>, id: &str, data: &Path) -> Self {
        let (host, id) = (Arc::downgrade(host), id.to_owned());
        let pressed = move |key: String, button: Option<String>| {
            if let Some(Err(e)) = host.upgrade().map(|h| h.press(&id, Press::Notification { id: key, button, data: json!(null) })) {
                eprintln!("{e}");
            }
        };
        Self { notifier: Notifier::new(data.join("notifications"), pressed), at: Arc::default() }
    }
}

impl Native for Speaks {
    fn show(&self, app: &App, icon: Option<&Path>, note: &Note) -> Answer<()> {
        let buttons = note.buttons.iter().map(|b| (b.id.clone(), b.label.clone())).collect();
        self.notifier.show(Notice { key: note.id.clone(), app: app.name.clone(), icon: icon.map(Path::to_owned), title: note.title.clone(), body: note.body.clone(), buttons, silent: note.silent })
    }
    fn remove(&self, _: &App, id: &str) {
        self.notifier.remove(id);
    }
    fn come(&self, app: &App, window: Option<&str>, note: &Note) {
        let path = note.path.as_deref().or_else(|| app.windows.get(window?).map(|w| w.path.as_str())).unwrap_or("/");
        let Some((host, at)) = self.at.get() else { return };
        let Some(Ok((_, path))) = host.upgrade().map(|h| h.way_in(&app.id, path)) else { return };
        let _ = Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(format!("{at}{path}")).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    fn has_dialogs(&self) -> bool {
        false
    }
    fn ask(&self, _: &App, _: &Ask) -> Answer<Option<Vec<PathBuf>>> {
        Ok(None)
    }
}

struct Alone {
    host: Arc<Host>,
    access: Access,
}

impl Inside for Alone {
    fn host(&self) -> Arc<Host> {
        self.host.clone()
    }
    fn access(&self) -> &Access {
        &self.access
    }
    fn core(&self) -> Option<&Arc<Core>> {
        None
    }
}

/// Runs one app in this process until it's told to stop, apart from any core and with its own data. What the
/// app prints goes to stdout, and everything else to stderr.
pub fn run(dir: &Path) -> Answer<()> {
    let app = App::load(dir)?;
    let all = data_folder()?;
    let data = if std::env::var_os("CELL_DATA").is_some() { all.clone() } else { all.with_file_name(&app.id) };
    place_secrets(&all);
    let (_, to, port) = asked_address()?;
    let (end, ended) = mpsc::channel();
    let failed = end.clone();
    let host = Arc::new(Host::new(Tools::from_env(), &data, move |event| match event {
        Event::Log { line, .. } if line.source == "worker" => drop(writeln!(std::io::stdout(), "{}", line.text)),
        Event::Log { line, .. } => eprintln!("{}: {}", line.source, line.text),
        Event::Status { status: Status::Failed { reason, again: None }, .. } => drop(failed.send(Err(reason))),
        Event::Status { .. } | Event::Schedules { .. } | Event::Containers { .. } | Event::Menus { .. } | Event::Waiting => {}
    })?);
    let speaks = Speaks::new(&host, &app.id, &data);
    let at = speaks.at.clone();
    host.on_native(speaks);
    let (waits, hurries, id) = (host.clone(), host.clone(), app.id.clone());
    on_signal(
        move || told(|| waits.waiting(), AGAIN, || {
            let ready = waits.settle(std::slice::from_ref(&id), StopsFor::Quit)?;
            waits.finish();
            Ok(ready)
        }),
        move || hurries.stop_now(None),
        move || drop(end.send(Ok(()))),
    );
    let result = (|| {
        host.start(dir)?;
        let access = Access::load(&host.state_dir(&app.id), named("CELL_NAME").as_deref())?;
        let listener = access.bind(to, port)?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let mut windows: Vec<_> = app.windows.iter().filter(|(_, w)| w.open).map(|(name, w)| (name.as_str(), w.path.as_str())).collect();
        if windows.is_empty() {
            windows.push(("main", "/"));
        }
        for (name, path) in &windows {
            let which = if windows.len() > 1 { format!(", {name}") } else { String::new() };
            eprintln!("{}{which}: http://{}:{port}{}", app.name, access.name(&app.id), host.way_in(&app.id, path)?.1);
        }
        let _ = at.set((Arc::downgrade(&host), format!("http://{}:{port}", access.name(&app.id))));
        serve_port(listener, Arc::new(Alone { host: host.clone(), access }));
        ended.recv().unwrap_or(Ok(()))
    })();
    host.close();
    result
}

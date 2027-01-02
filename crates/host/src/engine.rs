//! Containers, on the Docker engine that is on this computer already, such as OrbStack's. workerd starts them itself:
//! one for each Durable Object that asks, through `ctx.container`, as on Cloudflare. The host builds the images, stands
//! between workerd and the engine, and takes away whatever a run leaves behind. A container can't get to this computer or
//! its network, unless its worker may: `walls.sh` sees to that.
//!
//! An app starts whether there is an engine or not. Only what needs a container waits for its image, or fails.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpStream};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};

use crate::config::{App, Container, ImageOf, Network, Source};
use crate::http::Head;
use crate::random_hex;
use crate::tend::{Cancel, Errand};

mod standing;
use standing::Service;
pub use standing::{Beside, Kept, volumes};

/// What workerd runs beside each container, to carry its traffic. The same one as Wrangler 4.177.
pub(crate) const SIDECAR: &str =
    "cloudflare/proxy-everything:3cb1195@sha256:0ef6716c52430096900b150d84a3302057d6cd2319dae7987128c85d0733e3c8";
const WALLS: &str = include_str!("walls.sh");
/// What the walls say once they are up, and what they end with when they can't be.
const UP: &str = "cell: walls are up";
const NO_WALLS: i64 = 97;
/// Where app.json would let a class's containers out.
const WHERE: &str = "for the container of that class";
/// Every address that isn't on the public internet.
const CLOSED: &str = "0.0.0.0/8 10.0.0.0/8 100.64.0.0/10 169.254.0.0/16 172.16.0.0/12 192.0.0.0/24 192.168.0.0/16 198.18.0.0/15 224.0.0.0/4 240.0.0.0/4";
/// The label that workerd puts on all that it makes in a session.
const SESSION: &str = "dev.workerd.session";
/// Cell's own labels: the app, and which of its classes. What's saved from a container gets them too.
const APP: &str = "dev.cell.app";
const CLASS: &str = "dev.cell.class";
/// How workerd names what a container was saved as.
const SAVED: &str = "workerd-container-snap-";
/// The folder, beside the apps' own, with a note for each run whose containers may still be there.
const NOTES: &str = "supervisor.containers";
/// No request of this file's own takes long, so an engine that hangs doesn't keep an app from closing.
const PATIENCE: Duration = Duration::from_secs(15);
/// How long one image can take to build.
const BUILD: Duration = Duration::from_secs(60 * 60);
/// How long containers have to finish when Cell itself ends, whatever app.json says: nobody waits an hour for that.
pub(crate) const LAST: Duration = Duration::from_secs(10);
/// How often to look for an engine that isn't there, and how soon to build again what didn't build.
const AGAIN: Duration = Duration::from_secs(3);

/// Where workerd finds the engine, which is a socket of the host's and not the engine's own, and what this run is called.
pub struct Gate {
    pub socket: PathBuf,
    pub session: String,
    /// Where workerd finds each of the app's own containers that has a port.
    pub doors: BTreeMap<String, PathBuf>,
}

fn repository(app: &str) -> String {
    format!("cell/{app}")
}

/// The name of an app's image. Classes can be in capitals, and only what's after the colon can be too.
pub(crate) fn tag(app: &str, worker: &str, class: &str, image: Option<&str>) -> String {
    // A service's, which has no worker. No worker is called this.
    let worker = if worker.is_empty() { "service." } else { worker };
    format!("{}:{worker}.{}{}", repository(app), class.replace('$', "-"), image.map_or(String::new(), |i| format!(".{i}")))
}

/// Where an image's Dockerfile is, and the folder that it can copy from.
pub(crate) fn places(i: &ImageOf, dir: &Path, within: Option<&Path>) -> Result<(PathBuf, PathBuf), String> {
    let real = |what: &str, path: PathBuf, fits: fn(&Path) -> bool| match path.canonicalize() {
        Ok(real) if !fits(&real) => Err(format!("{}.{what}: {} isn't what it should be", i.at(), path.display())),
        Ok(real) if within.is_some_and(|w| !real.starts_with(w)) => Err(format!("{}.{what}: {} leads out of the app's folder", i.at(), path.display())),
        Ok(real) => Ok(real),
        Err(_) => Err(format!("{}.{what}: there is no {}", i.at(), path.display())),
    };
    let file = real("dockerfile", dir.join(&i.image.dockerfile), Path::is_file)?;
    let context = match &i.image.context {
        Some(folder) => real("context", dir.join(folder), Path::is_dir)?,
        None => file.parent().expect("a file is in a folder").to_owned(),
    };
    Ok((file, context))
}

// --- The engine itself ---

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Docker {
    program: PathBuf,
    socket: PathBuf,
}

/// Where programs for containers usually are. An app that's opened from the Dock has a short PATH.
fn usual() -> Vec<PathBuf> {
    let home = std::env::home_dir().unwrap_or_default();
    let mut all: Vec<_> = std::env::var_os("PATH").iter().flat_map(std::env::split_paths).collect();
    all.extend(["/usr/local/bin".into(), "/opt/homebrew/bin".into(), home.join(".orbstack/bin"), home.join(".docker/bin"), "/Applications/Docker.app/Contents/Resources/bin".into()]);
    all
}

/// What people call the engine at a socket.
fn called(socket: &Path) -> &'static str {
    let path = socket.to_string_lossy();
    if path.contains("orbstack") {
        "OrbStack"
    } else if path.contains("colima") {
        "Colima"
    } else if path.contains("/.docker/") {
        "Docker Desktop"
    } else {
        "Docker"
    }
}

impl Docker {
    fn answers(&self) -> io::Result<()> {
        match call(&self.socket, "GET", "/_ping")? {
            (200, _) => Ok(()),
            (status, _) => Err(io::Error::other(format!("it answers with {status}"))),
        }
    }

    /// The engine that someone uses on this computer, if it runs. If not, what to do about that.
    fn find() -> Result<Self, String> {
        let dirs = usual();
        let Some(program) = dirs.iter().map(|dir| dir.join("docker")).find(|p| p.is_file()) else {
            let get = if cfg!(target_os = "macos") { "there is no OrbStack or Docker on this computer. Install one of them and open it" } else { "there is no Docker on this computer. Install it and start it" };
            return Err(format!("This app runs containers, and {get}, and it goes on by itself."));
        };
        let home = std::env::home_dir().unwrap_or_default();
        let told = std::env::var("DOCKER_HOST").ok().filter(|h| !h.is_empty());
        let address = told.clone().or_else(|| {
            let out = Command::new(&program).args(["context", "inspect", "--format", "{{.Endpoints.docker.Host}}"]).output().ok()?;
            out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        });
        let mut sockets = Vec::new();
        match address.as_deref().map(|a| a.strip_prefix("unix://").ok_or(a)) {
            Some(Ok(path)) => sockets.push(PathBuf::from(path)),
            Some(Err(elsewhere)) if !elsewhere.is_empty() => {
                return Err(format!("This app runs containers, and Docker is set to use {elsewhere}. Cell can only use one on this computer."));
            }
            _ => {}
        }
        if told.is_none() {
            sockets.extend([home.join(".orbstack/run/docker.sock"), home.join(".docker/run/docker.sock"), home.join(".colima/default/docker.sock"), "/var/run/docker.sock".into()]);
        }
        let mut why = None;
        for socket in sockets {
            let docker = Self { program: program.clone(), socket };
            match docker.answers() {
                Ok(()) => return Ok(docker),
                Err(e) => drop(why.get_or_insert((docker.socket, e.kind()))),
            }
        }
        let (socket, kind) = why.expect("at least one was tried");
        if kind == io::ErrorKind::PermissionDenied {
            return Err(format!("This app runs containers, and you aren't allowed to use the Docker at {}. Its group, docker, has to have you in it.", socket.display()));
        }
        Err(format!("This app runs containers, and {} isn't running. Start it, and the app goes on by itself.", called(&socket)))
    }

    fn get(&self, path: &str) -> Result<Value, String> {
        match call(&self.socket, "GET", path).map_err(|e| e.to_string())? {
            (200, body) => serde_json::from_str(&body).map_err(|e| e.to_string()),
            (_, body) => Err(said(&body)),
        }
    }

    fn delete(&self, path: &str) -> Result<(), String> {
        match call(&self.socket, "DELETE", path).map_err(|e| e.to_string())? {
            (200..=299 | 404, _) => Ok(()),
            (_, body) => Err(said(&body)),
        }
    }

    /// The id of an image, and how large it is.
    fn image(&self, name: &str) -> Option<(String, u64)> {
        let it = self.get(&format!("/images/{name}/json")).ok()?;
        Some((it["Id"].as_str()?.to_owned(), it["Size"].as_u64().unwrap_or(0)))
    }

    /// What runs in a session, the sidecars too.
    fn containers(&self, session: &str) -> Vec<Value> {
        let all = self.get(&format!("/containers/json?filters={}", percent(&json!({ "label": [format!("{SESSION}={session}")] }).to_string())));
        all.ok().and_then(|all| all.as_array().cloned()).unwrap_or_default()
    }

    fn images(&self, label: &str) -> Result<Vec<Value>, String> {
        let all = self.get(&format!("/images/json?shared-size=1&filters={}", percent(&json!({ "label": [label] }).to_string())))?;
        Ok(all.as_array().cloned().unwrap_or_default())
    }

    /// Builds one of an app's images, and gives back its id and size. What Docker has already takes well under a second.
    fn build(&self, app: &App, i: &ImageOf, dir: &Path, within: Option<&Path>, cancel: &Cancel, heard: &dyn Fn(&str)) -> Result<(String, u64), String> {
        let (file, context) = places(i, dir, within)?;
        let (tag, label) = (tag(&app.id, i.worker, i.class, i.name), format!("{APP}={}", app.id));
        let called = i.name.map_or(format!("The image of {}", i.class), |name| format!("The image {name} of {}", i.class));
        self.run(&["build", "--label", &label, "--tag", &tag, "--file", &file.to_string_lossy(), &context.to_string_lossy()], cancel, heard)
            .map_err(|e| format!("{called} can't be built.\n{e}"))?;
        self.image(&tag).ok_or_else(|| format!("{called} isn't there after its build"))
    }

    /// Runs the command that people use themselves, since only that one builds images the way they expect.
    fn run(&self, args: &[&str], cancel: &Cancel, heard: &dyn Fn(&str)) -> Result<(), String> {
        let host = format!("unix://{}", self.socket.display());
        // It looks for helpers of its own, such as the one that has the passwords for registries.
        let path = std::env::join_paths(usual()).unwrap_or_default();
        let env = [("DOCKER_HOST", host.as_str()), ("PATH", &path.to_string_lossy()), ("BUILDKIT_PROGRESS", "plain"), ("BUILDX_NO_DEFAULT_ATTESTATIONS", "1")];
        let program = self.program.to_string_lossy();
        let errand = Errand { env: &env, ..Errand::new(&program, args, Path::new("/"), BUILD) };
        let done = errand.run(cancel, heard).map_err(|e| format!("{program}: {e}"))?;
        cancel.check()?;
        if done.ok { Ok(()) } else { Err(done.last.join("\n")) }
    }
}

/// The engine's own words for what went wrong.
fn said(body: &str) -> String {
    serde_json::from_str::<Value>(body).ok().and_then(|v| v["message"].as_str().map(str::to_owned)).unwrap_or_else(|| body.trim().to_owned())
}

// --- What an app has of it ---

/// How far an image is.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum Built {
    /// For an engine, or for the app to start.
    Waiting,
    Building { line: String },
    Ready { bytes: u64 },
    Failed { reason: String },
}

#[derive(Debug, Serialize)]
pub struct Image {
    pub worker: String,
    pub class: String,
    /// Nothing for the one that needs no name.
    pub name: Option<String>,
    pub built: Built,
}

/// A container that runs, or what one was saved as.
#[derive(Debug, Serialize)]
pub struct Box {
    /// The Durable Object's id, or the name of what was saved.
    pub id: String,
    /// The class that it belongs to, with its worker.
    pub class: String,
    /// When it was made, in milliseconds since 1970.
    pub since: i64,
    /// Its memory, or the room on the disk that's its own.
    pub bytes: u64,
}

/// What an app's containers are like now.
#[derive(Debug, Serialize)]
pub struct Shown {
    /// What the engine is called, if it runs.
    pub engine: Option<&'static str>,
    /// What keeps the app from having its containers, in words.
    pub trouble: Option<String>,
    pub images: Vec<Image>,
    /// The app's own, that run beside it.
    pub beside: Vec<Beside>,
    pub running: Vec<Box>,
    pub saved: Vec<Box>,
}

/// One thing that has to be there before a container can start: an image of the app's, or the sidecar.
#[derive(Default)]
struct Piece {
    built: Mutex<Option<Built>>,
    /// What was built last, or when that failed. Who has this builds.
    turn: Mutex<(Option<String>, Option<Instant>)>,
    cancel: Cancel,
}

/// One run of an app that has containers.
struct Run {
    app: App,
    dir: PathBuf,
    within: Option<PathBuf>,
    gate: Gate,
    state: PathBuf,
    /// By the image's tag.
    pieces: BTreeMap<String, Piece>,
    over: AtomicBool,
    /// The engines that were asked for a container, for whoever clears up.
    noted: Mutex<Vec<PathBuf>>,
    /// How many containers are being made right now.
    making: Mutex<usize>,
    changed: Condvar,
    /// What the app's log says already.
    told: Mutex<Option<String>>,
    /// Once it's told to stop: until when its containers can go on.
    finishing: Mutex<Option<i64>>,
    /// Whether the app still waits for that.
    waits: AtomicBool,
    /// Someone doesn't want to wait for that.
    hurry: AtomicBool,
    /// The app's own containers, by the names of their services.
    beside: BTreeMap<String, Service>,
    /// Where calls for those come in.
    doors: Mutex<Vec<PathBuf>>,
    /// Who has this makes the network that they share.
    network: Mutex<()>,
}

impl Run {
    fn is_over(&self) -> bool {
        self.over.load(Ordering::SeqCst)
    }
}

pub(crate) struct Engine {
    docker: Mutex<Option<Docker>>,
    runs: Mutex<HashMap<String, Arc<Run>>>,
    /// Apps whose workerd fell over, and is about to come back to the containers that it had: the run's name, and the
    /// engines they're on.
    orphans: Mutex<HashMap<String, (String, Vec<PathBuf>)>>,
    /// How many runs that ended are still being cleared up.
    ending: (Mutex<usize>, Condvar),
    state: PathBuf,
    sockets: PathBuf,
    log: std::boxed::Box<dyn Fn(&str, String) + Send + Sync>,
    news: std::boxed::Box<dyn Fn(&str) + Send + Sync>,
}

const ENDED: &str = "the app stopped";

impl Engine {
    /// `log` adds a line to an app's log, and `news` says that an app's containers changed.
    pub fn new(state: &Path, sockets: &Path, log: impl Fn(&str, String) + Send + Sync + 'static, news: impl Fn(&str) + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            docker: Mutex::default(), runs: Mutex::default(), orphans: Mutex::default(), ending: Default::default(),
            state: state.to_owned(), sockets: sockets.to_owned(),
            log: std::boxed::Box::new(log), news: std::boxed::Box::new(news),
        })
    }

    /// Makes an app's gate, and its images and its own containers in the background. `secrets` are those that the
    /// containers need, as far as they're set.
    pub fn open(self: &Arc<Self>, app: &App, dir: &Path, within: Option<&Path>, secrets: &BTreeMap<String, String>) -> Result<Gate, String> {
        let name = random_hex()?[..12].to_owned();
        let socket = self.sockets.join(format!("c-{name}.sock"));
        let listener = UnixListener::bind(&socket).map_err(|e| format!("{}: {e}", socket.display()))?;
        // workerd takes up what runs under the name that it's given.
        let (session, noted) = self.orphans.lock().unwrap().remove(&app.id).unwrap_or_else(|| (format!("cell-{name}"), Vec::new()));
        let pieces = app.images().iter().map(|i| tag(&app.id, i.worker, i.class, i.name)).chain(standing::images(app)).chain([SIDECAR.to_owned()]).map(|t| (t, Piece::default())).collect();
        let run = Arc::new(Run {
            app: app.clone(), dir: dir.to_owned(), within: within.map(Path::to_owned), pieces,
            gate: Gate { socket: socket.clone(), session: session.clone(), doors: BTreeMap::new() },
            beside: app.standing().into_iter().map(|(name, s)| (name.to_owned(), Service::new(s, secrets))).collect(), network: Mutex::default(), doors: Mutex::default(),
            state: self.state.clone(), over: false.into(),
            noted: noted.into(), making: Mutex::default(), changed: Condvar::new(), told: Mutex::default(),
            finishing: Mutex::default(), waits: false.into(), hurry: false.into(),
        });
        self.runs.lock().unwrap().insert(app.id.clone(), run.clone());
        let (engine, at) = (self.clone(), run.clone());
        thread::spawn(move || {
            for from in listener.incoming().map_while(Result::ok) {
                if at.is_over() {
                    return;
                }
                let (engine, run) = (engine.clone(), at.clone());
                thread::spawn(move || engine.pass(from, &run));
            }
        });
        let doors = self.stand_up(&run, &name)?;
        run.doors.lock().unwrap().extend(doors.values().cloned());
        let engine = self.clone();
        thread::spawn(move || engine.make_ready(&run));
        Ok(Gate { socket, session, doors })
    }

    /// Ends an app's part in this. What it left is cleared up in the background, and `close` waits for that.
    pub fn leave(self: &Arc<Self>, id: &str) {
        let run = self.end(id);
        let orphan = self.orphans.lock().unwrap().remove(id);
        let Some((session, _)) = run.as_ref().map(|r| (r.gate.session.clone(), r.noted.lock().unwrap().clone())).or(orphan).filter(|(_, noted)| !noted.is_empty()) else { return };
        *self.ending.0.lock().unwrap() += 1;
        let engine = self.clone();
        thread::spawn(move || {
            if let Some(run) = run {
                let making = run.making.lock().unwrap();
                let _ = run.changed.wait_timeout_while(making, PATIENCE, |n| *n > 0);
            }
            // The supervisor did this as soon as workerd was gone. This is for one that was only just being made.
            clear_up(&engine.state, &session, true);
            *engine.ending.0.lock().unwrap() -= 1;
            engine.ending.1.notify_all();
        });
    }

    /// The same for one whose workerd fell over by itself. Its containers go on: the next workerd takes them up.
    pub fn orphan(&self, id: &str) {
        let Some(run) = self.end(id) else { return };
        let noted = run.noted.lock().unwrap().clone();
        if !noted.is_empty() {
            self.orphans.lock().unwrap().insert(id.to_owned(), (run.gate.session.clone(), noted));
        }
    }

    fn end(&self, id: &str) -> Option<Arc<Run>> {
        let run = self.runs.lock().unwrap().remove(id)?;
        run.over.store(true, Ordering::SeqCst);
        run.pieces.values().for_each(|p| p.cancel.cancel());
        drop(run.making.lock().unwrap());
        run.changed.notify_all();
        run.beside.values().for_each(|s| s.wake());
        // Wakes the threads that wait for the next one.
        for door in [&run.gate.socket].into_iter().chain(&*run.doors.lock().unwrap()) {
            let _ = UnixStream::connect(door);
            let _ = fs::remove_file(door);
        }
        Some(run)
    }

    /// Tells an app's containers to finish, and waits for those that app.json gives time to. `most` is how long they have
    /// at the most. The app itself goes on meanwhile, since what they do may need it.
    pub fn finish(&self, id: &str, most: Option<Duration>) {
        let Some(run) = self.runs.lock().unwrap().get(id).cloned() else { return };
        let Some(docker) = self.docker.lock().unwrap().clone().filter(|_| !run.noted.lock().unwrap().is_empty()) else { return };
        let grace = |class: &str| {
            let given = run.app.containers().into_iter().find(|(w, c, _)| format!("{w}.{c}") == class).and_then(|(_, _, c)| c.grace).unwrap_or(0);
            Duration::from_secs(given.into()).min(most.unwrap_or(Duration::MAX))
        };
        let all: Vec<_> = docker.containers(&run.gate.session).into_iter().filter_map(|c| {
            let time = grace(c["Labels"][CLASS].as_str()?);
            (!time.is_zero()).then(|| (c["Id"].as_str().unwrap_or_default().to_owned(), time))
        }).collect();
        let Some(longest) = all.iter().map(|(_, time)| *time).max() else { return };
        *run.finishing.lock().unwrap() = Some(crate::clock::now() + longest.as_millis() as i64);
        run.waits.store(true, Ordering::SeqCst);
        (self.news)(id);
        for (container, time) in &all {
            let (socket, path) = (docker.socket.clone(), format!("/containers/{container}/stop?t={}", time.as_secs().max(1)));
            // The engine answers once it has stopped.
            thread::spawn(move || ask(&socket, "POST", &path, None));
        }
        let end = Instant::now() + longest;
        while !run.is_over() && !run.hurry.load(Ordering::SeqCst) && Instant::now() < end {
            let left = docker.containers(&run.gate.session);
            if !left.iter().any(|c| all.iter().any(|(id, _)| c["Id"] == **id)) {
                break;
            }
            thread::sleep(Duration::from_millis(200));
        }
        run.waits.store(false, Ordering::SeqCst);
        (self.news)(id);
    }

    /// The same for every app, when Cell ends. Only where someone can see that and choose otherwise, they have all the
    /// time that app.json gives them.
    pub fn finish_all(&self, seen: bool) {
        let all: Vec<_> = self.runs.lock().unwrap().keys().cloned().collect();
        thread::scope(|scope| all.iter().for_each(|id| drop(scope.spawn(move || self.finish(id, (!seen).then_some(LAST))))));
    }

    /// The apps whose containers finish what they do now, and until when they can, in milliseconds since 1970.
    pub fn finishing(&self) -> Vec<(String, i64)> {
        self.runs.lock().unwrap().iter().filter(|(_, run)| run.waits.load(Ordering::SeqCst)).filter_map(|(id, run)| Some((id.clone(), (*run.finishing.lock().unwrap())?))).collect()
    }

    /// Stops waiting for an app's containers.
    pub fn hurry(&self, id: &str) {
        if let Some(run) = self.runs.lock().unwrap().get(id) {
            run.hurry.store(true, Ordering::SeqCst);
        }
    }

    /// Builds an app's images before it starts, for example while the version before it still runs. Without an engine
    /// there's nothing to do yet.
    pub fn build(&self, app: &App, dir: &Path, within: Option<&Path>, cancel: &Cancel, heard: &dyn Fn(&str)) -> Result<(), String> {
        if !app.has_containers() {
            return Ok(());
        }
        match self.docker() {
            Ok(docker) => {
                app.images().iter().try_for_each(|i| docker.build(app, i, dir, within, cancel, heard).map(drop))?;
                let named = app.standing().into_iter().filter_map(|(_, s)| match &s.image { Source::Name(name) => Some(name), Source::Build(_) => None });
                named.filter(|name| docker.image(name).is_none()).try_for_each(|name| docker.run(&["pull", name], cancel, heard).map_err(|e| format!("The image {name} can't be fetched.\n{e}")))
            }
            Err(why) => {
                heard(&format!("Its images are built later. {why}"));
                Ok(())
            }
        }
    }

    /// Once every app has stopped.
    pub fn close(self: &Arc<Self>) {
        let left: Vec<_> = self.runs.lock().unwrap().keys().chain(self.orphans.lock().unwrap().keys()).cloned().collect();
        left.iter().for_each(|id| self.leave(id));
        let _ = self.ending.1.wait_timeout_while(self.ending.0.lock().unwrap(), PATIENCE * 2, |n| *n > 0);
    }

    /// The engine, which someone may have started, stopped or changed since the last time.
    fn docker(&self) -> Result<Docker, String> {
        let mut known = self.docker.lock().unwrap();
        if let Some(docker) = known.as_ref().filter(|d| d.answers().is_ok()) {
            return Ok(docker.clone());
        }
        *known = None;
        let found = Docker::find()?;
        *known = Some(found.clone());
        drop(known);
        self.clear_up_old();
        if self.state.join(NOTES).exists() {
            self.clear_up_kept(&found);
        }
        Ok(found)
    }

    /// Takes away what's left of runs whose host was killed.
    pub fn clear_up_old(&self) {
        let mut live: Vec<_> = self.runs.lock().unwrap().values().map(|r| r.gate.session.clone()).collect();
        live.extend(self.orphans.lock().unwrap().values().map(|(session, _)| session.clone()));
        for note in fs::read_dir(self.state.join(NOTES)).into_iter().flatten().flatten() {
            let session = note.file_name().to_string_lossy().into_owned();
            if !live.contains(&session) {
                clear_up(&self.state, &session, true);
            }
        }
    }

    /// Builds all that an app needs, as soon as there is an engine.
    fn make_ready(&self, run: &Run) {
        loop {
            let went: Vec<_> = thread::scope(|scope| {
                let all: Vec<_> = run.pieces.keys().map(|tag| scope.spawn(move || self.need(run, tag))).collect();
                all.into_iter().map(|one| one.join().unwrap_or_else(|_| Err(Trouble::Image(String::new())))).collect()
            });
            let waits = went.iter().any(|r| matches!(r, Err(Trouble::Engine(_))));
            if !waits {
                if went.iter().all(Result::is_ok) {
                    self.tidy(run);
                }
                return;
            }
            let making = run.making.lock().unwrap();
            let _ = run.changed.wait_timeout_while(making, AGAIN, |_| !run.is_over());
            if run.is_over() {
                return;
            }
        }
    }

    /// Takes away images that the app had before, and that nothing uses any more.
    fn tidy(&self, run: &Run) {
        let Ok(docker) = self.docker() else { return };
        for image in docker.images(&format!("{APP}={}", run.app.id)).unwrap_or_default() {
            let names: Vec<_> = image["RepoTags"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|n| *n != "<none>:<none>").collect();
            if names.is_empty() {
                let _ = docker.delete(&format!("/images/{}", image["Id"].as_str().unwrap_or_default()));
            }
            for old in names.iter().filter(|n| n.starts_with(&format!("{}:", repository(&run.app.id))) && !run.pieces.contains_key(**n)) {
                let _ = docker.delete(&format!("/images/{old}"));
            }
        }
    }

    /// Waits until an image is there, and builds it if it has to. Gives back what to start.
    fn need(&self, run: &Run, tag: &str) -> Result<String, Trouble> {
        let piece = &run.pieces[tag];
        let set = |built: Built| {
            let old = piece.built.lock().unwrap().replace(built.clone());
            // Each line of a build would be too much.
            if old.as_ref().map(std::mem::discriminant) != Some(std::mem::discriminant(&built)) {
                (self.news)(&run.app.id);
            }
        };
        let mut turn = piece.turn.lock().unwrap();
        if run.is_over() {
            return Err(Trouble::Image(ENDED.into()));
        }
        let docker = self.docker().map_err(|e| {
            self.tell(run, &e);
            set(Built::Waiting);
            Trouble::Engine(e)
        })?;
        if let Some((id, _)) = turn.0.as_ref().and_then(|id| docker.image(id)) {
            return Ok(id);
        }
        if let (Some(at), Some(Built::Failed { reason })) = (turn.1, &*piece.built.lock().unwrap())
            && at.elapsed() < AGAIN
        {
            return Err(Trouble::Image(reason.clone()));
        }
        let heard = |line: &str| set(Built::Building { line: line.to_owned() });
        let made = match run.app.images().into_iter().find(|i| crate::engine::tag(&run.app.id, i.worker, i.class, i.name) == tag) {
            Some(i) => {
                heard("");
                let before = docker.image(tag);
                let now = docker.build(&run.app, &i, &run.dir, run.within.as_deref(), &piece.cancel, &heard);
                // The last one has no name any more. While something still uses it, it stays until the next time.
                if let (Some((old, _)), Ok((new, _))) = (before, &now)
                    && old != *new
                {
                    let _ = docker.delete(&format!("/images/{old}"));
                }
                now
            }
            None => docker.image(tag).map(Ok).unwrap_or_else(|| {
                heard("");
                let called = if tag == SIDECAR { "The image that carries what containers send and get" } else { &format!("The image {tag}") };
                docker.run(&["pull", tag], &piece.cancel, &heard).map_err(|e| format!("{called} can't be fetched.\n{e}"))?;
                docker.image(tag).ok_or_else(|| format!("{called} isn't there after it was fetched"))
            }),
        };
        match made {
            Ok((id, bytes)) => {
                *turn = (Some(id.clone()), None);
                set(Built::Ready { bytes });
                *run.told.lock().unwrap() = None;
                // Who named it gets what was built, whatever someone else calls by that name meanwhile.
                Ok(if tag == SIDECAR { tag.to_owned() } else { id })
            }
            Err(_) if run.is_over() => Err(Trouble::Image(ENDED.into())),
            Err(e) => {
                *turn = (None, Some(Instant::now()));
                set(Built::Failed { reason: e.clone() });
                self.tell(run, &e);
                Err(Trouble::Image(e))
            }
        }
    }

    /// Says what's wrong in the app's log, since a worker hears only that its container didn't start. Once is enough.
    fn tell(&self, run: &Run, what: &str) {
        let mut told = run.told.lock().unwrap();
        if told.as_deref() != Some(what) {
            *told = Some(what.to_owned());
            drop(told);
            (self.log)(&run.app.id, what.to_owned());
        }
    }

    /// What keeps an app that runs from having its containers, if anything does. Quick enough to ask all the time.
    pub fn trouble(&self, id: &str) -> Option<String> {
        let run = self.runs.lock().unwrap().get(id)?.clone();
        self.docker().err().or_else(|| failed(&run))
    }

    pub fn show(&self, app: &App) -> Shown {
        let run = self.runs.lock().unwrap().get(&app.id).cloned();
        let docker = self.docker();
        let all = app.images();
        let images = all.iter().map(|i| {
            let tag = tag(&app.id, i.worker, i.class, i.name);
            let built = run.as_ref().and_then(|r| r.pieces.get(&tag)?.built.lock().unwrap().clone());
            // While the app is stopped there can still be the one from the last time.
            let built = built.or_else(|| Some(Built::Ready { bytes: docker.as_ref().ok()?.image(&tag)?.1 })).unwrap_or(Built::Waiting);
            Image { worker: i.worker.into(), class: i.class.into(), name: i.name.map(str::to_owned), built }
        });
        let images = images.collect();
        let trouble = docker.as_ref().err().cloned().or_else(|| failed(run.as_ref()?));
        let beside = self.show_beside(app, run.as_deref(), docker.as_ref().ok());
        let (running, saved) = docker.as_ref().map_or_else(|_| Default::default(), |d| (boxes(d, run.as_ref().map(|r| r.gate.session.as_str())), saved(d, &app.id)));
        Shown { engine: docker.ok().map(|d| called(&d.socket)), trouble, images, beside, running, saved }
    }

    /// Deletes what one of an app's containers was saved as.
    pub fn delete_saved(&self, id: &str, name: &str) -> Result<(), String> {
        let docker = self.docker()?;
        if !saved(&docker, id).iter().any(|s| s.id == name) {
            return Err(format!("there is no {name}"));
        }
        docker.delete(&format!("/images/{name}"))
    }

    /// Takes an app's images away. They can be built again. What its containers were saved as stays.
    pub fn forget(&self, id: &str) {
        let Ok(docker) = self.docker() else { return };
        for image in docker.images(&format!("{APP}={id}")).unwrap_or_default() {
            for name in image["RepoTags"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|n| n.starts_with(&format!("{}:", repository(id)))) {
                let _ = docker.delete(&format!("/images/{name}"));
            }
        }
    }
}

enum Trouble {
    /// There is none now, and there may be one later.
    Engine(String),
    Image(String),
}

fn failed(run: &Run) -> Option<String> {
    run.pieces.values().find_map(|p| match &*p.built.lock().unwrap() {
        Some(Built::Failed { reason }) => Some(reason.clone()),
        _ => None,
    }).or_else(|| run.beside.values().find_map(Service::failed))
}

/// An app's containers that run now.
fn boxes(docker: &Docker, session: Option<&str>) -> Vec<Box> {
    let Some(session) = session else { return Vec::new() };
    let all: Vec<_> = docker.containers(session).into_iter().filter(|c| c["Labels"][CLASS].is_string()).collect();
    let memory = |id: &str| docker.get(&format!("/containers/{id}/stats?stream=false&one-shot=true")).ok().and_then(|s| s["memory_stats"]["usage"].as_u64()).unwrap_or(0);
    thread::scope(|scope| {
        let ours: Vec<_> = all.iter().map(|c| {
            scope.spawn(move || {
                let name = c["Names"][0].as_str().unwrap_or_default();
                Box {
                    id: name.rsplit('-').next().unwrap_or_default().to_owned(),
                    class: c["Labels"][CLASS].as_str().unwrap_or_default().to_owned(),
                    since: c["Created"].as_i64().unwrap_or(0) * 1000,
                    bytes: memory(c["Id"].as_str().unwrap_or_default()),
                }
            })
        }).collect();
        ours.into_iter().filter_map(|one| one.join().ok()).collect()
    })
}

fn saved(docker: &Docker, id: &str) -> Vec<Box> {
    let all = docker.images(&format!("{APP}={id}")).unwrap_or_default();
    let mut all: Vec<_> = all.iter().filter_map(|i| {
        let name = i["RepoTags"].as_array()?.iter().filter_map(Value::as_str).find(|n| n.starts_with(SAVED))?;
        let shared = i["SharedSize"].as_u64().unwrap_or(0);
        Some(Box {
            id: name.to_owned(),
            class: i["Labels"][CLASS].as_str().unwrap_or_default().to_owned(),
            since: i["Created"].as_i64().unwrap_or(0) * 1000,
            bytes: i["Size"].as_u64().unwrap_or(0).saturating_sub(shared),
        })
    }).collect();
    all.sort_by_key(|s| -s.since);
    all
}

// --- While it runs: what workerd asks of the engine goes through here ---

impl Engine {
    /// One request and its answer. Each has a connection of its own, so that nothing after the first request goes by
    /// unread.
    fn pass(&self, from: UnixStream, run: &Run) -> io::Result<()> {
        let mut reader = BufReader::new(from.try_clone()?);
        let head = Head::read(&mut reader)?;
        let (path, query) = head.target.split_once('?').unwrap_or((&head.target, ""));
        let upgrades = head.get("connection").is_some_and(|c| c.to_ascii_lowercase().contains("upgrade"));
        let mut body = None;
        let mut making = None;
        if head.method == "POST" && path.ends_with("/containers/create") {
            let Ok(mut settings) = serde_json::from_slice::<Value>(&head.body(&mut reader, 1 << 20)?) else { return refuse(from, "a container's settings aren't JSON") };
            let name = query.split('&').find_map(|p| p.strip_prefix("name=")).unwrap_or_default();
            if let Err(why) = self.allow(run, name, &mut settings) {
                return refuse(from, &why);
            }
            making = Some(Making::new(run));
            body = Some(settings.to_string().into_bytes());
        }
        if run.is_over() {
            return refuse(from, ENDED);
        }
        // Apart from the match, which would keep the lock.
        let known = self.docker.lock().unwrap().clone();
        let docker = match known {
            Some(docker) => docker,
            // Something other than a container may be the first that it asks for.
            None => match self.docker() {
                Ok(docker) => docker,
                Err(why) => {
                    self.tell(run, &why);
                    return refuse(from, &why);
                }
            },
        };
        if body.is_some() {
            note(run, &docker.socket)?;
        }
        // Nobody hears of it when the sidecar ends right away.
        let sidecar = path.strip_suffix("/start").and_then(|p| p.rsplit('/').next()).filter(|name| head.method == "POST" && name.ends_with("-proxy")).map(str::to_owned);
        let mut out = format!("{} {} HTTP/1.1\r\n", head.method, head.target);
        for (name, value) in head.all() {
            if !(body.is_some() && name == "content-length" || !upgrades && name == "connection") {
                out += &format!("{name}: {value}\r\n");
            }
        }
        if let Some(body) = &body {
            out += &format!("content-length: {}\r\n", body.len());
        }
        out += if upgrades { "\r\n" } else { "connection: close\r\n\r\n" };

        let Ok(mut to) = UnixStream::connect(&docker.socket) else { return refuse(from, "the container engine has stopped") };
        to.write_all(out.as_bytes())?;
        to.write_all(&body.unwrap_or_default())?;
        let (mut back, mut answer) = (from.try_clone()?, to.try_clone()?);
        let up = thread::spawn(move || {
            let _ = io::copy(&mut reader, &mut to);
            let _ = to.shutdown(Shutdown::Write);
        });
        let _ = io::copy(&mut answer, &mut back);
        drop(making);
        if let Some(name) = sidecar {
            let _ = self.walls(run, &docker, &name, WHERE);
        }
        let _ = back.shutdown(Shutdown::Both);
        let _ = up.join();
        Ok(())
    }

    /// Whether an app can have this container, once what it starts is there. Fills in what workerd leaves out.
    fn allow(&self, run: &Run, name: &str, settings: &mut Value) -> Result<(), String> {
        let image = settings["Image"].as_str().unwrap_or_default().to_owned();
        let need = |tag: &str| self.need(run, tag).map_err(|(Trouble::Engine(why) | Trouble::Image(why))| why);
        let Some((worker, class, spec)) = whose(&run.app, &run.gate.session, name.strip_suffix("-proxy").unwrap_or(name)) else {
            return Err(format!("no class of this app has the container {name}"));
        };
        if run.finishing.lock().unwrap().is_some() {
            return Err("the app is stopping".into());
        }
        keep_local(settings);
        if !settings["Labels"].is_object() {
            settings["Labels"] = json!({});
        }
        settings["Labels"][APP] = run.app.id.clone().into();
        if image == SIDECAR {
            let closed = spec.network != Network::All;
            put_walls(settings, closed.then(own_addresses).as_deref());
            return need(SIDECAR).map(drop);
        }
        if run.pieces.contains_key(&image) {
            settings["Image"] = need(&image)?.into();
        } else {
            // One that it saved itself. Anything else on this computer is none of its business.
            let ours = image.starts_with(SAVED) && self.docker()?.get(&format!("/images/{}/json", percent(&image)))?["Config"]["Labels"][APP] == *run.app.id;
            if !ours {
                let why = format!("{class} asked for a container from {image}, which isn't an image of this app");
                self.tell(run, &why);
                return Err(why);
            }
        }
        settings["Labels"][CLASS] = format!("{worker}.{class}").into();
        limit(settings, spec);
        self.walls(run, &self.docker()?, &format!("{name}-proxy"), WHERE)
    }

    /// Waits until the walls around an app's container are up. Without them it doesn't start.
    fn walls(&self, run: &Run, docker: &Docker, sidecar: &str, whose: &str) -> Result<(), String> {
        let end = Instant::now() + PATIENCE;
        while Instant::now() < end && !run.is_over() {
            let said = call(&docker.socket, "GET", &format!("/containers/{sidecar}/logs?stdout=true&stderr=true"));
            if said.as_ref().is_ok_and(|(_, text)| text.contains(UP)) {
                return Ok(());
            }
            let now = docker.get(&format!("/containers/{sidecar}/json"))?;
            if now["State"]["Running"] != true && now["State"]["ExitCode"] == NO_WALLS {
                let why = said.ok().and_then(|(_, text)| text.split("no walls: ").nth(1).map(|t| t.trim().to_owned())).unwrap_or_default();
                let why = format!("Its containers could get to this computer and its network, because Docker here can't keep them in: {why}. So they don't start. To allow it, set \"network\" to \"all\" {whose}.");
                self.tell(run, &why);
                return Err(why);
            }
            thread::sleep(Duration::from_millis(20));
        }
        Err(format!("{sidecar} doesn't come up"))
    }
}

/// Has the sidecar put up the walls before it does anything else. `closed` are this computer's own addresses, and nothing
/// for a container that may go where it likes.
fn put_walls(settings: &mut Value, closed: Option<&str>) {
    settings["Entrypoint"] = json!(["/bin/sh", "-c", WALLS, "cell"]);
    let closed = closed.map_or("nothing".into(), |own| format!("{CLOSED} {own}"));
    settings["Env"] = json!([format!("CELL_CLOSED={closed}")]);
    // The walls know the sidecar by its whole path there.
    settings["HostConfig"]["CgroupnsMode"] = "host".into();
}

/// This computer's own addresses, for those that are on the public internet.
fn own_addresses() -> String {
    let mut all = Vec::new();
    let mut first: *mut libc::ifaddrs = ptr::null_mut();
    // SAFETY: the system makes the list, each of its entries lives until it's freed, and an address says what kind it is.
    unsafe {
        if libc::getifaddrs(&raw mut first) != 0 {
            return String::new();
        }
        let mut next = first;
        while let Some(it) = next.as_ref() {
            if let Some(address) = it.ifa_addr.as_ref()
                && i32::from(address.sa_family) == libc::AF_INET
            {
                let address = &*it.ifa_addr.cast::<libc::sockaddr_in>();
                all.push(Ipv4Addr::from(u32::from_be(address.sin_addr.s_addr)));
            }
            next = it.ifa_next;
        }
        libc::freeifaddrs(first);
    }
    all.iter().filter(|a| !a.is_loopback()).map(Ipv4Addr::to_string).collect::<Vec<_>>().join(" ")
}

/// Counts a container that's being made, for whoever clears up after the app.
struct Making<'a>(&'a Run);

impl<'a> Making<'a> {
    fn new(run: &'a Run) -> Self {
        *run.making.lock().unwrap() += 1;
        Self(run)
    }
}

impl Drop for Making<'_> {
    fn drop(&mut self) {
        *self.0.making.lock().unwrap() -= 1;
        self.0.changed.notify_all();
    }
}

/// The class that a container is for. workerd puts what its data is filed under in the name.
fn whose<'a>(app: &'a App, session: &str, name: &str) -> Option<(&'a str, &'a str, &'a Container)> {
    let rest = name.strip_prefix("workerd-")?.strip_prefix(session)?.strip_prefix('-')?;
    let (key, _object) = rest.rsplit_once('-')?;
    app.containers().into_iter().find(|(worker, class, _)| app.storage_key(worker, class) == key)
}

/// What a container can have, which is up to app.json alone.
fn limit(settings: &mut Value, spec: &Container) {
    let host = &mut settings["HostConfig"];
    // With raw sockets it could send what the walls never see, and set the marks that they go by.
    host["CapDrop"] = json!(["NET_RAW"]);
    host["CapAdd"] = if spec.fuse { json!(["SYS_ADMIN"]) } else { json!([]) };
    host["Devices"] = if spec.fuse { json!([{ "PathOnHost": "/dev/fuse", "PathInContainer": "/dev/fuse", "CgroupPermissions": "rwm" }]) } else { json!([]) };
    host["SecurityOpt"] = if spec.fuse { json!(["apparmor=unconfined"]) } else { json!([]) };
    host["Privileged"] = false.into();
    if let Some(megabytes) = spec.memory {
        let bytes = u64::from(megabytes) << 20;
        // The same for both means no swap on top.
        (settings["HostConfig"]["Memory"], settings["HostConfig"]["MemorySwap"]) = (bytes.into(), bytes.into());
    }
    if let Some(cpus) = spec.cpus {
        settings["HostConfig"]["NanoCpus"] = ((cpus * 1e9) as u64).into();
    }
}

fn refuse(to: UnixStream, why: &str) -> io::Result<()> {
    say(to, 503, &json!({ "message": why }))
}

fn say(mut to: UnixStream, status: u16, what: &Value) -> io::Result<()> {
    let body = what.to_string();
    write!(to, "HTTP/1.1 {status} \r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

/// workerd has the sidecar's port published on every address of this computer, and the sidecar asks nobody who they are:
/// anyone on the same network could call the container. This leaves it to this computer.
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

/// Notes that an app is about to have a container on this engine, for whoever clears up if this program is killed.
fn note(run: &Run, engine: &Path) -> io::Result<()> {
    let mut noted = run.noted.lock().unwrap();
    if !noted.iter().any(|e| e == engine) {
        noted.push(engine.to_owned());
        fs::create_dir_all(run.state.join(NOTES))?;
        fs::write(run.state.join(NOTES).join(&run.gate.session), serde_json::to_vec(&*noted)?)?;
    }
    Ok(())
}

/// Takes away what's left of every run, when there is nobody else who could want it.
pub(crate) fn clear_up_all(state: &Path) {
    for note in fs::read_dir(state.join(NOTES)).into_iter().flatten().flatten() {
        clear_up(state, &note.file_name().to_string_lossy(), false);
    }
}

/// Takes a run's containers away. workerd does that too when it's told to stop, but not when it's killed. The note goes
/// with `done`, which is for when nobody can make another one. Without the engine it stays for the next time.
pub(crate) fn clear_up(state: &Path, session: &str, done: bool) {
    let note = state.join(NOTES).join(session);
    let Some(engines) = fs::read(&note).ok().map(|n| serde_json::from_slice::<Vec<PathBuf>>(&n).unwrap_or_default()) else { return };
    let gone = engines.iter().filter(|engine| sweep(engine, session).is_err()).count() == 0;
    if gone && done {
        let _ = fs::remove_file(note);
    }
}

fn sweep(engine: &Path, session: &str) -> io::Result<()> {
    let filters = percent(&json!({ "label": [format!("{SESSION}={session}")] }).to_string());
    let (status, body) = call(engine, "GET", &format!("/containers/json?all=1&filters={filters}"))?;
    if status != 200 {
        return Err(io::Error::other(body));
    }
    let all: Value = serde_json::from_str(&body)?;
    // An app's own containers end first, since what they have may need it, and the others after them.
    thread::scope(|scope| {
        for c in all.as_array().into_iter().flatten() {
            if let Some(grace) = c["Labels"][standing::GRACE].as_str().and_then(|s| s.parse().ok()) {
                let path = format!("/containers/{}/stop?t={grace}", c["Id"].as_str().unwrap_or_default());
                scope.spawn(move || ask(engine, "POST", &path, Some(Duration::from_secs(grace) + PATIENCE)));
            }
        }
    });
    let delete = |c: &Value| matches!(call(engine, "DELETE", &format!("/containers/{}?force=1&v=1", c["Id"].as_str().unwrap_or_default())), Ok((200..=299 | 404, _)));
    let gone = thread::scope(|scope| {
        let each: Vec<_> = all.as_array().into_iter().flatten().map(|c| scope.spawn(move || delete(c))).collect();
        each.into_iter().fold(true, |all, one| one.join().unwrap_or(false) && all)
    });
    let (_, nets) = call(engine, "GET", &format!("/networks?filters={filters}"))?;
    for net in serde_json::from_str::<Value>(&nets)?.as_array().into_iter().flatten() {
        let _ = call(engine, "DELETE", &format!("/networks/{}", net["Id"].as_str().unwrap_or_default()));
    }
    if gone { Ok(()) } else { Err(io::Error::other("some are left")) }
}

fn percent(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// A plain request. HTTP/1.0, so that the answer comes whole and the connection closes after it.
fn call(socket: &Path, method: &str, path: &str) -> io::Result<(u16, String)> {
    ask(socket, method, path, Some(PATIENCE))
}

fn ask(socket: &Path, method: &str, path: &str, patience: Option<Duration>) -> io::Result<(u16, String)> {
    send(socket, method, path, "", patience).map(|(status, body)| (status, String::from_utf8_lossy(&body).into_owned()))
}

fn send(socket: &Path, method: &str, path: &str, body: &str, patience: Option<Duration>) -> io::Result<(u16, Vec<u8>)> {
    let mut s = UnixStream::connect(socket)?;
    s.set_read_timeout(patience)?;
    s.set_write_timeout(patience)?;
    write!(s, "{method} {path} HTTP/1.0\r\nHost: engine\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len())?;
    // What a container says can be anything.
    let mut answer = Vec::new();
    s.read_to_end(&mut answer)?;
    let end = answer.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| io::Error::other("not HTTP"))?;
    let status = String::from_utf8_lossy(&answer[..end]).split(' ').nth(1).and_then(|s| s.parse().ok()).ok_or_else(|| io::Error::other("not HTTP"))?;
    Ok((status, answer.split_off(end + 4)))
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

    #[test]
    fn a_container_has_the_limits_of_its_own_class() {
        let app = App::parse(r#"{"id":"a.b","name":"A","compatibilityDate":"2026-12-01","workers":{"web":{"main":"a.js","objects":{
            "Box":{"container":{"memory":64,"cpus":0.5,"images":{"base":{"dockerfile":"Dockerfile"}}}},
            "Box2":{"storageKey":"old-Box","container":{"images":{"base":{"dockerfile":"Dockerfile"}}}}}}}}"#).unwrap();
        let of = |name: &str| whose(&app, "cell-1", name).map(|(_, class, spec)| (class, spec.clone()));
        let (class, spec) = of("workerd-cell-1-web.Box-0a1b").unwrap();
        let mut settings = json!({ "HostConfig": { "Memory": 0 } });
        limit(&mut settings, &spec);
        assert_eq!((class, &settings["HostConfig"]["Memory"], &settings["HostConfig"]["NanoCpus"]), ("Box", &json!(64 << 20), &json!(500_000_000)));
        assert_eq!(of("workerd-cell-1-old-Box-0a1b").unwrap().0, "Box2");
        assert!(of("workerd-cell-1-web.Box2-0a1b").is_none() && of("workerd-cell-2-web.Box-0a1b").is_none());
    }
}

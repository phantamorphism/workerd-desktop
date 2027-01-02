//! An app's own containers, that run beside it as its services, such as a database. Each has a small one beside it that
//! holds its network, with walls around it, see `pod.sh`. Cell stands between workerd and such a container: a call waits
//! while it starts, and goes to whatever port it has this time.
//!
//! One that the app keeps stays up when the app stops, and the next start finds it again.

use super::*;
use crate::config::{Setting, Standing};

const POD: &str = include_str!("pod.sh");
const ANSWERS: &str = "cell: it answers";
/// The name of the service that a container is, and on all that goes with it.
const SERVICE: &str = "dev.cell.service";
/// Which Cell it belongs to, as there can be several on a computer, each with its own data.
const HOME: &str = "dev.cell.home";
/// What it was made from. One that was made from something else makes place for another.
const MADE: &str = "dev.cell.made";
/// How long it has to finish, in seconds. Only the container itself has this, and not the one with its network.
pub(super) const GRACE: &str = "dev.cell.grace";
/// Its image, as app.json has it.
const IMAGE: &str = "dev.cell.image";
const KEPT: &str = "dev.cell.kept";
/// How long a call waits for a container that's starting.
const WAITS: Duration = Duration::from_secs(60);
/// How long a container has until it answers.
const STARTS: Duration = Duration::from_secs(5 * 60);
/// One that ran this long had nothing wrong with its start.
const LONG: Duration = Duration::from_secs(60);
const MOST: u64 = 60;

/// How one of them is.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum Stands {
    /// The app is stopped, and it with it.
    Stopped,
    /// For Docker, or for its image.
    Waiting,
    Starting,
    Running { since: i64 },
    /// It ended, or never came up. It starts again by itself at `again`.
    Failed { reason: String, again: i64 },
}

/// One of them, for people to see.
#[derive(Debug, Serialize)]
pub struct Beside {
    pub service: String,
    pub image: String,
    /// The exact image that its name stands for here.
    pub digest: Option<String>,
    pub built: Built,
    pub now: Stands,
    pub memory: u64,
    /// The port that Cell reaches it at, on this computer.
    pub port: Option<u16>,
    /// What Docker calls it.
    pub name: String,
}

/// One that stays up though its app doesn't run.
#[derive(Debug, Clone, Serialize)]
pub struct Kept {
    pub app: String,
    pub service: String,
    pub image: String,
    pub since: i64,
}

/// What one run of an app knows about one of them.
pub(super) struct Service {
    spec: Standing,
    /// Its environment, and the secret that it needs and that isn't there.
    env: Result<BTreeMap<String, String>, String>,
    now: Mutex<(Stands, Option<u16>)>,
    changed: Condvar,
}

impl Service {
    pub fn new(spec: &Standing, secrets: &BTreeMap<String, String>) -> Self {
        let value = |v: &Setting| match v {
            Setting::Text(text) => Ok(text.clone()),
            Setting::Secret(s) => secrets.get(&s.secret).cloned().ok_or_else(|| s.secret.clone()),
        };
        let env = spec.env.iter().map(|(name, v)| Ok((name.clone(), value(v)?))).collect();
        Self { spec: spec.clone(), env, now: Mutex::new((Stands::Waiting, None)), changed: Condvar::new() }
    }

    pub fn failed(&self) -> Option<String> {
        match &self.now.lock().unwrap().0 {
            Stands::Failed { reason, .. } => Some(reason.clone()),
            _ => None,
        }
    }

    /// Has everyone who waits for it look again.
    pub fn wake(&self) {
        drop(self.now.lock().unwrap());
        self.changed.notify_all();
    }

    fn image(&self, app: &str, name: &str) -> String {
        match &self.spec.image {
            Source::Name(image) => image.clone(),
            Source::Build(_) => tag(app, "", name, None),
        }
    }
}

/// The images that an app's own containers need, by the name that Docker has for each.
pub(super) fn images(app: &App) -> Vec<String> {
    app.standing().iter().map(|(name, s)| match &s.image {
        Source::Name(image) => image.clone(),
        Source::Build(_) => tag(&app.id, "", name, None),
    }).collect()
}

/// A short code for a text, which is the same each time. For telling things apart, and not for keeping anyone out.
fn code(text: &str) -> String {
    format!("{:016x}", text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |all, b| (all ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)))
}

fn home(state: &Path) -> String {
    code(&state.to_string_lossy())[..8].to_owned()
}

/// Where an app's containers have their folders, in the app's own data.
fn folder(state: &Path, app: &str) -> PathBuf {
    state.join(app).join("services")
}

/// A folder for a container to have. Nothing may have put a link in its place that leads elsewhere.
fn volume(state: &Path, app: &str, service: &str, name: &str) -> Result<PathBuf, String> {
    let at = folder(state, app).join(service).join(name);
    let bad = |e: io::Error| format!("{}: {e}", at.display());
    fs::create_dir_all(&at).map_err(bad)?;
    let whole = state.canonicalize().map_err(bad)?.join(app).join("services").join(service).join(name);
    if at.canonicalize().map_err(bad)? != whole {
        return Err(format!("{} leads out of the app's data", at.display()));
    }
    Ok(whole)
}

/// What a container said, without the marks that Docker puts between.
fn words(mut from: &[u8]) -> String {
    let mut all = Vec::new();
    while let [0..=2, 0, 0, 0, a, b, c, d, rest @ ..] = from {
        let (some, more) = rest.split_at((u32::from_be_bytes([*a, *b, *c, *d]) as usize).min(rest.len()));
        all.extend_from_slice(some);
        from = more;
    }
    all.extend_from_slice(from);
    String::from_utf8_lossy(&all).into_owned()
}

impl Docker {
    fn post(&self, path: &str, body: &Value, patience: Duration) -> Result<Value, String> {
        match send(&self.socket, "POST", path, &body.to_string(), Some(patience)).map_err(|e| e.to_string())? {
            (200..=299 | 304, answer) => Ok(serde_json::from_slice(&answer).unwrap_or_default()),
            (_, answer) => Err(said(&String::from_utf8_lossy(&answer))),
        }
    }

    /// Everything that Docker has of this kind with these labels, such as `containers`.
    fn labelled(&self, labels: &[String]) -> Result<Vec<Value>, String> {
        let all = self.get(&format!("/containers/json?all=1&filters={}", percent(&json!({ "label": labels }).to_string())))?;
        Ok(all.as_array().cloned().unwrap_or_default())
    }

    /// Ends a container and what goes with it, by the name of the first.
    fn take_down(&self, name: &str) -> Result<(), String> {
        if let Ok(it) = self.get(&format!("/containers/{name}/json")) {
            let grace = it["Config"]["Labels"][GRACE].as_str().and_then(|s| s.parse().ok()).unwrap_or(10_u64);
            // One that's paused doesn't hear anything.
            if it["State"]["Paused"] == true {
                let _ = self.post(&format!("/containers/{name}/unpause"), &Value::Null, PATIENCE);
            }
            let _ = self.post(&format!("/containers/{name}/stop?t={grace}"), &Value::Null, Duration::from_secs(grace) + PATIENCE);
        }
        self.delete(&format!("/containers/{name}?force=1&v=1"))?;
        self.delete(&format!("/containers/{name}-net?force=1&v=1"))
    }
}

fn label(name: &str, value: &str) -> String {
    format!("{name}={value}")
}

impl Engine {
    fn called(&self, app: &str, service: &str) -> String {
        format!("cell-{app}-{service}-{}", home(&self.state))
    }

    /// Starts an app's own containers, and gives back where workerd finds each that has a port.
    pub(super) fn stand_up(self: &Arc<Self>, run: &Arc<Run>, code: &str) -> Result<BTreeMap<String, PathBuf>, String> {
        let mut doors = BTreeMap::new();
        for (i, (name, service)) in run.beside.iter().enumerate() {
            if service.spec.port.is_some() {
                let door = self.sockets.join(format!("s-{code}-{i}.sock"));
                let listener = UnixListener::bind(&door).map_err(|e| format!("{}: {e}", door.display()))?;
                doors.insert(name.clone(), door);
                let (engine, run, name) = (self.clone(), run.clone(), name.clone());
                thread::spawn(move || {
                    for from in listener.incoming().map_while(Result::ok) {
                        if run.is_over() {
                            return;
                        }
                        let (engine, run, name) = (engine.clone(), run.clone(), name.clone());
                        thread::spawn(move || engine.connect(from, &run, &name));
                    }
                });
            }
            let (engine, run, name) = (self.clone(), run.clone(), name.clone());
            thread::spawn(move || engine.keep_up(&run, &name));
        }
        if fs::exists(self.state.join(NOTES)).unwrap_or(false) {
            let (engine, run) = (self.clone(), run.clone());
            thread::spawn(move || engine.drop_old(&run));
        }
        Ok(doors)
    }

    /// Carries one connection of a worker's to the container, once that answers.
    fn connect(&self, from: UnixStream, run: &Run, name: &str) -> io::Result<()> {
        let service = &run.beside[name];
        let now = service.now.lock().unwrap();
        let waits = |now: &mut (Stands, Option<u16>)| !run.is_over() && matches!(now.0, Stands::Waiting | Stands::Starting);
        let (now, _) = service.changed.wait_timeout_while(now, WAITS, waits).unwrap();
        let port = match &*now {
            (Stands::Running { .. }, Some(port)) => *port,
            _ => return Ok(()),
        };
        drop(now);
        let to = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
        let _ = to.set_nodelay(true);
        let (mut here, mut there) = (from.try_clone()?, to.try_clone()?);
        let up = thread::spawn(move || {
            let _ = io::copy(&mut here, &mut there);
            let _ = there.shutdown(Shutdown::Write);
        });
        let _ = io::copy(&mut &to, &mut &from);
        let _ = from.shutdown(Shutdown::Write);
        let _ = up.join();
        Ok(())
    }

    fn stands(&self, run: &Run, name: &str, now: Stands, port: Option<u16>) {
        let service = &run.beside[name];
        let old = std::mem::replace(&mut *service.now.lock().unwrap(), (now.clone(), port));
        service.changed.notify_all();
        if old.0 != now {
            (self.news)(&run.app.id);
        }
    }

    /// Has one of them running for as long as the app does.
    fn keep_up(&self, run: &Run, name: &str) {
        let mut falls = 0;
        let wait = |long: Duration| {
            let making = run.making.lock().unwrap();
            drop(run.changed.wait_timeout_while(making, long, |_| !run.is_over()));
        };
        while !run.is_over() {
            let began = Instant::now();
            let reason = match self.stand(run, name) {
                Err(Trouble::Engine(_)) => {
                    self.stands(run, name, Stands::Waiting, None);
                    wait(AGAIN);
                    continue;
                }
                // What's left of the last run may have been in the way.
                Err(Trouble::Image(_)) if falls == 0 && !run.is_over() => {
                    falls = 1;
                    wait(Duration::from_millis(500));
                    continue;
                }
                Err(Trouble::Image(why)) | Ok(why) => why,
            };
            if run.is_over() {
                return;
            }
            falls = if began.elapsed() > LONG { 1 } else { falls + 1 };
            let pause = Duration::from_secs((1 << falls.min(6)).min(MOST));
            self.tell(run, &reason);
            self.stands(run, name, Stands::Failed { reason, again: crate::clock::now() + pause.as_millis() as i64 }, None);
            wait(pause);
        }
    }

    /// Starts one of them, or finds the one that's there already, and waits until it ends. Gives back why it did.
    fn stand(&self, run: &Run, name: &str) -> Result<String, Trouble> {
        let service = &run.beside[name];
        let env = service.env.as_ref().map_err(|secret| Trouble::Image(format!("The container {name} waits for the secret {secret}. Set it in the app's settings, and start the app again.")))?;
        let image = self.need(run, &service.image(&run.app.id, name))?;
        self.need(run, SIDECAR)?;
        let docker = self.docker().map_err(Trouble::Engine)?;
        self.stands(run, name, Stands::Starting, None);
        let called = self.called(&run.app.id, name);
        let making = Making::new(run);
        if run.is_over() {
            return Err(Trouble::Image(ENDED.into()));
        }
        note(run, &docker.socket).map_err(|e| Trouble::Image(e.to_string()))?;
        let ready = self.raise(run, name, &docker, &called, &image, env).map_err(|e| Trouble::Image(format!("The container {name} doesn't start: {e}")))?;
        drop(making);

        let ended = || {
            let code = docker.get(&format!("/containers/{called}/json")).ok().and_then(|it| it["State"]["ExitCode"].as_i64());
            let last = send(&docker.socket, "GET", &format!("/containers/{called}/logs?stdout=true&stderr=true&tail=12"), "", Some(PATIENCE)).ok();
            let last = last.filter(|(status, _)| *status == 200).map(|(_, text)| words(&text)).unwrap_or_default();
            format!("The container {name} ended{}.\n{}", code.map_or(String::new(), |c| format!(" with the code {c}")), last.trim())
        };
        let end = Instant::now() + STARTS;
        loop {
            if run.is_over() {
                return Ok(ENDED.into());
            }
            let text = call(&docker.socket, "GET", &format!("/containers/{called}-net/logs?stdout=true")).map_err(|e| Trouble::Engine(e.to_string()))?.1;
            if text.contains(ANSWERS) {
                break;
            }
            if docker.get(&format!("/containers/{called}/json")).is_ok_and(|it| it["State"]["Running"] != true) {
                return Ok(ended());
            }
            if Instant::now() > end {
                let _ = docker.take_down(&called);
                return Ok(format!("Nothing in the container {name} answers at the port {}.", service.spec.port.unwrap_or(0)));
            }
            thread::sleep(Duration::from_millis(100));
        }
        self.stands(run, name, Stands::Running { since: ready.1 }, ready.0);
        *run.told.lock().unwrap() = None;
        loop {
            // Docker answers once it ends. The pause in between is only for the app's own end.
            match send(&docker.socket, "POST", &format!("/containers/{called}/wait"), "", Some(PATIENCE)) {
                Ok((200, _)) => return Ok(ended()),
                Ok(_) => return Ok(format!("The container {name} was taken away.")),
                Err(_) if run.is_over() => return Ok(ENDED.into()),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
                Err(e) => return Err(Trouble::Engine(e.to_string())),
            }
        }
    }

    /// Makes one of them and starts it, unless the one that's there is as app.json says. Gives back its port here, and
    /// since when it runs.
    fn raise(&self, run: &Run, name: &str, docker: &Docker, called: &str, image: &str, env: &BTreeMap<String, String>) -> Result<(Option<u16>, i64), String> {
        let (app, spec) = (&run.app, &run.beside[name].spec);
        let state = &self.state;
        let mut labels = json!({ APP: app.id, SERVICE: name, HOME: home(state), IMAGE: spec.image() });
        if spec.keep {
            labels[KEPT] = "yes".into();
        } else {
            // Who clears up after this run goes by this.
            labels[SESSION] = run.gate.session.clone().into();
        }

        let mut ports = json!({});
        if let Some(port) = spec.port {
            ports[format!("{port}/tcp")] = json!([{ "HostIp": "127.0.0.1", "HostPort": "" }]);
        }
        for (here, there) in &spec.ports {
            let at = &mut ports[format!("{there}/tcp")];
            let one = json!({ "HostIp": "127.0.0.1", "HostPort": here.to_string() });
            match at.as_array_mut() {
                Some(all) => all.push(one),
                None => *at = json!([one]),
            }
        }
        let exposed: serde_json::Map<_, _> = ports.as_object().into_iter().flatten().map(|(port, _)| (port.clone(), json!({}))).collect();
        let closed = match spec.network {
            Network::All => "nothing".into(),
            Network::Public => format!("{CLOSED} {}", own_addresses()),
            // app.json can't give it a list. If it ever had one, nothing is the safe way to read it.
            Network::None | Network::Sites(_) => "0.0.0.0/0".into(),
        };
        let all: Vec<_> = spec.port.iter().chain(spec.ports.values()).map(u16::to_string).collect();
        let net = self.network(run, docker)?;
        let mut pod = json!({
            "Image": SIDECAR, "Hostname": name, "Entrypoint": ["/bin/sh", "-c", POD, "cell"], "Labels": labels,
            "Env": [format!("CELL_CLOSED={closed}"), format!("CELL_PORTS={}", all.join(" ")), format!("CELL_PORT={}", spec.port.map_or(String::new(), |p| p.to_string()))],
            "ExposedPorts": exposed,
            "HostConfig": { "NetworkMode": net, "PortBindings": ports, "CapAdd": ["NET_ADMIN"], "Init": true },
            "NetworkingConfig": { "EndpointsConfig": { &net: { "Aliases": [name] } } },
        });
        match spec.network {
            // Docker's usual ones are often on this computer's own network, where it can't go.
            Network::Public => pod["HostConfig"]["Dns"] = json!(["1.1.1.1", "8.8.8.8"]),
            // Docker itself would ask for the names that it doesn't know, and that alone can carry something out. Nobody
            // has this address, and the walls are in front of it.
            Network::None | Network::Sites(_) => pod["HostConfig"]["Dns"] = json!(["192.0.2.1"]),
            Network::All => {}
        }

        let mounts = spec.volumes.iter().map(|(volume_, to)| Ok(json!({ "Type": "bind", "Source": volume(state, &app.id, name, volume_)?, "Target": to }))).collect::<Result<Vec<_>, String>>()?;
        let grace = spec.grace.unwrap_or(10);
        labels[GRACE] = grace.to_string().into();
        let mut it = json!({
            "Image": image, "Labels": labels,
            "HostConfig": {
                "NetworkMode": format!("container:{called}-net"), "Mounts": mounts, "Privileged": false,
                "CapDrop": ["NET_RAW"], "SecurityOpt": ["no-new-privileges"],
                "LogConfig": { "Type": "json-file", "Config": { "max-size": "10m", "max-file": "1" } },
            },
        });
        if !spec.command.is_empty() {
            it["Cmd"] = json!(spec.command);
        }
        if let Some(megabytes) = spec.memory {
            let bytes = u64::from(megabytes) << 20;
            (it["HostConfig"]["Memory"], it["HostConfig"]["MemorySwap"]) = (bytes.into(), bytes.into());
        }
        if let Some(cpus) = spec.cpus {
            it["HostConfig"]["NanoCpus"] = ((cpus * 1e9) as u64).into();
        }

        // The run's name isn't part of what it's made from, and values that may be secret aren't either.
        let about = |it: &Value| {
            let mut it = it.clone();
            it["Labels"][SESSION] = Value::Null;
            it.to_string()
        };
        // This computer's own addresses come and go, and only matter to a new one.
        let made = code(&format!("{}{}{:?}{:?}", about(&it), env.keys().cloned().collect::<Vec<_>>().join(","), (&spec.port, &spec.ports, &spec.network, &pod["HostConfig"]["Dns"]), POD));
        for what in [&mut pod, &mut it] {
            what["Labels"][MADE] = made.clone().into();
        }
        let env: Vec<_> = env.iter().map(|(name, value)| format!("{name}={value}")).collect();
        it["Env"] = json!(env);

        let fits = |now: &Value| {
            let labels = &now["Config"]["Labels"];
            let has = now["Config"]["Env"].as_array().cloned().unwrap_or_default();
            now["State"]["Running"] == true && labels[MADE] == *made && labels[SESSION] == it["Labels"][SESSION] && labels[HOME] == it["Labels"][HOME] && env.iter().all(|e| has.iter().any(|h| h == e))
        };
        let there = docker.get(&format!("/containers/{called}/json")).ok().filter(fits);
        let pod_there = || docker.get(&format!("/containers/{called}-net/json")).ok().filter(|p| p["State"]["Running"] == true && p["Config"]["Labels"][MADE] == *made);
        let found = there.is_some() && pod_there().is_some();
        if found {
            // Cell may have been killed during a backup.
            if there.as_ref().is_some_and(|it| it["State"]["Paused"] == true) {
                docker.post(&format!("/containers/{called}/unpause"), &Value::Null, PATIENCE)?;
            }
        } else {
            docker.take_down(called)?;
            docker.post(&format!("/containers/create?name={called}-net"), &pod, PATIENCE)?;
            docker.post(&format!("/containers/{called}-net/start"), &Value::Null, PATIENCE)?;
            self.walls(run, docker, &format!("{called}-net"), "for the container")?;
            docker.post(&format!("/containers/create?name={called}"), &it, PATIENCE)?;
            docker.post(&format!("/containers/{called}/start"), &Value::Null, PATIENCE)?;
        }
        let pod = pod_there().ok_or("the container that holds its network is gone")?;
        let port = spec.port.and_then(|p| pod["NetworkSettings"]["Ports"][format!("{p}/tcp")].as_array()?.iter().filter_map(|b| b["HostPort"].as_str()?.parse().ok()).find(|p| !spec.ports.contains_key(p)));
        if spec.port.is_some() && port.is_none() {
            return Err("Docker opened no port for it".into());
        }
        let since = docker.containers_since(called);
        Ok((port, since))
    }

    /// The network that an app's own containers share, and nothing else is on.
    fn network(&self, run: &Run, docker: &Docker) -> Result<String, String> {
        let _one = run.network.lock().unwrap();
        let name = format!("cell-{}-{}", run.app.id, home(&self.state));
        // While one of them is kept, so is this.
        let owner = if run.beside.values().any(|s| s.spec.keep) { Value::Null } else { run.gate.session.clone().into() };
        let end = Instant::now() + PATIENCE;
        while let Ok(now) = docker.get(&format!("/networks/{name}")) {
            let whose = &now["Labels"][SESSION];
            if *whose == owner {
                return Ok(name);
            }
            match docker.delete(&format!("/networks/{name}")) {
                Ok(()) => break,
                // One that's kept is still on it.
                Err(_) if whose.is_null() => return Ok(name),
                // Whoever clears up after another run takes it away in a moment, so it's no use to this one.
                Err(e) if run.is_over() || Instant::now() > end => return Err(e),
                Err(_) => thread::sleep(Duration::from_millis(100)),
            }
        }
        let mut labels = json!({ APP: run.app.id, HOME: home(&self.state) });
        if !owner.is_null() {
            labels[SESSION] = owner;
        }
        docker.post("/networks/create", &json!({ "Name": name, "Driver": "bridge", "Labels": labels }), PATIENCE)?;
        Ok(name)
    }

    /// Takes away what an app kept before and doesn't any more.
    fn drop_old(&self, run: &Run) {
        for old in self.kept(Some(&run.app.id)) {
            if !run.beside.contains_key(&old.service) {
                let _ = self.stop_kept(&old.app, Some(&old.service));
            }
        }
    }

    /// Those that stay up by themselves, whether their app runs or not. Of one app, or of all.
    pub fn kept(&self, app: Option<&str>) -> Vec<Kept> {
        // Who never had a container needn't look for Docker.
        if !self.state.join(NOTES).exists() {
            return Vec::new();
        }
        let Ok(docker) = self.docker() else { return Vec::new() };
        let mut labels = vec![label(HOME, &home(&self.state)), label(KEPT, "yes")];
        labels.extend(app.map(|id| label(APP, id)));
        docker.labelled(&labels).unwrap_or_default().into_iter().filter(|c| c["Labels"][GRACE].is_string() && c["State"] != "exited").map(|c| Kept {
            app: c["Labels"][APP].as_str().unwrap_or_default().to_owned(),
            service: c["Labels"][SERVICE].as_str().unwrap_or_default().to_owned(),
            image: c["Labels"][IMAGE].as_str().unwrap_or_default().to_owned(),
            since: c["Created"].as_i64().unwrap_or(0) * 1000,
        }).collect()
    }

    /// Takes away those that ended while nobody was there. The next start of the app makes them again.
    pub(super) fn clear_up_kept(&self, docker: &Docker) {
        let ours = docker.labelled(&[label(HOME, &home(&self.state)), label(KEPT, "yes")]).unwrap_or_default();
        for c in ours.iter().filter(|c| c["State"] == "exited" && c["Labels"][GRACE].is_string()) {
            let of = |what: &str| c["Labels"][what].as_str().unwrap_or_default().to_owned();
            let (app, service) = (of(APP), of(SERVICE));
            if !self.runs.lock().unwrap().contains_key(&app) {
                let _ = docker.take_down(&self.called(&app, &service));
                let _ = docker.delete(&format!("/networks/cell-{app}-{}", home(&self.state)));
            }
        }
    }

    /// Stops what an app keeps up, and waits for it. One of them, or all. Their folders stay.
    pub fn stop_kept(&self, app: &str, service: Option<&str>) -> Result<(), String> {
        if !self.state.join(NOTES).exists() {
            return Ok(());
        }
        // Without Docker none of them runs, and `clear_up_old` takes them away once it's back.
        let Ok(docker) = self.docker() else { return Ok(()) };
        let mut labels = vec![label(HOME, &home(&self.state)), label(KEPT, "yes"), label(APP, app)];
        labels.extend(service.map(|s| label(SERVICE, s)));
        let mut names: Vec<_> = docker.labelled(&labels)?.iter().filter_map(|c| c["Labels"][SERVICE].as_str().map(str::to_owned)).collect();
        names.sort();
        names.dedup();
        let went: Vec<_> = thread::scope(|scope| {
            let all: Vec<_> = names.iter().map(|name| { let docker = &docker; scope.spawn(move || docker.take_down(&self.called(app, name))) }).collect();
            all.into_iter().map(|one| one.join().unwrap_or_else(|_| Err("it didn't stop".into()))).collect()
        });
        // It goes only when nothing is on it any more.
        let _ = docker.delete(&format!("/networks/cell-{app}-{}", home(&self.state)));
        (self.news)(app);
        went.into_iter().collect()
    }

    /// Holds an app's own containers still, or lets them go on, so that a copy of their folders fits together.
    pub fn freeze(&self, app: &str, still: bool) -> Result<(), String> {
        if !folder(&self.state, app).exists() {
            return Ok(());
        }
        let Ok(docker) = self.docker() else { return Ok(()) };
        let what = if still { "pause" } else { "unpause" };
        for c in docker.labelled(&[label(HOME, &home(&self.state)), label(APP, app), SERVICE.into()])?.iter().filter(|c| c["Labels"][GRACE].is_string() && c["State"] == if still { "running" } else { "paused" }) {
            docker.post(&format!("/containers/{}/{what}", c["Id"].as_str().unwrap_or_default()), &Value::Null, PATIENCE)?;
        }
        Ok(())
    }

    /// Each of an app's own containers, as it is now.
    pub(super) fn show_beside(&self, app: &App, run: Option<&Run>, docker: Option<&Docker>) -> Vec<Beside> {
        let all = app.standing();
        thread::scope(|scope| {
            let each: Vec<_> = all.iter().map(|(name, spec)| scope.spawn(move || {
                let (called, image) = (self.called(&app.id, name), match &spec.image { Source::Name(n) => n.clone(), Source::Build(_) => tag(&app.id, "", name, None) });
                let about = docker.and_then(|d| d.get(&format!("/images/{image}/json")).ok());
                let built = run.and_then(|r| r.pieces.get(&image)?.built.lock().unwrap().clone());
                let built = built.or_else(|| Some(Built::Ready { bytes: about.as_ref()?["Size"].as_u64()? })).unwrap_or(Built::Waiting);
                let digest = about.as_ref().and_then(|a| a["RepoDigests"][0].as_str()?.split_once('@').map(|(_, d)| d.to_owned()));
                let up = docker.and_then(|d| d.get(&format!("/containers/{called}/json")).ok()).filter(|it| it["State"]["Running"] == true);
                let (now, port) = match run.and_then(|r| r.beside.get(*name)) {
                    Some(s) => s.now.lock().unwrap().clone(),
                    None if up.is_some() => (Stands::Running { since: docker.map_or(0, |d| d.containers_since(&called)) }, None),
                    None => (Stands::Stopped, None),
                };
                let memory = docker.filter(|_| up.is_some()).and_then(|d| d.get(&format!("/containers/{called}/stats?stream=false&one-shot=true")).ok()).and_then(|s| s["memory_stats"]["usage"].as_u64()).unwrap_or(0);
                Beside { service: (*name).to_owned(), image: spec.image(), digest, built, now, memory, port, name: called }
            })).collect();
            each.into_iter().filter_map(|one| one.join().ok()).collect()
        })
    }

    /// Deletes what an app's own containers keep. On Linux some of it can belong to another user, whom only a container
    /// can be.
    pub fn delete_volumes(&self, app: &str) -> Result<(), String> {
        let at = folder(&self.state, app);
        if !at.exists() || fs::remove_dir_all(&at).is_ok() {
            return Ok(());
        }
        let docker = self.docker()?;
        let name = format!("cell-{app}-clear-{}", home(&self.state));
        let it = json!({
            "Image": SIDECAR, "Entrypoint": ["/bin/sh", "-c", "rm -rf /volumes/* /volumes/.[!.]*"],
            "HostConfig": { "NetworkMode": "none", "Mounts": [{ "Type": "bind", "Source": at, "Target": "/volumes" }] },
        });
        docker.delete(&format!("/containers/{name}?force=1"))?;
        docker.post(&format!("/containers/create?name={name}"), &it, PATIENCE)?;
        let went = docker.post(&format!("/containers/{name}/start"), &Value::Null, PATIENCE).and_then(|_| docker.post(&format!("/containers/{name}/wait"), &Value::Null, Duration::from_secs(600)));
        docker.delete(&format!("/containers/{name}?force=1"))?;
        went?;
        fs::remove_dir_all(&at).map_err(|e| format!("{}: {e}", at.display()))
    }
}

impl Docker {
    /// Since when a container runs, in milliseconds since 1970.
    fn containers_since(&self, name: &str) -> i64 {
        let all = self.get(&format!("/containers/json?filters={}", percent(&json!({ "name": [format!("^/{name}$")] }).to_string())));
        all.ok().and_then(|all| all[0]["Created"].as_i64()).unwrap_or(0) * 1000
    }
}

/// How much is in each folder that an app's containers keep: the service, the folder, and its bytes.
pub fn volumes(state: &Path, app: &str) -> Vec<(String, String, u64)> {
    fn bytes(at: &Path) -> u64 {
        fs::read_dir(at).into_iter().flatten().flatten().map(|e| match e.metadata() {
            Ok(about) if about.is_dir() => bytes(&e.path()),
            Ok(about) => about.len(),
            Err(_) => 0,
        }).sum()
    }
    let names = |at: &Path| fs::read_dir(at).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.file_name().to_string_lossy().into_owned()).collect::<Vec<_>>();
    let at = folder(state, app);
    let mut all: Vec<_> = names(&at).into_iter().flat_map(|s| names(&at.join(&s)).into_iter().map(move |v| (s.clone(), v))).map(|(s, v)| { let n = bytes(&at.join(&s).join(&v)); (s, v, n) }).collect();
    all.sort();
    all
}

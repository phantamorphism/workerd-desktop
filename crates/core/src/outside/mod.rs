//! Apps that someone shares on the internet. Each has a door of its own, which lets in whoever has a pass for
//! that app and shows nobody anything else of Cell. A tunnel leads to the doors, and never to Cell's own port.

mod door;
mod tunnel;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write;
use std::net::TcpStream;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cell_host::{App, random_hex};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::{Answer, Core};
use door::Door;
pub use tunnel::Way;
use tunnel::{PORTS, State, Task, Tunnel, is_host, is_tunnel};

const DAY: i64 = 86_400_000;
/// How long a pass is good for, unless someone says otherwise, and at most.
const DAYS: (u32, u32) = (90, 365);
/// How often what's only counted goes to disk.
const SAVE: Duration = Duration::from_secs(60);
/// How long someone has to show a good pass. A tunnel has all of a request's head before it passes it on.
const ASK: Duration = Duration::from_secs(5);
/// The name that calls from outside have among the logs.
const LOG: &str = "outside";

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn hash(text: &str) -> String {
    Sha256::digest(text).iter().map(|b| format!("{b:02x}")).collect()
}

/// What lets someone in, to one app. The pass itself is shown once, and only its hash is kept.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pass {
    id: String,
    /// Who has it.
    name: String,
    hash: String,
    made: i64,
    until: i64,
    #[serde(default)]
    used: Option<i64>,
    #[serde(default)]
    calls: u64,
    /// What another version of Cell says about it. That may be a limit which this one can't keep to, so here
    /// such a pass opens nothing.
    #[serde(flatten)]
    others: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Shared {
    on: bool,
    /// Its port at Tailscale.
    port: u16,
    /// Its name at Cloudflare.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host: Option<String>,
    #[serde(default)]
    passes: Vec<Pass>,
    #[serde(flatten)]
    others: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    way: Way,
    /// The name or id of a tunnel at Cloudflare.
    #[serde(skip_serializing_if = "Option::is_none")]
    tunnel: Option<String>,
    apps: BTreeMap<String, Shared>,
    #[serde(flatten)]
    others: Map<String, Value>,
}

/// A connection that's open now, so that it can be closed when its pass ends.
struct Live {
    app: String,
    pass: String,
    connection: TcpStream,
}

#[derive(Default)]
struct Open {
    doors: HashMap<String, Door>,
    /// By the app, or the one tunnel for all of them by no name.
    tunnels: HashMap<String, Tunnel>,
}

pub struct Outside {
    file: PathBuf,
    /// Why the file can't be read, if it can't. Then nothing is shared, and it stays as it is.
    unread: Option<String>,
    kept: Mutex<Kept>,
    /// Whoever opens or closes doors and tunnels has this, which can take a while. Whether all of them are closed for good.
    turn: Mutex<bool>,
    /// The ones that are open. Only held for a moment, since every call looks here.
    open: Mutex<Open>,
    /// Connections that haven't shown a good pass yet, by number, with when they began.
    waiting: Mutex<(u64, HashMap<u64, (TcpStream, Instant)>)>,
    live: Mutex<(u64, HashMap<u64, Live>)>,
    /// How many calls were turned away at each door, and when that was last in the log.
    refused: Mutex<HashMap<String, (u64, u64, Option<Instant>)>>,
    /// Since when what's on disk is behind.
    behind: Mutex<Option<Instant>>,
}

/// Who a call is from, as the app hears it.
#[derive(Debug, Clone, Serialize)]
pub struct Caller {
    /// The pass's id, which stays the same for as long as the pass is good.
    pass: String,
    name: String,
    #[serde(rename = "in")]
    from: From,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum From {
    Browser,
    Program,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ShownPass {
    id: String,
    name: String,
    made: i64,
    until: i64,
    used: Option<i64>,
    calls: u64,
    /// How many connections it has open now.
    open: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ShownApp {
    id: String,
    name: String,
    on: bool,
    /// Where it is on the internet, once that's known.
    address: Option<String>,
    tunnel: Option<State>,
    port: u16,
    host: Option<String>,
    /// The paths that others can reach. Nothing when that's all of them.
    paths: Option<Vec<String>>,
    refused: u64,
    passes: Vec<ShownPass>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    way: Way,
    tunnel: Option<String>,
    ports: [u16; 3],
    log: PathBuf,
    apps: Vec<ShownApp>,
}

/// A new pass, the one time that it's shown.
#[derive(Serialize)]
pub struct Made {
    id: String,
    pass: String,
    until: i64,
    address: Option<String>,
    /// For a browser.
    link: Option<String>,
}

impl Outside {
    /// One that can't be read is no reason for the apps not to run.
    pub fn load(file: PathBuf) -> Self {
        let read = match fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Kept::default()),
            Err(e) => Err(e.to_string()),
        };
        let (kept, unread) = match read {
            Ok(kept) => (kept, None),
            Err(e) => (Kept::default(), Some(format!("{}: {e}", file.display()))),
        };
        if let Some(e) = &unread {
            eprintln!("nothing is shared: {e}");
        }
        Self { file, unread, kept: Mutex::new(kept), turn: Mutex::default(), open: Mutex::default(), waiting: Mutex::default(), live: Mutex::default(), refused: Mutex::default(), behind: Mutex::default() }
    }

    fn save(&self, kept: &Kept) -> Answer<()> {
        let temp = self.file.with_extension("tmp");
        let _ = fs::remove_file(&temp);
        let write = || {
            let mut to = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temp)?;
            to.write_all(serde_json::to_string_pretty(kept)?.as_bytes())?;
            fs::rename(&temp, &self.file)
        };
        write().map_err(|e: std::io::Error| format!("{}: {e}", self.file.display()))
    }

    fn change<T>(&self, f: impl FnOnce(&mut Kept) -> Answer<T>) -> Answer<T> {
        if let Some(e) = &self.unread {
            return Err(e.clone());
        }
        let mut kept = self.kept.lock().unwrap();
        let mut next = kept.clone();
        let result = f(&mut next)?;
        self.save(&next)?;
        *kept = next;
        *self.behind.lock().unwrap() = None;
        Ok(result)
    }

    /// Whose pass this is, if it's good for this app now. Counts the call.
    fn admit(&self, app: &str, pass: &str) -> Option<(String, String)> {
        let (hash, now) = (hash(pass), now());
        let mut kept = self.kept.lock().unwrap();
        let shared = kept.apps.get_mut(app).filter(|a| a.on)?;
        let pass = shared.passes.iter_mut().find(|p| p.hash == hash && p.until > now && p.others.is_empty())?;
        pass.used = Some(now);
        pass.calls += 1;
        self.behind.lock().unwrap().get_or_insert_with(Instant::now);
        Some((pass.id.clone(), pass.name.clone()))
    }

    /// Closes the connections that `which` says yes to.
    fn cut(&self, which: impl Fn(&Live) -> bool) {
        for live in self.live.lock().unwrap().1.values().filter(|l| which(l)) {
            let _ = live.connection.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// A name that someone gave, on one line.
fn plain(name: &str) -> Answer<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err("say who the pass is for, in 60 characters or fewer".into());
    }
    Ok(name)
}

/// The paths for others that `new` has and `old` doesn't.
fn more_paths(old: &App, new: &App) -> Option<String> {
    let more: Vec<_> = new.outside.iter().flatten().filter(|p| !old.is_outside(p)).map(String::as_str).collect();
    (!more.is_empty()).then(|| more.join(", "))
}

impl Core {
    /// Opens and closes doors and tunnels, so that they are as the settings say.
    pub(crate) fn settle_outside(self: &Arc<Self>) {
        let outside = &self.outside;
        let closed = outside.turn.lock().unwrap();
        let kept = outside.kept.lock().unwrap().clone();
        let on: BTreeMap<_, _> = if *closed { BTreeMap::new() } else { kept.apps.iter().filter(|(_, a)| a.on).collect() };
        for id in on.keys().copied() {
            let has = outside.open.lock().unwrap().doors.contains_key(id);
            if !has {
                match Door::open(self, id) {
                    Ok(door) => drop(outside.open.lock().unwrap().doors.insert(id.clone(), door)),
                    Err(e) => eprintln!("{id} can't be shared: {e}"),
                }
            }
        }
        let door = |id: &String| outside.open.lock().unwrap().doors.get(id).map(|d| d.port);
        let wanted: HashMap<String, Task> = match kept.way {
            Way::Tailscale => on.iter().filter_map(|(id, a)| Some(((*id).clone(), Task::Tailscale { port: a.port, door: door(id)? }))).collect(),
            Way::Cloudflare => {
                let names: Vec<_> = on.iter().filter_map(|(id, a)| Some((a.host.clone()?, door(id)?))).collect();
                let task = kept.tunnel.clone().filter(|_| !names.is_empty()).map(|tunnel| Task::Cloudflare { tunnel, names, config: self.data.join("cloudflared.yml") });
                task.into_iter().map(|t| (String::new(), t)).collect()
            }
        };
        // All of them at once, since each can take a moment.
        let gone: Vec<_> = outside.open.lock().unwrap().tunnels.extract_if(|id, t| wanted.get(id) != Some(&t.task)).map(|(_, t)| t).collect();
        gone.iter().for_each(Tunnel::end);
        drop(gone);
        // Only once no tunnel leads to it, or another program could take its port and get the calls, passes and all.
        let shut: Vec<_> = outside.open.lock().unwrap().doors.extract_if(|id, _| !on.contains_key(id)).collect();
        drop(shut);
        outside.cut(|l| !on.contains_key(&l.app));
        for (id, task) in wanted {
            outside.open.lock().unwrap().tunnels.entry(id).or_insert_with(|| {
                let events = self.events.clone();
                Tunnel::start(task, move || events.tell("outside", ()))
            });
        }
        drop(closed);
        self.events.tell("outside", ());
    }

    /// Closes every door and ends every tunnel, before anything else stops.
    pub(crate) fn close_outside(self: &Arc<Self>) {
        *self.outside.turn.lock().unwrap() = true;
        self.settle_outside();
        self.keep_outside(Duration::ZERO);
    }

    fn keep_outside(&self, after: Duration) {
        let outside = &self.outside;
        if outside.behind.lock().unwrap().is_some_and(|since| since.elapsed() >= after) {
            // What's counted so far goes along with any other change.
            let _ = outside.change(|_| Ok(()));
        }
    }

    /// What has to be looked at every now and then: passes that ran out while a connection was open, and what's only counted.
    pub(crate) fn watch_outside(&self) {
        let outside = &self.outside;
        let now = now();
        let over: Vec<_> = outside.kept.lock().unwrap().apps.values().flat_map(|a| &a.passes).filter(|p| p.until <= now).map(|p| p.id.clone()).collect();
        if !over.is_empty() {
            outside.cut(|l| over.contains(&l.pass));
        }
        for (connection, _) in outside.waiting.lock().unwrap().1.values().filter(|(_, since)| since.elapsed() > ASK) {
            let _ = connection.shutdown(std::net::Shutdown::Both);
        }
        self.keep_outside(SAVE);
    }

    /// The name that an app has on the internet, and with its port where that isn't the usual one.
    fn host_outside(&self, id: &str) -> Option<String> {
        let (way, shared) = {
            let kept = self.outside.kept.lock().unwrap();
            (kept.way, kept.apps.get(id).filter(|a| a.on)?.clone())
        };
        match way {
            Way::Cloudflare => shared.host,
            Way::Tailscale => {
                let name = self.outside.open.lock().unwrap().tunnels.get(id)?.name()?;
                Some(if shared.port == 443 { name } else { format!("{name}:{}", shared.port) })
            }
        }
    }

    pub(crate) fn shown_outside(&self) -> Shown {
        let kept = self.outside.kept.lock().unwrap().clone();
        let host = self.host();
        let apps = kept.apps.iter().filter_map(|(id, a)| {
            let entry = self.registry.find(id).ok()?;
            let app = host.app(id).map(|a| (*a).clone()).or_else(|| cell_host::App::load(&entry.dir).ok());
            let tunnel = {
                let open = self.outside.open.lock().unwrap();
                open.tunnels.get(if kept.way == Way::Tailscale { id.as_str() } else { "" }).map(Tunnel::state)
            };
            let address = self.host_outside(id).map(|h| format!("https://{h}/"));
            let live = self.outside.live.lock().unwrap();
            Some(ShownApp {
                address,
                tunnel: tunnel.filter(|_| a.on),
                id: id.clone(),
                name: entry.name,
                on: a.on,
                port: a.port,
                host: a.host.clone(),
                paths: app.and_then(|a| a.outside),
                refused: self.outside.refused.lock().unwrap().get(id).map_or(0, |r| r.0),
                passes: a.passes.iter().map(|p| ShownPass {
                    id: p.id.clone(), name: p.name.clone(), made: p.made, until: p.until, used: p.used, calls: p.calls,
                    open: live.1.values().filter(|l| l.pass == p.id).count(),
                }).collect(),
            })
        });
        Shown { way: kept.way, apps: apps.collect(), tunnel: kept.tunnel, ports: PORTS, log: crate::logs::file(&self.store.logs(), LOG) }
    }

    /// Which apps are on the internet now, and where.
    pub(crate) fn addresses_outside(&self) -> BTreeMap<String, String> {
        self.shown_outside().apps.into_iter().filter(|a| a.on).map(|a| (a.id, a.address.unwrap_or_else(|| "the tunnel isn't up".into()))).collect()
    }

    /// Chooses the tunnel for everything that's shared.
    pub(crate) fn choose_tunnel(self: &Arc<Self>, way: Way, tunnel: Option<String>) -> Answer<()> {
        let tunnel = tunnel.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
        if let Some(t) = tunnel.as_ref().filter(|t| !is_tunnel(t)) {
            return Err(format!("\"{t}\" isn't the name or the id of a tunnel"));
        }
        self.outside.change(|kept| {
            kept.way = way;
            if tunnel.is_some() {
                kept.tunnel = tunnel;
            }
            if way == Way::Tailscale {
                // Each needs a port of its own, which it may not have had at Cloudflare.
                let mut free = PORTS.to_vec();
                for first in [true, false] {
                    for a in kept.apps.values_mut().filter(|a| a.on && PORTS.contains(&a.port) == first) {
                        let at = free.iter().position(|p| *p == a.port).unwrap_or(0);
                        if free.is_empty() {
                            a.on = false;
                        } else {
                            a.port = free.remove(at);
                        }
                    }
                }
            }
            if way == Way::Cloudflare {
                if kept.tunnel.is_none() {
                    return Err("say which tunnel, by the name that you gave it in `cloudflared tunnel create`".into());
                }
                // It has no address there, and stays as it is for when the other way is chosen again.
                kept.apps.values_mut().filter(|a| a.host.is_none()).for_each(|a| a.on = false);
            }
            Ok(())
        })?;
        self.settle_outside();
        Ok(())
    }

    /// Puts an app on the internet, for whoever has a pass.
    pub(crate) fn share(self: &Arc<Self>, id: &str, port: Option<u16>, host: Option<String>) -> Answer<()> {
        let app = self.registry.find(id)?.app()?;
        // Many apps trust whoever reaches them, since only their own windows could. So it's for the app to say.
        if app.outside.as_ref().is_none_or(Vec::is_empty) {
            return Err(format!("{} isn't made to be reached from outside. An app that is says what's for others in its app.json, in \"outside\".", app.name));
        }
        let host = host.map(|h| h.trim().trim_end_matches('.').to_ascii_lowercase()).filter(|h| !h.is_empty());
        if let Some(h) = host.as_ref().filter(|h| !is_host(h)) {
            return Err(format!("\"{h}\" isn't a whole name, like notes.example.com"));
        }
        if let Some(port) = port.filter(|p| !PORTS.contains(p)) {
            return Err(format!("Tailscale lets in ports 443, 8443 and 10000, and not {port}"));
        }
        self.outside.change(|kept| {
            let (way, mut it) = (kept.way, kept.apps.get(id).cloned().unwrap_or_default());
            let others: Vec<_> = kept.apps.iter().filter(|(other, a)| *other != id && a.on).map(|(_, a)| a.clone()).collect();
            it.on = true;
            it.host = host.or(it.host);
            let free = |p: &u16| others.iter().all(|o| o.port != *p);
            match way {
                Way::Tailscale => {
                    if let Some(taken) = port.filter(|p| !free(p)) {
                        return Err(format!("another app is shared on port {taken}"));
                    }
                    it.port = port.or(Some(it.port).filter(|p| PORTS.contains(p) && free(p))).or_else(|| PORTS.into_iter().find(free)).ok_or("Tailscale has room for three apps, and three are shared. Stop sharing one first")?;
                }
                Way::Cloudflare => match &it.host {
                    None => return Err("say which name it gets, like notes.example.com".into()),
                    Some(h) if others.iter().any(|o| o.host.as_ref() == Some(h)) => return Err(format!("another app is shared as {h}")),
                    Some(_) => {}
                },
            }
            kept.apps.insert(id.to_owned(), it);
            Ok(())
        })?;
        self.settle_outside();
        Ok(())
    }

    /// Takes an app off the internet. Its passes stay, and do nothing until it's shared again.
    pub(crate) fn unshare(self: &Arc<Self>, id: &str) -> Answer<()> {
        self.outside.change(|kept| {
            if let Some(a) = kept.apps.get_mut(id) {
                a.on = false;
            }
            Ok(())
        })?;
        self.settle_outside();
        Ok(())
    }

    /// Forgets that an app was ever shared, with its passes.
    pub(crate) fn forget_outside(self: &Arc<Self>, id: &str) -> Answer<()> {
        if self.outside.kept.lock().unwrap().apps.contains_key(id) {
            self.outside.change(|kept| Ok(drop(kept.apps.remove(id))))?;
            self.settle_outside();
        }
        Ok(())
    }

    /// What whoever has a pass for an app can reach in a new version of it, and can't in this one.
    pub(crate) fn more_outside(&self, id: &str, old: &App, new: &App) -> Option<String> {
        let shared = self.outside.kept.lock().unwrap().apps.get(id).is_some_and(|a| a.on || !a.passes.is_empty());
        let more = more_paths(old, new).filter(|_| shared)?;
        Some(crate::apps::plain(&format!("From the internet, whoever has a pass can reach {more}")))
    }

    pub(crate) fn make_pass(&self, id: &str, name: &str, days: Option<u32>) -> Answer<Made> {
        let name = plain(name)?;
        let days = days.unwrap_or(DAYS.0);
        if !(1..=DAYS.1).contains(&days) {
            return Err(format!("a pass is good for 1 to {} days", DAYS.1));
        }
        self.registry.find(id)?;
        let (pass, short) = (format!("cell_{}", random_hex()?), random_hex()?[..12].to_owned());
        let until = now() + i64::from(days) * DAY;
        self.outside.change(|kept| {
            let shared = kept.apps.entry(id.to_owned()).or_default();
            if shared.passes.iter().any(|p| p.name == name && p.until > now()) {
                return Err(format!("there is a pass for {name} already. End that one first, or give this one another name"));
            }
            // One that has run out and has the same name makes way.
            shared.passes.retain(|p| p.name != name);
            shared.passes.push(Pass { id: short.clone(), name, hash: hash(&pass), made: now(), until, used: None, calls: 0, others: Map::new() });
            Ok(())
        })?;
        self.events.tell("outside", ());
        let address = self.host_outside(id).map(|h| format!("https://{h}/"));
        Ok(Made { id: short, link: address.as_ref().map(|a| format!("{a}.cell/#{pass}")), pass, until, address })
    }

    /// Ends a pass, by its id or its name, and every connection that it has open.
    pub(crate) fn end_pass(&self, id: &str, which: &str) -> Answer<()> {
        let ended = self.outside.change(|kept| {
            let passes = kept.apps.get_mut(id).map(|a| &mut a.passes).ok_or("there are no passes for this app")?;
            let at = passes.iter().position(|p| p.id == which || p.name == which).ok_or_else(|| format!("there is no pass for {which}"))?;
            Ok(passes.remove(at).id)
        })?;
        self.outside.cut(|l| l.pass == ended);
        self.events.tell("outside", ());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_new_version_says_what_more_others_can_reach() {
        let app = |outside: &str| App::parse(&format!(r#"{{"id":"a.b","name":"A","compatibilityDate":"2026-12-01","workers":{{"web":{{"main":"a.js"}}}}{outside}}}"#)).unwrap();
        let (none, some, empty) = (app(""), app(r#","outside":["/a","/b/"]"#), app(r#","outside":[]"#));
        assert_eq!(more_paths(&some, &app(r#","outside":["/a/x","/b","/c"]"#)).as_deref(), Some("/b, /c"));
        assert_eq!((more_paths(&none, &some).as_deref(), more_paths(&empty, &some).as_deref()), (Some("/a, /b/"), Some("/a, /b/")));
        assert!([(&none, &none), (&some, &some), (&some, &none), (&some, &empty)].iter().all(|(old, new)| more_paths(old, new).is_none()));
    }

    #[test]
    fn a_pass_is_for_one_app_while_it_lasts() {
        let file = std::env::temp_dir().join(format!("wdt-outside-{}.json", std::process::id()));
        let outside = Outside::load(file.clone());
        let pass = |name: &str, until: i64, others: Value| Pass { id: name.into(), name: name.into(), hash: hash(name), made: 0, until, used: None, calls: 0, others: serde_json::from_value(others).unwrap() };
        outside.change(|kept| {
            let passes = vec![pass("good", i64::MAX, Value::Object(Map::new())), pass("old", 1, Value::Object(Map::new())), pass("later", i64::MAX, serde_json::json!({ "only": "GET" }))];
            kept.apps.insert("a.a".into(), Shared { on: true, passes: passes.clone(), ..Shared::default() });
            kept.apps.insert("a.off".into(), Shared { passes, ..Shared::default() });
            kept.apps.insert("a.b".into(), Shared { on: true, ..Shared::default() });
            Ok(())
        }).unwrap();
        assert_eq!(outside.admit("a.a", "good"), Some(("good".into(), "good".into())));
        for (app, given) in [("a.a", "old"), ("a.a", "later"), ("a.a", ""), ("a.a", &hash("good")), ("a.off", "good"), ("a.b", "good"), ("a.c", "good")] {
            assert_eq!(outside.admit(app, given), None, "{app} with {given}");
        }
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        let again = Outside::load(file.clone());
        assert!(again.admit("a.a", "good").is_some() && again.kept.lock().unwrap().apps["a.a"].passes[2].others["only"] == "GET");

        fs::write(&file, "{\"apps\": 1}").unwrap();
        let broken = Outside::load(file.clone());
        assert!(broken.admit("a.a", "good").is_none() && broken.change(|_| Ok(())).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "{\"apps\": 1}");
        fs::remove_file(file).unwrap();
    }
}

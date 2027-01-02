//! Accounts that someone links with Cell once, for the apps that they let use them. The key is with the apps' secrets,
//! and what's said about it here goes to the page. An app asks for the key each time that it uses it, so a no counts at
//! once.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use cell_host::connections::{ALL, Service, service};
use cell_host::secrets;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use ureq::Agent;
use ureq::http::Response;
use ureq::tls::{RootCerts, TlsConfig};

use crate::apps::{Registry, plain};
use crate::clones::now;
use crate::{Answer, Core, git, replace};

/// What the keys are kept under, with the apps' secrets. No app can have this id.
const KEYS: &str = "(connections)";
/// Cell as GitHub knows it, for signing in on GitHub's own page. It's the client ID of an OAuth app there, which is no
/// secret. Until Cell has one, a token does the same. `CELL_GITHUB_APP` is for trying one out.
const GITHUB_APP: Option<&str> = None;
/// What signing in there asks for: repositories, and which organizations someone is in.
const GITHUB_SCOPE: &str = "repo read:org";
/// The most that an answer about an account can have.
const MOST: u64 = 1 << 20;

fn github_app() -> Option<String> {
    std::env::var("CELL_GITHUB_APP").ok().filter(|id| !id.is_empty()).or(GITHUB_APP.map(str::to_owned))
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum How {
    /// On the service's own page.
    SignIn,
    /// With a token that someone made there.
    Token,
}

/// An account that's linked. The key itself is never in here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Linked {
    /// Whose it is, as the service says.
    who: String,
    how: How,
    /// When, and until when the key is good if the service says so, in milliseconds since 1970.
    since: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    until: Option<i64>,
    /// Whether the service turned the key away the last time that Cell looked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    refused: bool,
    /// For GitHub: whether Cell gets apps from Git with it, where Git itself isn't signed in.
    #[serde(default = "yes")]
    git: bool,
}

fn yes() -> bool {
    true
}

/// A sign-in that waits for someone to say yes on the service's page.
#[derive(Debug, Clone, Serialize)]
struct Doing {
    /// What they type there.
    code: String,
    page: String,
    #[serde(skip)]
    turn: u64,
}

/// A service as the page shows it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Shown {
    id: &'static str,
    name: &'static str,
    linked: Option<Linked>,
    /// Whether it can be linked on its own page.
    signs_in: bool,
    doing: Option<Doing>,
    /// Why the last sign-in came to nothing.
    problem: Option<String>,
    /// Where someone makes a token, and where they end one.
    makes: String,
    manages: String,
}

pub struct Connections {
    file: PathBuf,
    /// The name of a key, apart from those of another Cell with data of its own.
    of: String,
    linked: Mutex<BTreeMap<String, Linked>>,
    /// Keys that were read already. A keychain may take a while.
    keys: Mutex<HashMap<String, String>>,
    doing: Mutex<HashMap<&'static str, Result<Doing, String>>>,
    turns: Mutex<u64>,
}

fn known(id: &str) -> Answer<Service> {
    service(id).ok_or_else(|| format!("Cell links accounts at {}, and not at {}", ALL.join(" and "), plain(id)))
}

fn agent() -> Agent {
    let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build();
    // A key goes to the address that it's for, and on to no other.
    Agent::config_builder().tls_config(tls).http_status_as_error(false).max_redirects(0).user_agent("cell").timeout_global(Some(Duration::from_secs(30))).build().into()
}

fn read(name: &str, answer: Result<Response<ureq::Body>, ureq::Error>) -> Answer<(u16, Response<()>, Value)> {
    let (head, mut body) = answer.map_err(|e| format!("{name} doesn't answer: {e}"))?.into_parts();
    let mut text = String::new();
    body.as_reader().take(MOST).read_to_string(&mut text).map_err(|e| format!("{name} doesn't answer: {e}"))?;
    Ok((head.status.as_u16(), Response::from_parts(head, ()), serde_json::from_str(&text).unwrap_or_default()))
}

/// Who a key is of, and until when it's good.
type Whose = (String, Option<i64>);

/// Asks the service whose key this is. The outer error says that it couldn't be asked, and the inner one that it turned
/// the key away.
fn whose(service: &Service, key: &str) -> Answer<Result<Whose, String>> {
    let agent = agent();
    let ask = |path: &str| read(service.name, agent.get(format!("{}{path}", service.api)).header("authorization", format!("Bearer {key}")).header("accept", "application/json").call());
    let no = |why: &str| Ok(Err(format!("{} doesn't take this. {why}", service.name)));
    let odd = |status| Err(format!("{} answered with {status}, so Cell can't tell whether the key is good. Try again later.", service.name));
    if service.id == "github" {
        let (status, head, said) = ask("/user")?;
        return match (status, said["login"].as_str()) {
            (200, Some(who)) => {
                let until = head.headers().get("github-authentication-token-expiration").and_then(|t| t.to_str().ok()).and_then(moment);
                Ok(Ok((plain(who), until)))
            }
            (401, _) => no("It may have run out, or not be all of it."),
            (403, _) => no("It isn't a key of a person's own account."),
            _ => odd(status),
        };
    }
    let (status, _, said) = ask("/client/v4/user/tokens/verify")?;
    let (own, until) = (status == 200 && said["result"]["status"] == "active", said["result"]["expires_on"].as_str().and_then(moment));
    let (listed, _, all) = ask("/client/v4/accounts?per_page=50")?;
    let names: Vec<_> = all["result"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str()).map(plain).collect();
    match (own, listed == 200 && !names.is_empty()) {
        (_, true) => Ok(Ok((names.join(", "), until))),
        // One that may not read which accounts there are still has a name of its own.
        (true, false) => Ok(Ok((format!("token {}", plain(said["result"]["id"].as_str().unwrap_or_default()).chars().take(8).collect::<String>()), until))),
        (false, _) if status >= 500 || status == 429 => odd(status),
        _ => no("It may have run out, or not be all of it."),
    }
}

/// A time as the services write it, in milliseconds since 1970: `2027-03-01T10:00:00Z`, or `2027-03-01 10:00:00 UTC`.
fn moment(text: &str) -> Option<i64> {
    let text = text.trim().replacen(' ', "T", 1).replace(" UTC", "Z").replace(' ', "");
    let at = text.rfind(['+', '-']).filter(|i| *i > 18 && !text[*i..].contains(':') && text.len() == i + 5);
    let text = at.map_or(text.clone(), |i| format!("{}:{}", &text[..i + 3], &text[i + 3..]));
    Some(OffsetDateTime::parse(&text, &Rfc3339).ok()?.unix_timestamp() * 1000)
}

/// What someone pasted, if it can be a token.
fn token(service: &Service, text: &str) -> Answer<String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Paste the token first.".into());
    }
    if text.len() > 2000 || !text.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("That isn't a token. One is a single word of letters, digits and signs.".into());
    }
    if service.id == "cloudflare" && text.starts_with("cfk_") {
        return Err("That's your Global API Key, which can do everything in your account. Make a token instead.".into());
    }
    Ok(text.to_owned())
}

impl Connections {
    /// One that can't be read is as if nothing were linked.
    pub fn load(data: &Path) -> Self {
        let file = data.join("connections.json");
        let linked = fs::read(&file).ok().and_then(|text| serde_json::from_slice::<BTreeMap<String, Value>>(&text).ok()).unwrap_or_default();
        // Other data has accounts of its own, and the keychain is the same.
        let of = if std::env::var_os("CELL_DATA").is_some() { format!(" in {}", data.canonicalize().unwrap_or_else(|_| data.to_owned()).display()) } else { String::new() };
        let linked = linked.into_iter().filter_map(|(id, one)| Some((id, serde_json::from_value(one).ok()?))).collect();
        Self { file, of, linked: Mutex::new(linked), keys: Mutex::default(), doing: Mutex::default(), turns: Mutex::default() }
    }

    fn change<T>(&self, f: impl FnOnce(&mut BTreeMap<String, Linked>) -> T) -> Answer<T> {
        let mut all = self.linked.lock().unwrap();
        let mut next = all.clone();
        let result = f(&mut next);
        replace(&self.file, &serde_json::to_vec_pretty(&next).map_err(|e| e.to_string())?)?;
        *all = next;
        Ok(result)
    }

    fn get(&self, id: &str) -> Option<Linked> {
        self.linked.lock().unwrap().get(id).cloned()
    }

    fn place(&self, id: &str) -> String {
        format!("{id}{}", self.of)
    }

    fn key(&self, id: &str) -> Answer<Option<String>> {
        if self.get(id).is_none() {
            return Ok(None);
        }
        let mut keys = self.keys.lock().unwrap();
        if let Some(key) = keys.get(id) {
            return Ok(Some(key.clone()));
        }
        let key = secrets::get(KEYS, &self.place(id))?;
        keys.extend(key.iter().map(|k| (id.to_owned(), k.clone())));
        Ok(key)
    }

    /// The key of an account for an app that asks, or why it doesn't get it.
    pub fn give(&self, registry: &Registry, app: &str, id: &str) -> Answer<String> {
        let (name, entry) = (known(id)?.name, registry.find(app)?);
        if !entry.may_use(id) {
            return Err(format!("{} isn't allowed to use your {name} account. You can change that in its settings in Cell, under Reach.", entry.name));
        }
        self.key(id)?.ok_or_else(|| format!("No {name} account is linked. You can link one in Cell's Settings, under Connections."))
    }

    /// What Git signs in with where it has nothing of its own: the site, and the key for it.
    pub fn for_git(&self) -> Option<(String, String)> {
        self.get("github").filter(|l| l.git)?;
        Some((service("github")?.web, self.key("github").ok().flatten()?))
    }

    fn begin(&self, id: &'static str, is: Option<Result<Doing, String>>) {
        let mut doing = self.doing.lock().unwrap();
        match is {
            Some(is) => drop(doing.insert(id, is)),
            None => drop(doing.remove(id)),
        }
    }

    /// Whether nobody has stopped this sign-in, or begun another.
    fn goes_on(&self, id: &str, turn: u64) -> bool {
        matches!(self.doing.lock().unwrap().get(id), Some(Ok(d)) if d.turn == turn)
    }
}

impl Core {
    pub fn shown_connections(&self) -> Value {
        let app = github_app();
        let all = ALL.iter().filter_map(|id| service(id)).map(|s| {
            let linked = self.connections.get(s.id);
            let (makes, manages) = if s.id == "github" {
                let signed_in = linked.as_ref().is_some_and(|l| l.how == How::SignIn);
                (format!("{}/settings/personal-access-tokens/new?name=Cell&description=For%20the%20apps%20that%20you%20let%20use%20it%20in%20Cell&expires_in=90&contents=write&issues=write&pull_requests=write", s.web),
                 app.as_ref().filter(|_| signed_in).map_or_else(|| format!("{}/settings/personal-access-tokens", s.web), |app| format!("{}/settings/connections/applications/{app}", s.web)))
            } else {
                let may = [("workers_scripts", "edit"), ("workers_kv_storage", "edit"), ("workers_r2", "edit"), ("d1", "edit"), ("queues", "edit"), ("account_settings", "read")];
                let may = may.map(|(key, what)| format!("%7B%22key%22%3A%22{key}%22%2C%22type%22%3A%22{what}%22%7D")).join("%2C");
                (format!("{}/profile/api-tokens?permissionGroupKeys=%5B{may}%5D&accountId=%2A&zoneId=all&name=Cell", s.web), format!("{}/profile/api-tokens", s.web))
            };
            let (doing, problem) = match self.connections.doing.lock().unwrap().get(s.id) {
                Some(Ok(doing)) => (Some(doing.clone()), None),
                Some(Err(why)) => (None, Some(why.clone())),
                None => (None, None),
            };
            Shown { id: s.id, name: s.name, linked, signs_in: s.id == "github" && app.is_some(), doing, problem, makes, manages }
        });
        json!(all.collect::<Vec<_>>())
    }

    fn tell_connections(&self) {
        self.events.tell("connections", ());
    }

    /// Links an account with a token that someone made at the service.
    pub fn link(&self, id: &str, text: &str) -> Answer<()> {
        let service = known(id)?;
        let key = token(&service, text)?;
        let (who, until) = whose(&service, &key)??;
        self.keep_key(&service, &key, Linked { who, how: How::Token, since: now(), until, refused: false, git: true })
    }

    fn keep_key(&self, service: &Service, key: &str, mut linked: Linked) -> Answer<()> {
        let all = &self.connections;
        let before = all.get(service.id);
        // Someone who let an app use one account said nothing of another.
        if before.as_ref().is_none_or(|b| b.who != linked.who) {
            self.take_back(service.id)?;
        }
        secrets::set(KEYS, &all.place(service.id), key)?;
        linked.git = before.is_none_or(|b| b.git);
        let mut keys = all.keys.lock().unwrap();
        all.change(|l| l.insert(service.id.to_owned(), linked))?;
        keys.insert(service.id.to_owned(), key.to_owned());
        drop(keys);
        all.begin(service.id, None);
        self.tell_connections();
        Ok(())
    }

    /// Forgets which apps may use an account, so that each asks again.
    fn take_back(&self, id: &str) -> Answer<()> {
        for app in self.registry.all().iter().filter(|e| e.connections.contains_key(id)) {
            self.registry.edit(&app.id, |e| { e.connections.remove(id); })?;
        }
        self.events.tell("apps", ());
        Ok(())
    }

    pub fn unlink(&self, id: &str) -> Answer<()> {
        let service = known(id)?;
        let all = &self.connections;
        all.begin(service.id, None);
        // From here on no app gets it, whatever the keychain says.
        {
            let mut keys = all.keys.lock().unwrap();
            all.change(|l| l.remove(id))?;
            keys.remove(id);
        }
        let gone = secrets::delete(KEYS, &all.place(id)).map_err(|e| format!("No app can use the account any more, but its key is still kept: {e}"));
        let back = self.take_back(id);
        self.tell_connections();
        gone.and(back)
    }

    /// Asks the service whether it still takes the key.
    pub fn check_connection(&self, id: &str) -> Answer<()> {
        let service = known(id)?;
        let key = self.connections.key(id)?.ok_or_else(|| format!("No {} account is linked", service.name))?;
        let said = whose(&service, &key)?;
        self.connections.change(|l| {
            if let Some(l) = l.get_mut(id) {
                l.refused = said.is_err();
                if let Ok((who, until)) = said {
                    (l.who, l.until) = (who, until);
                }
            }
        })?;
        self.tell_connections();
        Ok(())
    }

    /// Lets an app use an account, or not. That counts at once.
    pub fn let_use(&self, app: &str, id: &str, on: bool) -> Answer<()> {
        let (service, entry) = (known(id)?, self.registry.find(app)?);
        if on && !entry.app()?.connections().contains(&id) {
            return Err(format!("{} doesn't ask for a {} account", entry.name, service.name));
        }
        if on && self.connections.get(id).is_none() {
            return Err(format!("No {} account is linked yet", service.name));
        }
        self.registry.edit(app, |e| { e.connections.insert(id.to_owned(), on); })?;
        self.events.tell("apps", ());
        Ok(())
    }

    /// Whether Cell gets apps from Git with the account at GitHub.
    pub fn let_git(&self, on: bool) -> Answer<()> {
        self.connections.change(|l| l.get_mut("github").map(|l| l.git = on))?;
        self.tell_connections();
        Ok(())
    }

    /// Begins a sign-in on the service's own page, and goes on once someone has said yes there.
    pub fn sign_in(self: &Arc<Self>, id: &str) -> Answer<Value> {
        let service = known(id)?;
        let app = github_app().filter(|_| service.id == "github").ok_or_else(|| format!("Cell can't sign in at {} yet. Use a token.", service.name))?;
        let (agent, at) = (agent(), format!("{}/login/device/code", service.web));
        let (status, _, said) = read(service.name, agent.post(at).header("accept", "application/json").send_form([("client_id", app.as_str()), ("scope", GITHUB_SCOPE)]))?;
        let word = |what: &str| said[what].as_str().map(plain);
        let (Some(asks), Some(code), Some(page)) = (word("device_code"), word("user_code"), word("verification_uri")) else {
            return Err(format!("{} doesn't let Cell sign in: {}", service.name, word("error_description").or(word("error")).unwrap_or(format!("it answered with {status}"))));
        };
        // Cell shows this to be opened, so it has to be a page of theirs.
        if !page.starts_with(&format!("{}/", service.web)) {
            return Err(format!("{} sent an address that isn't its own", service.name));
        }
        let turn = {
            let mut turns = self.connections.turns.lock().unwrap();
            *turns += 1;
            *turns
        };
        let doing = Doing { code, page, turn };
        let shown = json!(doing);
        self.connections.begin(service.id, Some(Ok(doing)));
        self.tell_connections();
        let end = Instant::now() + Duration::from_secs(said["expires_in"].as_u64().unwrap_or(900).min(3600));
        let pause = said["interval"].as_u64().unwrap_or(5).clamp(1, 60);
        let core = self.clone();
        thread::spawn(move || {
            let done = core.wait_for_yes(&service, &app, &asks, turn, pause, end);
            if let Err(why) = done && core.connections.goes_on(service.id, turn) {
                core.connections.begin(service.id, Some(Err(why)));
                core.tell_connections();
            }
        });
        Ok(shown)
    }

    fn wait_for_yes(&self, service: &Service, app: &str, asks: &str, turn: u64, mut pause: u64, end: Instant) -> Answer<()> {
        let (agent, at) = (agent(), format!("{}/login/oauth/access_token", service.web));
        loop {
            for _ in 0..pause * 4 {
                thread::sleep(Duration::from_millis(250));
                if !self.connections.goes_on(service.id, turn) {
                    return Ok(());
                }
            }
            if Instant::now() > end {
                return Err("Nobody said yes in time. Sign in again for a new code.".into());
            }
            let form = [("client_id", app), ("device_code", asks), ("grant_type", "urn:ietf:params:oauth:grant-type:device_code")];
            // One that doesn't come through is tried again, until the code runs out.
            let Ok((_, _, said)) = read(service.name, agent.post(&at).header("accept", "application/json").send_form(form)) else { continue };
            if let Some(key) = said["access_token"].as_str() {
                let (who, good) = whose(service, key)??;
                if !self.connections.goes_on(service.id, turn) {
                    return Ok(());
                }
                let until = said["expires_in"].as_i64().map(|s| now() + s * 1000).or(good);
                return self.keep_key(service, key, Linked { who, how: How::SignIn, since: now(), until, refused: false, git: true });
            }
            match said["error"].as_str() {
                Some("authorization_pending") | None => {}
                Some("slow_down") => pause = said["interval"].as_u64().unwrap_or(pause + 5).clamp(1, 60),
                Some("access_denied") => return Err(format!("You said no at {}, so nothing is linked.", service.name)),
                Some("expired_token") => return Err("Nobody said yes in time. Sign in again for a new code.".into()),
                Some(other) => return Err(format!("{} ended the sign-in: {}", service.name, plain(said["error_description"].as_str().unwrap_or(other)))),
            }
        }
    }

    /// Ends a sign-in that waits, or takes away what was said about the last one.
    pub fn stop_sign_in(&self, id: &str) -> Answer<()> {
        self.connections.begin(known(id)?.id, None);
        self.tell_connections();
        Ok(())
    }
}

/// Lets Git sign in at GitHub with what's linked, where it can't by itself.
pub fn help_git(connections: &Arc<Connections>) {
    let connections = connections.clone();
    git::signs_in_with(move || connections.for_git());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_read_as_either_service_writes_it() {
        for text in ["2027-03-01 10:00:00 UTC", "2027-03-01T10:00:00Z", "2027-03-01T10:00:00.000Z", "2027-03-01 12:00:00 +0200", "2027-03-01T05:30:00-04:30"] {
            assert_eq!(moment(text), Some(1_803_895_200_000), "{text}");
        }
        for text in ["", "soon", "2027-03-01", "2027-13-01 10:00:00 UTC"] {
            assert_eq!(moment(text), None, "{text}");
        }
    }

    #[test]
    fn only_what_can_be_a_token_is_taken() {
        let (github, cloudflare) = (service("github").unwrap(), service("cloudflare").unwrap());
        assert_eq!(token(&github, " github_pat_1\n").as_deref(), Ok("github_pat_1"));
        for wrong in ["", "  ", "two words", "a\r\nx: y", "t\u{200b}"] {
            assert!(token(&github, wrong).is_err(), "{wrong:?}");
        }
        assert!(token(&cloudflare, "cfk_abc").unwrap_err().contains("Global API Key") && token(&cloudflare, "cfut_abc").is_ok());
    }
}

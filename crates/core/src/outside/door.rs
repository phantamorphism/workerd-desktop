//! Where calls from outside come in, one door for each app. Everything that a tunnel brings comes from this
//! computer as far as the network goes, so that says nothing, and neither does any name or address in the call. Which
//! app it's for is settled by the door, and who it's from by the pass.

use std::io::{self, BufReader};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use cell_host::http::{Forward, Head, Stream, answer, forward};
use cell_host::{LogLine, Status};
use serde_json::json;

use super::{Caller, From, LOG, Live, Way, hash};
use crate::{Answer, Core};

/// How many connections one door has at once, and how many of all doors have yet to show a pass. Anyone can make
/// those, and Cell has other uses for its files.
const MOST: usize = 256;
const WAITING: usize = 32;
/// The door's own pages.
const OWN: &str = "/.cell/";
const PAGE: &str = include_str!("in.html");
const SCRIPT: &str = include_str!("in.js");
const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

pub struct Door {
    pub port: u16,
    shut: Arc<AtomicBool>,
}

impl Door {
    pub fn open(core: &Arc<Core>, id: &str) -> Answer<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
        let door = Self { port: listener.local_addr().map_err(|e| e.to_string())?.port(), shut: Arc::default() };
        let (core, id, shut, inside) = (core.clone(), id.to_owned(), door.shut.clone(), Arc::new(AtomicUsize::new(0)));
        thread::spawn(move || {
            for s in listener.incoming() {
                if shut.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(s) = s else {
                    // There's no more room for files, and there won't be at once.
                    thread::sleep(Duration::from_millis(100));
                    continue;
                };
                let (core, id, inside) = (core.clone(), id.clone(), inside.clone());
                thread::spawn(move || {
                    let _ = s.set_nodelay(true);
                    let many = inside.fetch_add(1, Ordering::SeqCst);
                    let s = Stream::Tcp(s);
                    let _ = if many < MOST { come_in(&s, &core, &id) } else { say(&s, 503, "Too many calls at once. Try again in a moment.") };
                    s.end();
                    inside.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        Ok(door)
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.shut.store(true, Ordering::SeqCst);
        // It only looks when someone comes.
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
    }
}

fn say(to: &Stream, status: u16, text: &str) -> io::Result<()> {
    answer(to, status, &[("Content-Type", "text/plain; charset=utf-8"), ("X-Content-Type-Options", "nosniff"), ("Cache-Control", "no-store")], text.as_bytes())
}

/// The path of a request, when everyone who reads it reads the same. The app's own list of paths is checked against
/// it as it's written, so nothing in it may lead elsewhere.
fn path_of(target: &str) -> Option<&str> {
    if !target.starts_with('/') || target.starts_with("//") || !target.bytes().all(|b| b.is_ascii_graphic() && b != b'\\' && b != b'#') {
        return None;
    }
    let path = target.split('?').next()?;
    let lower = path.to_ascii_lowercase().replace("%2e", ".");
    let leads = lower.split('/').any(|p| p == "." || p == "..") || ["%2f", "%5c", "%00"].iter().any(|c| lower.contains(c));
    (!leads).then_some(path)
}

/// A cookie that's only for this app, since the apps of one computer can have one name and differ by their port.
fn cookie_of(id: &str) -> String {
    format!("{COOKIE}{}", &hash(id)[..12])
}
/// Browsers take it only over https, for this name alone.
const COOKIE: &str = "__Host-cell-";

/// Takes a pass out of a request, so that the app never sees it.
fn take_pass(head: &mut Head, id: &str) -> Option<(String, From)> {
    let given = head.get("cell-pass").map(str::to_owned);
    head.put("cell-pass", None);
    let cookies = head.get("cookie").unwrap_or("").to_owned();
    let (ours, rest): (Vec<_>, Vec<_>) = cookies.split(';').map(str::trim).filter(|c| !c.is_empty()).partition(|c| c.starts_with(COOKIE));
    head.put("cookie", Some(rest.join("; ")).filter(|c| !c.is_empty()));
    if let Some(pass) = given {
        return Some((pass, From::Program));
    }
    // The app may have passes of its own, and those are for it.
    let bearer = head.get("authorization").and_then(|a| a.split_once(' ')).filter(|(kind, _)| kind.eq_ignore_ascii_case("bearer")).map(|(_, p)| p.trim().to_owned());
    if let Some(pass) = bearer.filter(|p| p.starts_with("cell_")) {
        head.put("authorization", None);
        return Some((pass, From::Program));
    }
    let named = cookie_of(id) + "=";
    ours.iter().find_map(|c| c.strip_prefix(&named)).map(|p| (p.to_owned(), From::Browser))
}

/// Whether a browser sends this on behalf of this app's own page, or because someone went to it. A cookie goes along
/// with what another page asks for too, such as another app's on another port of this name.
fn is_own(head: &Head, host: &str) -> bool {
    let from = head.get("origin").is_none_or(|o| o == format!("https://{host}"));
    let goes = head.method == "GET" && head.get("sec-fetch-mode") == Some("navigate") && head.get("sec-fetch-dest") == Some("document");
    from && head.get("sec-fetch-site").is_none_or(|site| site == "same-origin" || site == "none" || goes)
}

/// Text in a header is ASCII, and JSON has a way to say the rest in that.
fn ascii(text: &str) -> String {
    let mut out = String::new();
    for unit in text.encode_utf16() {
        match u8::try_from(unit) {
            Ok(b) if b.is_ascii() => out.push(b as char),
            _ => out += &format!("\\u{unit:04x}"),
        }
    }
    out
}

/// Someone who hasn't shown a pass yet, for as long as this lives.
struct Waits<'a> {
    core: &'a Core,
    n: u64,
}

impl<'a> Waits<'a> {
    fn new(core: &'a Core, connection: &TcpStream) -> io::Result<Option<Self>> {
        let (end, mut waiting) = (Instant::now() + Duration::from_secs(3), core.outside.waiting.lock().unwrap());
        // Whoever has a pass is through here in no time.
        while waiting.1.len() >= WAITING {
            drop(waiting);
            if Instant::now() > end {
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(20));
            waiting = core.outside.waiting.lock().unwrap();
        }
        waiting.0 += 1;
        let n = waiting.0;
        waiting.1.insert(n, (connection.try_clone()?, Instant::now()));
        Ok(Some(Self { core, n }))
    }
}

impl Drop for Waits<'_> {
    fn drop(&mut self) {
        self.core.outside.waiting.lock().unwrap().1.remove(&self.n);
    }
}

fn come_in(s: &Stream, core: &Arc<Core>, id: &str) -> io::Result<()> {
    let Stream::Tcp(connection) = s else { return Ok(()) };
    let Some(waits) = Waits::new(core, connection)? else {
        return say(s, 503, "Too many calls at once. Try again in a moment.");
    };
    let mut from = BufReader::new(s);
    let mut head = Head::read(&mut from)?;
    let target = head.target.clone();
    let Some(path) = path_of(&target).filter(|_| head.is_plain()) else {
        return say(s, 400, "This request can't be read.");
    };
    if head.get("x-forwarded-proto").is_some_and(|p| p.eq_ignore_ascii_case("http")) {
        return say(s, 403, "Use https. Without it, others on the way can read the pass.");
    }
    let Some(host) = core.host_outside(id) else {
        return say(s, 503, "It isn't up yet.");
    };
    if let Some(own) = path.strip_prefix(OWN) {
        return own_page(s, core, id, &host, &head, from, own);
    }
    let caller = take_pass(&mut head, id).filter(|(_, by)| *by == From::Program || is_own(&head, &host)).and_then(|(pass, by)| {
        let (pass, name) = core.outside.admit(id, &pass)?;
        Some(Caller { pass, name, from: by })
    });
    let Some(caller) = caller else {
        refused(core, id);
        // Someone who came with a browser can give a pass.
        return if head.method == "GET" && head.get("sec-fetch-dest") == Some("document") { page(s, 401) } else { needs_pass(s) };
    };
    drop(waits);
    let app = core.host().app(id);
    if path.starts_with("/.host/") || !app.is_some_and(|a| a.is_outside(path)) {
        return say(s, 404, "This isn't shared.");
    }
    let Some((port, session)) = core.host().gate(id).filter(|_| matches!(core.host().status(id), Status::Running { .. })) else {
        return say(s, 503, "The app isn't running.");
    };
    // Each tunnel says it in a header of its own, and leaves the other one's as the caller wrote it.
    let way = core.outside.kept.lock().unwrap().way;
    let at = head.get(if way == Way::Cloudflare { "cf-connecting-ip" } else { "x-forwarded-for" }).unwrap_or("").to_owned();
    log(core, &caller.name, format!("{} {id}{path}{}", head.method, if at.is_empty() { String::new() } else { format!(" from {at}") }));
    // What the tunnel says about the call, or the caller about themselves, is nothing for the app to go by.
    head.keep(|name| !["host-session", "x-called-by", "forwarded", "x-real-ip", "true-client-ip"].contains(&name) && !["cell-", "cf-", "x-forwarded-", "tailscale-"].iter().any(|p| name.starts_with(p)));
    let who = ascii(&json!(caller).to_string());

    // From here on it can be cut off.
    let n = {
        let mut live = core.outside.live.lock().unwrap();
        live.0 += 1;
        let n = live.0;
        live.1.insert(n, Live { app: id.to_owned(), pass: caller.pass.clone(), connection: connection.try_clone()? });
        n
    };
    // The pass may have ended since it was looked at.
    let good = core.outside.kept.lock().unwrap().apps.get(id).is_some_and(|a| a.on && a.passes.iter().any(|p| p.id == caller.pass));
    let done = if good {
        forward(&head, from, &Forward { port, path: &head.target, says: &[("host", &host), ("host-session", &session), ("cell-caller", &who)], drops: &[], upgrades: true, guards: Some(COOKIE), adds: Some(core.devices(id)) })
    } else {
        needs_pass(s)
    };
    core.outside.live.lock().unwrap().1.remove(&n);
    done
}

fn needs_pass(s: &Stream) -> io::Result<()> {
    answer(s, 401, &[("Content-Type", "text/plain; charset=utf-8"), ("WWW-Authenticate", "Bearer"), ("Cache-Control", "no-store")], b"This needs a pass.")
}

fn log(core: &Core, who: &str, text: String) {
    core.logs.lock().unwrap().write(LOG, &LogLine { n: 0, source: who.to_owned(), text });
}

/// Counts a call that was turned away. They all go in one line a minute, since anyone can make them.
fn refused(core: &Core, id: &str) {
    let mut all = core.outside.refused.lock().unwrap();
    let (total, new, last) = all.entry(id.to_owned()).or_default();
    *total += 1;
    *new += 1;
    if last.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
        log(core, "nobody", format!("{new} without a good pass, to {id}"));
        (*new, *last) = (0, Some(Instant::now()));
    }
}

fn page(s: &Stream, status: u16) -> io::Result<()> {
    own(s, status, "text/html; charset=utf-8", PAGE)
}

fn own(s: &Stream, status: u16, kind: &str, text: &str) -> io::Result<()> {
    answer(s, status, &[("Content-Type", kind), ("Content-Security-Policy", POLICY), ("X-Content-Type-Options", "nosniff"), ("Referrer-Policy", "no-referrer"), ("Cache-Control", "no-store")], text.as_bytes())
}

/// The page where a browser gives a pass, and keeps it in a cookie that no page can read.
fn own_page(s: &Stream, core: &Arc<Core>, id: &str, host: &str, head: &Head, from: BufReader<&Stream>, which: &str) -> io::Result<()> {
    let to_cookie = |pass: &str, seconds: i64, text: &str| {
        let cookie = format!("{}={pass}; Path=/; Max-Age={seconds}; Secure; HttpOnly; SameSite=Lax", cookie_of(id));
        answer(s, 200, &[("Content-Type", "text/plain; charset=utf-8"), ("Set-Cookie", &cookie), ("Cache-Control", "no-store")], text.as_bytes())
    };
    match (head.method.as_str(), which) {
        ("GET", "") => page(s, 200),
        ("GET", "in.js") => own(s, 200, "text/javascript; charset=utf-8", SCRIPT),
        ("POST", "in" | "out") if head.get("origin") != Some(&format!("https://{host}")) => say(s, 403, "This is for the page itself."),
        ("POST", "in") => {
            let given = String::from_utf8_lossy(&head.body(from, 200)?).trim().to_owned();
            // Someone may have sent this browser here with a pass of their own, to have what it does next as theirs.
            let named = cookie_of(id) + "=";
            let has = head.get("cookie").unwrap_or("").split(';').find_map(|c| c.trim().strip_prefix(&named));
            if has.is_some_and(|has| has != given && core.outside.admit(id, has).is_some()) && head.get("cell-replace").is_none() {
                return say(s, 409, "This browser has another pass.");
            }
            let Some((pass, _)) = core.outside.admit(id, &given) else {
                refused(core, id);
                return needs_pass(s);
            };
            let until = core.outside.kept.lock().unwrap().apps.get(id).and_then(|a| a.passes.iter().find(|p| p.id == pass)).map_or(0, |p| p.until);
            // What its own window opens with, if that's for others too.
            let app = core.host().app(id);
            let start = app.and_then(|a| Some(a.windows.get("main").or(a.windows.values().next())?.path.clone()).filter(|p| a.is_outside(p.split('?').next().unwrap_or(""))));
            to_cookie(&given, (until - super::now()) / 1000, start.as_deref().unwrap_or("/"))
        }
        ("POST", "out") => to_cookie("", 0, "/.cell/"),
        _ => say(s, 404, "There is no such page."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(lines: &str) -> Head {
        Head::read(&mut format!("GET / HTTP/1.1\r\n{}\r\n\r\n", lines.replace('\n', "\r\n")).as_bytes()).unwrap()
    }

    #[test]
    fn a_path_that_leads_elsewhere_isn_t_one() {
        for good in ["/", "/mcp", "/a/b.c?x=/../y", "/a%20b", "/a...", "/.well-known/x"] {
            assert_eq!(path_of(good), good.split('?').next(), "{good}");
        }
        for bad in ["", "mcp", "http://x/", "//x/y", "/a/../b", "/a/%2e%2E/b", "/a/.%2e/b", "/./a", "/a\\..\\b", "/a%2fb", "/a%5Cb", "/a\tb", "/a#b", "/é", "*"] {
            assert_eq!(path_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_pass_never_goes_on_to_the_app() {
        let cookie = cookie_of("a.b");
        for (lines, pass) in [
            ("Authorization: Bearer cell_1".to_owned(), Some(("cell_1", From::Program))),
            ("authorization: bearer  cell_1".to_owned(), Some(("cell_1", From::Program))),
            ("Cell-Pass: cell_2\nAuthorization: Bearer theirs".to_owned(), Some(("cell_2", From::Program))),
            ("Authorization: Bearer theirs".to_owned(), None),
            (format!("Cookie: a=b; {cookie}=cell_3; {COOKIE}other=cell_4; c=d"), Some(("cell_3", From::Browser))),
            (format!("Cookie: {COOKIE}other=cell_4"), None),
        ] {
            let mut head = head(&lines);
            assert_eq!(take_pass(&mut head, "a.b"), pass.map(|(p, by)| (p.to_owned(), by)), "{lines}");
            assert!(!["authorization", "cookie", "cell-pass"].iter().filter_map(|n| head.get(n)).any(|v| v.contains("cell_")), "{lines}");
            assert_eq!(head.get("authorization"), lines.contains("theirs").then_some("Bearer theirs"));
            assert!(head.get("cookie").is_none_or(|c| c == "a=b; c=d"));
        }
    }

    #[test]
    fn a_cookie_counts_for_the_app_s_own_page_only() {
        for (lines, yes) in [
            ("X: y", true),
            ("Origin: https://a.ts.net:8443\nSec-Fetch-Site: same-origin", true),
            ("Origin: https://a.ts.net\nSec-Fetch-Site: same-site", false),
            ("Origin: null", false),
            ("Sec-Fetch-Site: none\nSec-Fetch-Mode: navigate\nSec-Fetch-Dest: document", true),
            ("Sec-Fetch-Site: cross-site\nSec-Fetch-Mode: navigate\nSec-Fetch-Dest: document", true),
            ("Sec-Fetch-Site: cross-site\nSec-Fetch-Mode: navigate\nSec-Fetch-Dest: iframe", false),
            ("Sec-Fetch-Site: same-site\nSec-Fetch-Mode: no-cors\nSec-Fetch-Dest: image", false),
        ] {
            assert_eq!(is_own(&head(lines), "a.ts.net:8443"), yes, "{lines}");
        }
    }

    #[test]
    fn a_name_fits_in_a_header() {
        assert_eq!(ascii(r#"{"name":"Zoë 🙂"}"#), r#"{"name":"Zo\u00eb \ud83d\ude42"}"#);
    }
}

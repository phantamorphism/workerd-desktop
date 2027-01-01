//! What a terminal says while Cell waits for apps that are in the middle of something, and how it ends that.

use std::collections::HashSet;
use std::io::{IsTerminal, stderr};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use cell_host::{StopsFor, Waiting};
use serde_json::{Value, json};

use crate::client::Client;
use crate::{Answer, apps::plain};

const LOOK: Duration = Duration::from_millis(100);

/// The time of day on this computer's clock, from milliseconds since 1970.
fn hour(ms: i64) -> String {
    let seconds: libc::time_t = ms / 1000;
    // SAFETY: both structs live here, and localtime_r fills the second.
    let t = unsafe {
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&raw const seconds, &raw mut t);
        t
    };
    format!("{:02}:{:02}", t.tm_hour, t.tm_min)
}

/// What an app that's waited for does, in a line.
pub fn line(w: &Waiting) -> String {
    let what = match &w.work[..] {
        [] => "its containers finish what they're doing".to_owned(),
        all => all.iter().map(|one| plain(&one.what)).collect::<Vec<_>>().join(", "),
    };
    format!("{}: {what}. At {} it {} in any case.", plain(&w.name), hour(w.until), if w.stops_for == StopsFor::Restart { "starts again" } else { "stops" })
}

/// Says what Cell waits for, each thing once.
#[derive(Default)]
pub(crate) struct Teller(HashSet<String>);

impl Teller {
    pub fn tell(&mut self, all: &[Waiting], how: &str) {
        for w in all {
            if self.0.insert(line(w)) {
                if self.0.len() == 1 {
                    eprintln!("Waiting until this is done. {how}");
                }
                eprintln!("  {}", line(w));
            }
        }
    }
}

/// Does something that may have to wait, and says what for. `waiting` is what it waits for at the moment.
pub(crate) fn told<T>(waiting: impl Fn() -> Vec<Waiting> + Sync, how: &str, what: impl FnOnce() -> T) -> T {
    let over = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            let mut teller = Teller::default();
            while !over.load(Ordering::SeqCst) {
                teller.tell(&waiting(), how);
                thread::sleep(LOOK);
            }
        });
        let done = what();
        over.store(true, Ordering::SeqCst);
        done
    })
}

/// Whether Ctrl-C was pressed.
static PRESSED: AtomicBool = AtomicBool::new(false);
extern "C" fn pressed(_: libc::c_int) {
    PRESSED.store(true, Ordering::SeqCst);
}
/// One at a time has Ctrl-C.
static TURN: Mutex<()> = Mutex::new(());

/// Does something that may have to wait for an app, and says so here. With `now` it doesn't wait. Ctrl-C lets the
/// app go on, unless this command `listens` to that itself.
pub fn during<T>(core: &Client, now: bool, listens: bool, what: impl FnOnce() -> Answer<T>) -> Answer<T> {
    let _turn = TURN.lock();
    let over = AtomicBool::new(false);
    // SAFETY: the handler only sets a flag.
    let before = (!listens).then(|| unsafe { libc::signal(libc::SIGINT, pressed as extern "C" fn(libc::c_int) as libc::sighandler_t) });
    let done = thread::scope(|scope| {
        scope.spawn(|| {
            if !listens {
                // Some commands hold signals back everywhere. Here this one has to come through.
                // SAFETY: plain system calls on a set that lives here.
                unsafe {
                    let mut set = std::mem::zeroed();
                    libc::sigemptyset(&raw mut set);
                    libc::sigaddset(&raw mut set, libc::SIGINT);
                    libc::pthread_sigmask(libc::SIG_UNBLOCK, &raw const set, std::ptr::null_mut());
                }
            }
            let mut teller = Teller::default();
            let mut looks = 0u32;
            while !over.load(Ordering::SeqCst) {
                let interrupted = PRESSED.swap(false, Ordering::SeqCst);
                if interrupted || looks % 5 == 3 {
                    // A core from before an update doesn't know of this, and never waits.
                    let all: Vec<Waiting> = core.ask("waiting", json!({})).unwrap_or_default();
                    if interrupted && !all.iter().any(|w| w.keeps) {
                        std::process::exit(130);
                    }
                    if interrupted || (now && !all.is_empty()) {
                        let _ = core.ask::<Value>(if interrupted { "keep_running" } else { "stop_now" }, json!({}));
                    } else {
                        teller.tell(&all, if stderr().is_terminal() { "Ctrl-C lets it go on. The same command with --now doesn't wait." } else { "`cell stop --now` doesn't wait." });
                    }
                }
                looks += 1;
                thread::sleep(LOOK);
            }
        });
        let done = what();
        over.store(true, Ordering::SeqCst);
        done
    });
    if let Some(before) = before {
        // SAFETY: what was there before.
        unsafe { libc::signal(libc::SIGINT, before) };
    }
    done
}

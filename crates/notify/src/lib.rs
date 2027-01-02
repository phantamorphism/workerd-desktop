//! Notifications, through whatever shows them on this computer. Each says which app it's from, and someone who presses
//! one is heard of. It works without a window, so that an app can tell of something while Cell's window is closed.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as here;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
use mac as here;

/// A notification, as the system gets it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Notice {
    /// Names it. Another one with the same takes its place.
    pub key: String,
    /// What the app that it's from is called, and its picture.
    pub app: String,
    pub icon: Option<PathBuf>,
    pub title: String,
    pub body: String,
    /// Each with a name for it, and what it says.
    pub buttons: Vec<(String, String)>,
    pub silent: bool,
}

enum Ask {
    Show(Box<Notice>, Sender<Result<(), String>>),
    Remove(String),
}

/// Someone pressed the one with this key: a button of it, or the thing itself.
type Pressed = Arc<dyn Fn(String, Option<String>) + Send + Sync>;

/// How long showing one can take. The system may have to start something for it, and a Mac asks someone the first time.
const PATIENCE: Duration = Duration::from_secs(if cfg!(target_os = "macos") { 60 } else { 5 });

/// What shows them. Nothing runs for it before the first one.
pub struct Notifier {
    folder: PathBuf,
    pressed: Pressed,
    asks: OnceLock<Sender<Ask>>,
}

/// Call this early in `main`. In the process that shows notifications on a Mac it doesn't return.
pub fn init() {
    #[cfg(target_os = "macos")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new(mac::NOTIFIER)) {
        mac::notifier();
    }
}

impl Notifier {
    /// `folder` is where a Mac gets the small app that shows them.
    pub fn new(folder: PathBuf, pressed: impl Fn(String, Option<String>) + Send + Sync + 'static) -> Self {
        Self { folder, pressed: Arc::new(pressed), asks: OnceLock::new() }
    }

    fn asks(&self) -> &Sender<Ask> {
        self.asks.get_or_init(|| {
            let (to, from): (_, Receiver<Ask>) = mpsc::channel();
            let (folder, pressed) = (self.folder.clone(), self.pressed.clone());
            thread::spawn(move || here::work(&folder, &from, &pressed));
            to
        })
    }

    /// An error says why nobody here could see it.
    pub fn show(&self, notice: Notice) -> Result<(), String> {
        let (to, said) = mpsc::channel();
        let _ = self.asks().send(Ask::Show(Box::new(notice), to));
        said.recv_timeout(PATIENCE).unwrap_or_else(|_| Err((if cfg!(target_os = "macos") { "nobody has told macOS yet whether Cell may show notifications. It's in System Settings, under Notifications" } else { "what shows notifications here doesn't answer" }).into()))
    }

    /// Takes one away again, if it still shows.
    pub fn remove(&self, key: &str) {
        // Without the first one there's nothing to take away.
        if let Some(asks) = self.asks.get() {
            let _ = asks.send(Ask::Remove(key.to_owned()));
        }
    }
}

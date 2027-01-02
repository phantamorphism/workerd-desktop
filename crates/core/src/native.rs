//! What apps use of the desktop: notifications, file dialogs, menus and icons in the tray. Notifications go out from here,
//! so they show with no window open. Everything else needs the desktop window, which shows it.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, Weak};
use std::thread;

use cell_host::config::App;
use cell_host::native::{Ask, Menus, Native, Note};
use cell_host::{Host, Press};
use cell_notify::{Notice, Notifier};
use serde_json::json;

use crate::apps::Registry;
use crate::events::Events;
use crate::folders::Folders;
use crate::update::settle;
use crate::{Answer, Core};

/// What someone can switch off of an app, each by the name that the list of apps has it under.
pub const NOTIFICATIONS: &str = "notifications";
pub const TRAY: &str = "tray";

/// How many notifications in pages are remembered as such.
const REMEMBERED: usize = 200;

pub struct Desktop {
    registry: Arc<Registry>,
    folders: Arc<Folders>,
    events: Arc<Events>,
    notifier: Notifier,
    /// The one that runs the apps now.
    host: Mutex<Weak<Host>>,
    /// The notifications that showed in a page, since nothing else here could show them.
    in_pages: Mutex<VecDeque<String>>,
}

/// An app's id has no `/`.
fn key(app: &str, note: &str) -> String {
    format!("{app}/{note}")
}

/// Whether someone sits at a screen here that a window could open on.
fn has_display() -> bool {
    cfg!(target_os = "macos") || ["DISPLAY", "WAYLAND_DISPLAY"].iter().any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty()))
}

impl Desktop {
    pub fn new(data: &Path, registry: &Arc<Registry>, folders: &Arc<Folders>, events: &Arc<Events>) -> Arc<Self> {
        Arc::new_cyclic(|me: &Weak<Self>| {
            let me = me.clone();
            let pressed = move |key: String, button: Option<String>| {
                let Some((app, id)) = key.split_once('/') else { return };
                let host = me.upgrade().and_then(|d| d.host.lock().unwrap().upgrade());
                if let Some(Err(e)) = host.map(|h| h.press(app, Press::Notification { id: id.to_owned(), button, data: json!(null) })) {
                    eprintln!("{app}: {e}");
                }
            };
            Self {
                registry: registry.clone(),
                folders: folders.clone(),
                events: events.clone(),
                notifier: Notifier::new(data.join("notifications"), pressed),
                host: Mutex::default(),
                in_pages: Mutex::default(),
            }
        })
    }

    /// Shows what this host's apps ask for, and tells it what someone presses.
    pub fn serve(self: &Arc<Self>, host: &Arc<Host>) {
        *self.host.lock().unwrap() = Arc::downgrade(host);
        host.on_native(Shows(self.clone()));
    }

    fn is_off(&self, app: &str, what: &str) -> bool {
        self.registry.find(app).is_ok_and(|e| e.off.contains(what))
    }

    /// What the app goes by here.
    fn name(&self, app: &App) -> String {
        self.registry.find(&app.id).map_or_else(|_| app.name.clone(), |e| e.name)
    }

    /// Opens Cell's window on an app, since none is open.
    fn open_window(dir: &Path) -> bool {
        let Some(program) = std::env::current_exe().ok().map(|p| p.with_file_name("Cell")).filter(|p| p.exists() && has_display()) else { return false };
        let mut open = Command::new(&program);
        settle(&mut open, &program);
        match open.arg(dir).current_dir("/").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            Ok(mut child) => {
                thread::spawn(move || child.wait());
                true
            }
            Err(e) => {
                eprintln!("{}: {e}", program.display());
                false
            }
        }
    }
}

struct Shows(Arc<Desktop>);

impl Native for Shows {
    fn show(&self, app: &App, icon: Option<&Path>, note: &Note) -> Answer<()> {
        let it = &*self.0;
        if it.is_off(&app.id, NOTIFICATIONS) {
            return Err("they're off in the app's settings, under Reach".into());
        }
        let (key, name) = (key(&app.id, &note.id), it.name(app));
        let notice = Notice {
            key: key.clone(),
            app: name.clone(),
            icon: icon.map(Path::to_owned),
            title: note.title.clone(),
            body: note.body.clone(),
            buttons: note.buttons.iter().map(|b| (b.id.clone(), b.label.clone())).collect(),
            silent: note.silent,
        };
        let shown = it.notifier.show(notice);
        let mut pages = it.in_pages.lock().unwrap();
        pages.retain(|k| *k != key);
        let Err(why) = shown else { return Ok(()) };
        // No system shows them here, as in a container. Someone may have Cell open in a browser.
        if !it.events.tell_pages("notice", json!({ "app": app.id, "name": name, "id": note.id, "title": note.title, "body": note.body, "buttons": note.buttons, "window": note.window })) {
            return Err(why);
        }
        pages.push_back(key);
        if pages.len() > REMEMBERED {
            pages.pop_front();
        }
        Ok(())
    }

    fn remove(&self, app: &App, id: &str) {
        let key = key(&app.id, id);
        self.0.notifier.remove(&key);
        if self.0.in_pages.lock().unwrap().contains(&key) {
            self.0.events.tell_pages("notice-over", json!([app.id, id]));
        }
    }

    fn come(&self, app: &App, window: Option<&str>, note: &Note) {
        // The page where someone pressed it shows the app itself.
        if self.0.in_pages.lock().unwrap().contains(&key(&app.id, &note.id)) {
            return;
        }
        let Ok(entry) = self.0.registry.find(&app.id) else { return };
        if !Desktop::open_window(&entry.dir) {
            self.0.events.tell_pages("wanted", json!([app.id, window.unwrap_or("main")]));
        }
    }

    fn has_dialogs(&self) -> bool {
        self.0.events.has_window()
    }

    fn ask(&self, app: &App, ask: &Ask) -> Answer<Option<Vec<PathBuf>>> {
        let Some(said) = self.0.events.of_window("dialog", vec![json!(app.id), json!(self.0.name(app)), json!(ask)], None)? else { return Ok(None) };
        let picked: Vec<PathBuf> = serde_json::from_value(said).map_err(|e| e.to_string())?;
        match picked.iter().find_map(|file| self.0.folders.refuses_file(file)) {
            Some(why) => Err(why),
            None => Ok(Some(picked)),
        }
    }
}

impl Core {
    /// What the apps that run have in menus and in the tray, as far as someone lets them.
    pub(crate) fn menus(&self) -> Menus {
        let mut all = self.host().menus();
        all.retain(|id, shown| {
            if let Ok(entry) = self.registry.find(id) {
                shown.name.clone_from(&entry.name);
                shown.tray.take_if(|_| entry.off.contains(TRAY));
            }
            !shown.menu.is_empty() || shown.tray.is_some()
        });
        all
    }

    /// Lets an app show notifications or an icon in the tray, or not any more.
    pub(crate) fn allow(&self, id: &str, what: &str, on: bool) -> Answer<()> {
        if ![NOTIFICATIONS, TRAY].contains(&what) {
            return Err(format!("there is no switch for {what}"));
        }
        self.registry.edit(id, |e| {
            let _ = if on { e.off.remove(what) } else { e.off.insert(what.to_owned()) };
        })?;
        self.events.tell("apps", ());
        self.events.tell("menus", id);
        Ok(())
    }
}

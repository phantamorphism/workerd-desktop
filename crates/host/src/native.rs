//! What an app uses of the desktop: notifications, its own menus, and an icon in the menu bar or tray. An app says what it
//! wants, this keeps that and checks it, and a [`Native`] shows it, in whatever way there is where Cell runs. When someone
//! presses something, the worker that answers the app's windows hears of it, in `pressed()`.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::App;

/// One of the menus in the menu bar, or a menu in another one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Menu {
    /// A menu with the name of one that's there already, such as File or View, adds to that one.
    pub label: String,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged, expecting = "expected \"-\" for a line between two items, an item with an id and a label, or a menu with a label and items")]
pub enum Item {
    Line(Line),
    Choice(Choice),
    Menu(Menu),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum Line {
    #[serde(rename = "-")]
    Line,
}

/// Something in a menu that someone can choose.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Choice {
    /// What `pressed()` gets when someone chooses it.
    pub id: String,
    pub label: String,
    /// The keys that do the same, like `CmdOrCtrl+Shift+E`. They work while one of the app's windows is in front.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Gives it a tick, or the room for one. The app changes that itself when someone chooses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    /// Whether it can be chosen now.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub enabled: bool,
}

/// An icon in the menu bar of a Mac, or in the tray elsewhere, for as long as the app runs. Pressing it shows a menu. Cell
/// puts a way to open the app on top of that.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Tray {
    /// A PNG in the app's folder. Without one, it's the app's own icon. One that's only black and see-through takes the
    /// colour of a Mac's menu bar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// A few words or a number beside the icon, where the system has room for that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Item>,
}

fn yes() -> bool { true }
fn is_yes(b: &bool) -> bool { *b }

/// Enough for any menu that someone can find something in.
const ITEMS: usize = 300;
const DEPTH: usize = 4;

/// A name or a label in one line, with nothing in it that could hide or turn round what's beside it.
fn is_line(text: &str, most: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= most && !text.chars().any(|c| c.is_control() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

/// Keys that every system can have in a menu: one with at least Cmd, Ctrl or Alt, or a function key alone.
fn is_key(text: &str) -> bool {
    let mut parts: Vec<_> = text.split('+').collect();
    let Some(key) = parts.pop() else { return false };
    let function = key.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=24).contains(&n));
    let named = ["Enter", "Space", "Tab", "Backspace", "Delete", "Home", "End", "PageUp", "PageDown", "Up", "Down", "Left", "Right", "Escape"].contains(&key);
    let one = key.len() == 1 && key.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || ",-./;=[]\\`".contains(c));
    let known = parts.iter().all(|m| ["CmdOrCtrl", "Ctrl", "Alt", "Shift"].contains(m)) && parts.iter().collect::<HashSet<_>>().len() == parts.len();
    known && (function || ((named || one) && parts.iter().any(|m| *m != "Shift")))
}

type Wrong = (String, String);

/// What's wrong with some items, and where.
fn check_items(at: &str, items: &[Item], depth: usize, ids: &mut HashSet<String>) -> Result<(), Wrong> {
    for (i, item) in items.iter().enumerate() {
        let at = format!("{at}[{i}]");
        let no = |field: &str, why: &str| Err((format!("{at}{field}"), why.to_owned()));
        match item {
            Item::Line(_) => {}
            Item::Menu(_) if depth == DEPTH => return no("", "a menu in a menu in a menu is as deep as it goes"),
            Item::Menu(m) => check_menu(&at, m, depth, ids)?,
            Item::Choice(c) => {
                if !is_line(&c.label, 100) {
                    return no(".label", "give a label in one line, of 100 characters at most");
                }
                if !is_line(&c.id, 200) {
                    return no(".id", "give an id of 200 characters at most");
                }
                if !ids.insert(c.id.clone()) {
                    return no(".id", "another item has this id");
                }
                if c.key.as_ref().is_some_and(|k| !is_key(k)) {
                    return no(".key", "give keys like CmdOrCtrl+Shift+E, with CmdOrCtrl, Ctrl, Alt or Shift before a letter in capitals, a digit, a sign, or a key such as Enter or F5");
                }
            }
        }
        if ids.len() > ITEMS {
            return no("", "that's more than 300 items");
        }
    }
    Ok(())
}

fn check_menu(at: &str, m: &Menu, depth: usize, ids: &mut HashSet<String>) -> Result<(), Wrong> {
    if !is_line(&m.label, 100) {
        return Err((format!("{at}.label"), "give a label in one line, of 100 characters at most".into()));
    }
    check_items(&format!("{at}.items"), &m.items, depth + 1, ids)
}

/// What's wrong with an app's menus, and where.
pub(crate) fn check_menus(menus: &[Menu]) -> Result<(), Wrong> {
    let mut ids = HashSet::new();
    menus.iter().enumerate().try_for_each(|(i, m)| check_menu(&format!("menu[{i}]"), m, 0, &mut ids))
}

pub(crate) fn check_tray(t: &Tray) -> Result<(), Wrong> {
    if t.icon.as_ref().is_some_and(|i| !i.to_ascii_lowercase().ends_with(".png") || !Path::new(i).components().all(|c| matches!(c, std::path::Component::Normal(_)))) {
        return Err(("tray.icon".into(), "name a PNG in the app's folder, like tray.png".into()));
    }
    if t.title.as_ref().is_some_and(|t| !t.is_empty() && !is_line(t, 40)) {
        return Err(("tray.title".into(), "give a few words in one line, of 40 characters at most".into()));
    }
    check_items("tray.items", &t.items, 1, &mut HashSet::new())
}

fn find<'a>(items: &'a [Item], id: &str) -> Option<&'a Choice> {
    items.iter().find_map(|item| match item {
        Item::Choice(c) => (c.id == id).then_some(c),
        Item::Menu(m) => find(&m.items, id),
        Item::Line(_) => None,
    })
}

/// A notification, as an app asks for it. All of it is small enough to go to a phone in one message, and whoever shows it
/// knows from it alone what to open when it's pressed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Note {
    /// Names it. Another one of this app with the same takes its place.
    #[serde(default)]
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<Button>,
    /// The window to open when someone presses it, as in a windows binding, and where in the app that one starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// What `pressed()` gets with it.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub data: Value,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub silent: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Button {
    pub id: String,
    pub label: String,
}

impl Note {
    fn check(&self) -> Result<(), String> {
        if !is_line(&self.title, 200) {
            return Err("give a notification a title in one line, of 200 characters at most".into());
        }
        if self.body.chars().count() > 1000 {
            return Err("a notification's body has 1000 characters at most".into());
        }
        if self.id.len() > 200 || self.id.chars().any(char::is_control) {
            return Err("a notification's id has 200 characters at most".into());
        }
        if self.buttons.len() > 3 || self.buttons.iter().any(|b| !is_line(&b.label, 40) || !is_line(&b.id, 100)) {
            return Err("a notification has 3 buttons at most, each with an id and a label of 40 characters at most".into());
        }
        if self.window.as_ref().is_some_and(|w| !crate::config::is_name(w) || w.len() > 100) {
            return Err("use letters, digits, - and _ in a window's name".into());
        }
        if self.path.as_ref().is_some_and(|p| !crate::config::is_path(p) || p.len() > 1000) {
            return Err("a window's path starts with one /".into());
        }
        if self.data.to_string().len() > 2000 {
            return Err("a notification's data has 2000 bytes at most. Keep the rest in the app, and put its id here".into());
        }
        Ok(())
    }
}

/// What a file dialog asks for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Ask {
    /// Whether it's to save a file, and not to open one.
    #[serde(default)]
    pub save: bool,
    #[serde(default)]
    pub title: Option<String>,
    /// The name that a file to save starts out with.
    #[serde(default)]
    pub name: Option<String>,
    /// What can be opened, or the kinds to save as. Anything if there are none.
    #[serde(default)]
    pub types: Vec<Type>,
    /// Whether someone can open several.
    #[serde(default)]
    pub multiple: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Type {
    /// What people see, like Pictures.
    pub name: String,
    /// Without a dot, like png.
    pub extensions: Vec<String>,
}

impl Ask {
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.title.as_ref().is_some_and(|t| !is_line(t, 100)) {
            return Err("give a dialog a title in one line, of 100 characters at most".into());
        }
        if self.name.as_ref().is_some_and(|n| !is_line(n, 200) || n.contains(['/', '\\', ':']) || n.starts_with('.')) {
            return Err("give a file's name, like Notes.md, and not a path".into());
        }
        let extension = |e: &String| (1..=20).contains(&e.len()) && !e.starts_with('.') && e.chars().all(|c| c.is_ascii_alphanumeric() || ".+-_".contains(c));
        if self.types.len() > 20 || self.types.iter().any(|t| !is_line(&t.name, 100) || t.extensions.is_empty() || !t.extensions.iter().all(extension)) {
            return Err("give each type a name and its extensions without a dot, like { name: \"Pictures\", extensions: [\"png\", \"jpg\"] }".into());
        }
        Ok(())
    }
}

/// A file that someone picked, for as long as the app runs.
#[derive(Debug, Clone)]
pub(crate) struct Picked {
    pub folder: PathBuf,
    pub name: String,
    pub write: bool,
}

/// A call on a notifications, a menus or a dialogs binding.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Call {
    Show { note: Note },
    Remove { id: String },
    SetMenu { menu: Option<Vec<Menu>> },
    SetTray { tray: Option<Tray> },
    /// Whether a dialog can show here now.
    Available {},
    Ask(Ask),
}

/// What someone pressed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "camelCase", deny_unknown_fields)]
pub enum Press {
    Notification {
        id: String,
        /// Without one, it was the notification itself.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        button: Option<String>,
        /// What the app put in it. Whoever passes on a press leaves this out.
        #[serde(default, skip_serializing_if = "Value::is_null")]
        data: Value,
    },
    Menu {
        id: String,
        /// The app's window that was in front.
        #[serde(default)]
        window: Option<String>,
    },
    Tray { id: String },
}

/// The menus of an app that runs, for whoever shows them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    /// What the app is called.
    pub name: String,
    pub menu: Vec<Menu>,
    pub tray: Option<ShownTray>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShownTray {
    /// The picture's file. Without one, whoever shows it has one of its own.
    pub icon: Option<PathBuf>,
    pub title: Option<String>,
    pub items: Vec<Item>,
    /// Whether the app has a window to open.
    pub opens: bool,
}

/// What shows notifications and dialogs where Cell runs.
pub trait Native: Send + Sync + 'static {
    /// Shows one. An error says why nobody could see it. `icon` is the app's. The first time, this can wait until someone
    /// has told their system that it may.
    fn show(&self, app: &App, icon: Option<&Path>, note: &Note) -> Result<(), String>;
    fn remove(&self, app: &App, id: &str);
    /// Someone pressed this notification, and there's no window that could open for it here.
    fn come(&self, app: &App, window: Option<&str>, note: &Note);
    fn has_dialogs(&self) -> bool;
    /// Shows a file dialog, and waits for what someone picks. Nothing where there are no dialogs.
    fn ask(&self, app: &App, ask: &Ask) -> Result<Option<Vec<PathBuf>>, String>;
}

/// How many notifications an app can have out, and send in a minute. One in a loop can't bury the screen.
const OUT: usize = 50;
const A_MINUTE: usize = 20;

/// What the apps that run asked for since they started.
#[derive(Default)]
pub(crate) struct Desk(Mutex<HashMap<String, Asked>>);

#[derive(Default)]
struct Asked {
    notes: VecDeque<Note>,
    sent: VecDeque<Instant>,
    /// What took the place of the menu and the tray in app.json.
    menu: Option<Vec<Menu>>,
    tray: Option<Option<Tray>>,
    /// Whether one of its dialogs shows.
    asking: bool,
    /// What someone picked, by the names that the app knows it by.
    files: HashMap<String, Picked>,
}

/// Goes when the dialog does.
pub(crate) struct Asking<'a>(&'a Desk, String);

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        if let Some(asked) = self.0.0.lock().unwrap().get_mut(&self.1) {
            asked.asking = false;
        }
    }
}

impl Desk {
    /// An app stopped. Its next start begins with what app.json says.
    pub fn leave(&self, id: &str) -> Vec<String> {
        self.0.lock().unwrap().remove(id).map(|a| a.notes.into_iter().map(|n| n.id).collect()).unwrap_or_default()
    }

    /// Notes a notification, so that a press of it can be understood.
    pub fn note(&self, app: &str, note: &Note) -> Result<(), String> {
        note.check()?;
        let mut all = self.0.lock().unwrap();
        let asked = all.entry(app.to_owned()).or_default();
        asked.sent.retain(|at| at.elapsed() < Duration::from_secs(60));
        if asked.sent.len() >= A_MINUTE {
            return Err(format!("an app can show {A_MINUTE} notifications in a minute"));
        }
        asked.sent.push_back(Instant::now());
        asked.notes.retain(|n| n.id != note.id);
        asked.notes.push_back(note.clone());
        if asked.notes.len() > OUT {
            asked.notes.pop_front();
        }
        Ok(())
    }

    /// The one with this id, which is then over.
    pub fn take(&self, app: &str, id: &str) -> Option<Note> {
        let mut all = self.0.lock().unwrap();
        let notes = &mut all.get_mut(app)?.notes;
        let at = notes.iter().position(|n| n.id == id)?;
        notes.remove(at)
    }

    /// The same for one that someone pressed, with a button that it has.
    pub fn pressed(&self, app: &str, id: &str, button: Option<&str>) -> Result<Note, String> {
        let mut all = self.0.lock().unwrap();
        let notes = all.get_mut(app).map(|a| &mut a.notes);
        let (notes, at) = notes.and_then(|notes| { let at = notes.iter().position(|n| n.id == id)?; Some((notes, at)) }).ok_or("that notification is over")?;
        if button.is_some_and(|b| !notes[at].buttons.iter().any(|known| known.id == b)) {
            return Err("the notification has no such button".into());
        }
        notes.remove(at).ok_or_else(|| "that notification is over".into())
    }

    /// Notes that a dialog shows. There's one at a time.
    pub fn ask(&self, app: &str) -> Result<Asking<'_>, String> {
        let mut all = self.0.lock().unwrap();
        if std::mem::replace(&mut all.entry(app.to_owned()).or_default().asking, true) {
            return Err("this app shows a dialog already".into());
        }
        Ok(Asking(self, app.to_owned()))
    }

    /// Lets an app have a file that someone picked, and gives back what it gets to know: an id and the file's own name,
    /// and not where it is.
    pub fn pick(&self, app: &str, path: &Path, write: bool) -> Result<Value, String> {
        let why = |e: std::io::Error| format!("{}: {e}", path.file_name().unwrap_or_default().to_string_lossy());
        // What a link leads to is what someone picked. One that comes there later isn't followed.
        let real = match path.canonicalize() {
            Ok(real) => real,
            Err(e) if write && e.kind() == std::io::ErrorKind::NotFound => path.parent().unwrap_or(path).canonicalize().map_err(why)?.join(path.file_name().unwrap_or_default()),
            Err(e) => return Err(why(e)),
        };
        let (Some(folder), Some(name)) = (real.parent(), real.file_name().and_then(|n| n.to_str())) else { return Err("that isn't a file that an app can have".into()) };
        let (id, name) = (crate::random_hex()?[..32].to_owned(), name.to_owned());
        let said = serde_json::json!({ "id": id, "name": name });
        let mut all = self.0.lock().unwrap();
        // It can have stopped while the dialog showed.
        let asked = all.get_mut(app).ok_or("the app stopped")?;
        asked.files.insert(id, Picked { folder: folder.to_owned(), name, write });
        Ok(said)
    }

    pub fn file(&self, app: &str, id: &str) -> Option<Picked> {
        self.0.lock().unwrap().get(app)?.files.get(id).cloned()
    }

    pub fn set_menu(&self, app: &App, menu: Option<Vec<Menu>>) -> Result<(), String> {
        if let Some(menu) = &menu {
            check_menus(menu).map_err(|(at, why)| format!("{at}: {why}"))?;
        }
        self.0.lock().unwrap().entry(app.id.clone()).or_default().menu = menu;
        Ok(())
    }

    pub fn set_tray(&self, app: &App, tray: Option<Tray>) -> Result<(), String> {
        if app.tray.is_none() {
            return Err("this app has no \"tray\" in its app.json. Whoever adds the app sees from that that it has one".into());
        }
        if let Some(tray) = &tray {
            check_tray(tray).map_err(|(at, why)| format!("{at}: {why}"))?;
        }
        self.0.lock().unwrap().entry(app.id.clone()).or_default().tray = Some(tray);
        Ok(())
    }

    /// What an app in `dir` has now, or nothing if that's nothing.
    pub fn shown(&self, app: &App, dir: &Path) -> Option<Shown> {
        let all = self.0.lock().unwrap();
        let asked = all.get(&app.id);
        let menu = asked.and_then(|a| a.menu.clone()).unwrap_or_else(|| app.menu.clone());
        let tray = asked.and_then(|a| a.tray.clone()).unwrap_or_else(|| app.tray.clone());
        let tray = tray.map(|t| ShownTray { icon: t.icon.as_ref().or(app.icon.as_ref()).and_then(|i| within(dir, i)), title: t.title.filter(|t| !t.is_empty()), items: t.items, opens: app.windows.values().any(|w| w.open) });
        (!menu.is_empty() || tray.is_some()).then(|| Shown { name: app.name.clone(), menu, tray })
    }
}

/// A file in the app's folder. A link may not lead out of it.
pub(crate) fn within(dir: &Path, file: &str) -> Option<PathBuf> {
    let at = dir.join(file).canonicalize().ok()?;
    (at.is_file() && at.starts_with(dir.canonicalize().ok()?)).then_some(at)
}

impl Shown {
    /// Whether someone can choose this now. A menu may have changed since it was drawn.
    pub(crate) fn has(&self, press: &Press) -> bool {
        match press {
            Press::Menu { id, .. } => self.menu.iter().any(|m| find(&m.items, id).is_some_and(|c| c.enabled)),
            Press::Tray { id } => self.tray.as_ref().is_some_and(|t| find(&t.items, id).is_some_and(|c| c.enabled)),
            Press::Notification { .. } => false,
        }
    }
}

/// Those that show something, by their ids.
pub type Menus = BTreeMap<String, Shown>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_ones_that_every_system_has() {
        for good in ["CmdOrCtrl+E", "CmdOrCtrl+Shift+E", "Ctrl+Alt+9", "Alt+Enter", "F5", "Shift+F5", "CmdOrCtrl+,", "CmdOrCtrl+="] {
            assert!(is_key(good), "{good}");
        }
        for bad in ["", "E", "Shift+E", "CmdOrCtrl", "CmdOrCtrl+", "cmdorctrl+E", "Cmd+E", "CmdOrCtrl+e", "CmdOrCtrl+CmdOrCtrl+E", "F0", "F25", "CmdOrCtrl+É", "CmdOrCtrl+E+F"] {
            assert!(!is_key(bad), "{bad}");
        }
    }

    #[test]
    fn a_menu_says_where_it_s_wrong() {
        let menus = |text: &str| check_menus(&serde_json::from_str::<Vec<Menu>>(text).unwrap()).map_err(|(at, _)| at);
        assert_eq!(menus(r#"[{"label":"File","items":[{"id":"a","label":"A"},"-",{"label":"More","items":[{"id":"b","label":"B","checked":true}]}]}]"#), Ok(()));
        assert_eq!(menus(r#"[{"label":"File","items":["-",{"id":"a","label":"A"},{"label":"More","items":[{"id":"a","label":"B"}]}]}]"#), Err("menu[0].items[2].items[0].id".into()));
        assert_eq!(menus(r#"[{"label":"File","items":[{"id":"a","label":"A\u202eB"}]}]"#), Err("menu[0].items[0].label".into()));
        assert_eq!(menus(r#"[{"label":"File","items":[{"id":"a","label":"A","key":"E"}]}]"#), Err("menu[0].items[0].key".into()));
        assert!(serde_json::from_str::<Vec<Menu>>(r#"[{"label":"File","items":[{"id":"a","label":"A","keys":"F5"}]}]"#).unwrap_err().to_string().contains("expected \"-\""));
        let deep = (0..6).fold(r#"{"id":"a","label":"A"}"#.to_owned(), |inner, _| format!(r#"{{"label":"M","items":[{inner}]}}"#));
        assert!(menus(&format!("[{deep}]")).is_err());
        let many: Vec<_> = (0..=ITEMS).map(|n| format!(r#"{{"id":"{n}","label":"x"}}"#)).collect();
        assert!(menus(&format!(r#"[{{"label":"M","items":[{}]}}]"#, many.join(","))).is_err());
    }

    #[test]
    fn a_notification_is_small_and_an_app_in_a_loop_is_held_back() {
        let note = |text: &str| serde_json::from_str::<Note>(text).unwrap();
        assert_eq!(note(r#"{"title":"T","path":"/notes/7","data":{"n":1}}"#).check(), Ok(()));
        for bad in [r#"{"title":""}"#, r#"{"title":"a\nb"}"#, r#"{"title":"T","path":"//x.com"}"#, r#"{"title":"T","window":"a/b"}"#, r#"{"title":"T","buttons":[{"id":"a","label":""}]}"#] {
            assert!(note(bad).check().is_err(), "{bad}");
        }
        assert!(note(&format!(r#"{{"title":"T","data":"{}"}}"#, "x".repeat(2100))).check().is_err());
        let desk = Desk::default();
        for n in 0..A_MINUTE {
            desk.note("a", &note(&format!(r#"{{"id":"{n}","title":"T"}}"#))).unwrap();
        }
        assert!(desk.note("a", &note(r#"{"id":"x","title":"T"}"#)).is_err() && desk.note("b", &note(r#"{"id":"x","title":"T"}"#)).is_ok());
        assert!(desk.take("a", "3").is_some() && desk.take("a", "3").is_none() && desk.take("b", "4").is_none());
        assert_eq!((desk.leave("a").len(), desk.take("a", "5")), (A_MINUTE - 1, None));
    }
}

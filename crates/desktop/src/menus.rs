//! The apps' own menus, and their icons in the menu bar or tray. A Mac has one menu bar, which has the menus of the app
//! that's in front. Elsewhere each window has its own.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread;

use cell_host::Press;
use cell_host::native::{Choice, Item, Menus, ShownTray};
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, MenuItemKind, PredefinedMenuItem, Submenu};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{AppHandle, Wry};

use crate::{Windows, text};

/// What happens with a press.
pub trait Presses: Send + Sync + 'static {
    /// Someone chose something of an app's.
    fn press(&self, id: &str, press: Press);
    /// Someone wants to see an app.
    fn open(&self, id: &str);
    /// For a program that is this one app: someone wants it to end. Without that, there's nothing to choose for it.
    fn quits(&self) -> bool {
        false
    }
    fn quit(&self) {}
}

#[derive(Default)]
struct Shown {
    menus: Menus,
    /// The app whose menus each window has now, and those, by the window's label. A Mac has one place for them.
    bars: BTreeMap<String, String>,
    trays: BTreeMap<String, (String, TrayIcon)>,
}

/// Shows the menus and icons, as they are now.
pub struct Bar {
    handle: AppHandle,
    windows: Arc<Windows>,
    presses: Box<dyn Presses>,
    shown: Mutex<Shown>,
    /// How many icons there were.
    icons: AtomicU64,
}

/// An app's id has no `/`, and what's behind the second one is the item's own.
fn split(id: &str) -> Option<(&str, &str, &str)> {
    let mut parts = id.splitn(3, '/');
    Some((parts.next()?, parts.next()?, parts.next().unwrap_or("")))
}

/// Whether the library that shows icons in the tray is here. Asking Tauri for one without it would end this program.
fn has_tray() -> bool {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: the library has no more to it than any other that gets loaded, and it stays.
        [c"libayatana-appindicator3.so.1", c"libappindicator3.so.1", c"libayatana-appindicator3.so", c"libappindicator3.so"].iter().any(|name| unsafe { !libc::dlopen(name.as_ptr(), libc::RTLD_LAZY).is_null() })
    }
    #[cfg(not(target_os = "linux"))]
    true
}

/// Whether a picture is a shape in black. The menu bar gives that its own colour.
fn is_shape(picture: &Image) -> bool {
    picture.rgba().chunks(4).all(|p| p[3] == 0 || p[..3].iter().all(|c| *c < 16)) && picture.rgba().chunks(4).any(|p| p[3] == 0)
}

fn add(handle: &AppHandle, to: &Submenu<Wry>, prefix: &str, items: &[Item]) -> tauri::Result<()> {
    items.iter().try_for_each(|item| to.append(&*make(handle, prefix, item)?))
}

fn make(handle: &AppHandle, prefix: &str, item: &Item) -> tauri::Result<Box<dyn IsMenuItem<Wry>>> {
    Ok(match item {
        Item::Line(_) => Box::new(PredefinedMenuItem::separator(handle)?),
        Item::Menu(m) => {
            let menu = Submenu::new(handle, &m.label, true)?;
            add(handle, &menu, prefix, &m.items)?;
            Box::new(menu)
        }
        Item::Choice(Choice { id, label, key, checked, enabled }) => {
            let id = format!("{prefix}/{id}");
            // The keys belong to a window's menus. An icon's work from anywhere, and with other programs in front.
            let key = key.as_ref().filter(|_| prefix.starts_with("m/"));
            match checked {
                Some(checked) => Box::new(CheckMenuItem::with_id(handle, id, label, *enabled, *checked, key)?),
                None => Box::new(MenuItem::with_id(handle, id, label, *enabled, key)?),
            }
        }
    })
}

/// What every window has, and an app's menus with it. One that the app calls the same as one that's there adds to that.
fn menu_of(handle: &AppHandle, id: &str, menus: &[cell_host::native::Menu]) -> tauri::Result<Menu<Wry>> {
    let (all, prefix) = (if cfg!(target_os = "macos") { Menu::default(handle)? } else { Menu::new(handle)? }, format!("m/{id}"));
    for m in menus {
        let there = all.items()?;
        let named = |name: &str| there.iter().position(|one| one.as_submenu().and_then(|s| s.text().ok()).is_some_and(|t| t == name));
        // The first one is the program's own.
        let same = named(&m.label).filter(|at| *at > 0 || !cfg!(target_os = "macos")).and_then(|at| there[at].as_submenu().cloned());
        let Some(same) = same else {
            let menu = Submenu::new(handle, &m.label, true)?;
            add(handle, &menu, &prefix, &m.items)?;
            match named("Window") {
                Some(at) => all.insert(&menu, at)?,
                None => all.append(&menu)?,
            }
            continue;
        };
        let here = same.items()?;
        // Close is the last thing in a File menu.
        let close = m.label == "File" && !here.is_empty();
        if !here.is_empty() && !close {
            same.append(&PredefinedMenuItem::separator(handle)?)?;
        }
        add(handle, &same, &prefix, &m.items)?;
        if close {
            same.append(&PredefinedMenuItem::separator(handle)?)?;
            for one in here {
                let one: &dyn IsMenuItem<Wry> = match &one {
                    MenuItemKind::MenuItem(i) => i,
                    MenuItemKind::Submenu(i) => i,
                    MenuItemKind::Predefined(i) => i,
                    MenuItemKind::Check(i) => i,
                    MenuItemKind::Icon(i) => i,
                };
                same.remove(one)?;
                same.append(one)?;
            }
        }
    }
    Ok(all)
}

impl Bar {
    pub fn new(handle: &AppHandle, windows: &Arc<Windows>, presses: impl Presses) -> Arc<Self> {
        let bar = Arc::new(Self { handle: handle.clone(), windows: windows.clone(), presses: Box::new(presses), shown: Mutex::default(), icons: AtomicU64::new(0) });
        let weak = Arc::downgrade(&bar);
        handle.on_menu_event(move |_, event| {
            let Some(bar) = weak.upgrade() else { return };
            let id = event.id().as_ref().to_owned();
            // What comes of it may ask the main thread for something, and that's this one.
            thread::spawn(move || bar.chosen(&id));
        });
        let weak: Weak<Self> = Arc::downgrade(&bar);
        windows.on_front(move || {
            let Some(bar) = weak.upgrade() else { return };
            let _ = bar.handle.clone().run_on_main_thread(move || bar.draw_bars());
        });
        bar
    }

    fn chosen(self: &Arc<Self>, id: &str) {
        let Some((kind, app, item)) = split(id) else { return };
        match kind {
            "m" => self.presses.press(app, Press::Menu { id: item.to_owned(), window: self.windows.front_of(app) }),
            "t" => self.presses.press(app, Press::Tray { id: item.to_owned() }),
            "o" => self.presses.open(app),
            "q" => self.presses.quit(),
            _ => return,
        }
        // The system has changed the tick by now, and that's for the app to do.
        let bar = self.clone();
        let app = app.to_owned();
        let _ = self.handle.run_on_main_thread(move || {
            {
                let mut shown = bar.shown.lock().unwrap();
                shown.bars.retain(|_, has| !has.contains("\"checked\""));
                if let Some((has, _)) = shown.trays.get_mut(&app).filter(|(has, _)| has.contains("\"checked\"")) {
                    has.clear();
                }
            }
            bar.draw_bars();
            bar.draw_trays();
        });
    }

    /// Shows these from now on.
    pub fn show(self: &Arc<Self>, menus: Menus) {
        self.shown.lock().unwrap().menus = menus;
        let bar = self.clone();
        let _ = self.handle.run_on_main_thread(move || {
            bar.draw_bars();
            bar.draw_trays();
        });
    }

    /// Whether an icon shows, so that there's a way back to a program with no window.
    pub fn has_icon(&self) -> bool {
        !self.shown.lock().unwrap().trays.is_empty()
    }

    /// On the main thread, like everything that changes a menu.
    fn draw_bars(&self) {
        for (window, app) in self.windows.bars() {
            let (menus, wants) = {
                let shown = self.shown.lock().unwrap();
                let menus = app.as_ref().and_then(|id| shown.menus.get(id)).map(|s| s.menu.clone()).unwrap_or_default();
                let wants = if menus.is_empty() { String::new() } else { serde_json::to_string(&(&app, &menus)).unwrap_or_default() };
                if shown.bars.get(&window).map_or("", String::as_str) == wants {
                    continue;
                }
                (menus, wants)
            };
            let done = menu_of(&self.handle, app.as_deref().unwrap_or(""), &menus).and_then(|menu| {
                if cfg!(target_os = "macos") {
                    return self.handle.set_menu(menu).map(drop);
                }
                let Some(window) = tauri::Manager::get_window(&self.handle, &window) else { return Ok(()) };
                if menus.is_empty() { window.remove_menu() } else { window.set_menu(menu) }.map(drop)
            });
            if let Err(e) = done {
                eprintln!("{}: its menus don't show: {e}", app.unwrap_or_default());
            }
            self.shown.lock().unwrap().bars.insert(window, wants);
        }
        let open: Vec<_> = self.windows.bars().into_iter().map(|(window, _)| window).collect();
        // With another program in front there's nothing to say about a Mac's menu bar.
        if !open.is_empty() {
            self.shown.lock().unwrap().bars.retain(|window, _| open.contains(window));
        }
    }

    fn draw_trays(&self) {
        let (wanted, old) = {
            let mut shown = self.shown.lock().unwrap();
            let wanted: Vec<_> = shown.menus.iter().filter_map(|(id, s)| Some((id.clone(), s.name.clone(), s.tray.clone()?))).collect();
            let old: Vec<_> = shown.trays.keys().filter(|id| !wanted.iter().any(|(w, ..)| w == *id)).cloned().collect();
            (wanted, old.iter().filter_map(|id| shown.trays.remove(id)).collect::<Vec<_>>())
        };
        for (_, tray) in old {
            self.handle.remove_tray_by_id(tray.id());
        }
        for (id, name, tray) in wanted {
            let wants = serde_json::to_string(&(&name, &tray)).unwrap_or_default();
            let now = self.shown.lock().unwrap().trays.get(&id).cloned();
            if now.as_ref().is_some_and(|(has, _)| *has == wants) {
                continue;
            }
            match self.draw_tray(&id, &name, &tray, now.map(|(_, icon)| icon)) {
                Ok(icon) => drop(self.shown.lock().unwrap().trays.insert(id, (wants, icon))),
                Err(e) => eprintln!("{id}: its icon doesn't show: {e}"),
            }
        }
    }

    fn draw_tray(&self, id: &str, name: &str, tray: &ShownTray, now: Option<TrayIcon>) -> Result<TrayIcon, String> {
        let handle = &self.handle;
        let menu = Menu::new(handle).map_err(text)?;
        let line = || PredefinedMenuItem::separator(handle).and_then(|l| menu.append(&l)).map_err(text);
        if tray.opens {
            menu.append(&MenuItem::with_id(handle, format!("o/{id}"), format!("Open {name}"), true, None::<&str>).map_err(text)?).map_err(text)?;
        }
        if tray.opens && !tray.items.is_empty() {
            line()?;
        }
        for item in &tray.items {
            menu.append(&*make(handle, &format!("t/{id}"), item).map_err(text)?).map_err(text)?;
        }
        if self.presses.quits() {
            line()?;
            menu.append(&MenuItem::with_id(handle, format!("q/{id}"), format!("Quit {name}"), true, None::<&str>).map_err(text)?).map_err(text)?;
        }
        let picture = tray.icon.as_deref().and_then(|file: &Path| Image::from_path(file).inspect_err(|e| eprintln!("{id}: {}: {e}", file.display())).ok());
        let picture = picture.or_else(|| handle.default_window_icon().cloned().map(Image::to_owned)).ok_or("there is no picture for it")?;
        let shape = is_shape(&picture);
        if let Some(icon) = now {
            if shape { icon.set_icon_templated(Some(picture)) } else { icon.set_icon(Some(picture)) }.map_err(text)?;
            icon.set_menu(Some(menu)).map_err(text)?;
            icon.set_title(tray.title.as_deref().or(Some(""))).map_err(text)?;
            let _ = icon.set_tooltip(Some(name));
            return Ok(icon);
        }
        if !has_tray() {
            return Err("libayatana-appindicator3 isn't here, which shows icons in a tray".into());
        }
        // It names a file on Linux. An icon that's gone keeps its name there, so a new one gets another.
        let new = TrayIconBuilder::with_id(format!("cell-{id}-{}", self.icons.fetch_add(1, Ordering::Relaxed)));
        let mut new = if shape { new.icon_templated(picture) } else { new.icon(picture) }.tooltip(name).menu(&menu).show_menu_on_left_click(true);
        if let Some(title) = &tray.title {
            new = new.title(title);
        }
        new.build(handle).map_err(text)
    }
}

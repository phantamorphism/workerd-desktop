//! App windows: the system webview on an app that a [`Host`] runs.
//!
//! Each one is a webview that sits in a window of its own, or inside the window of a program that
//! hosts many apps, its [`Home`]. It can move between the two while it's open, and its page goes on
//! as it was.

mod files;
mod menus;
mod microphone;
#[cfg(target_os = "macos")]
pub mod quit;

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak, mpsc};
use std::time::{Duration, Instant};

use cell_host::config::{App, Window, is_name, is_path};
pub use cell_host::Place;
use cell_host::sites::Site;
use cell_host::{Host, WindowCall};
pub use menus::{Bar, Presses};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::utils::assets::{AssetKey, AssetsIter, CspHash};
use tauri::utils::config::BackgroundThrottlingPolicy;
use tauri::webview::{NewWindowResponse, PageLoadEvent, PlatformWebview, WebviewBuilder};
use tauri::window::WindowBuilder;
use tauri::{AppHandle, Assets, LogicalPosition, LogicalSize, Manager, Rect, Runtime, Webview, WebviewUrl, WindowEvent, Wry};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogResult};

/// The pages of a program's own: lists of files that it holds, by the names that its pages ask for.
pub struct Page(pub &'static [&'static [(&'static str, &'static [u8])]]);

impl<R: Runtime> Assets<R> for Page {
    fn get(&self, key: &AssetKey) -> Option<Cow<'_, [u8]>> {
        let name = key.as_ref().trim_start_matches('/');
        self.0.iter().copied().flatten().find(|(n, _)| *n == name).map(|(_, bytes)| Cow::Borrowed(*bytes))
    }
    fn iter(&self) -> Box<AssetsIter<'_>> {
        Box::new(self.0.iter().copied().flatten().map(|(name, bytes)| (Cow::Borrowed(*name), Cow::Borrowed(*bytes))))
    }
    /// The pages have no scripts or styles between their lines.
    fn csp_hashes(&self, _: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        Box::new(std::iter::empty())
    }
}

/// Enough for any app, and few enough that one in a loop can't bury the screen.
const MOST_WINDOWS: usize = 32;

/// A window's label. An app's id has no `/` or `:`, so the label says whose window it is.
fn label(id: &str, name: &str) -> String {
    format!("{}/{name}", id.replace('.', ":"))
}

/// What windows need to know of the apps that run, wherever those do.
pub trait Apps: Send + Sync + 'static {
    /// The address that lets a window in at `path`.
    fn window_url(&self, id: &str, path: &str) -> Result<String, String>;
    /// The app's own folder of data.
    fn state_dir(&self, id: &str) -> Result<PathBuf, String>;
    /// Whether someone let the app use the microphone. Nothing when nobody said so yet.
    fn microphone(&self, _id: &str) -> Result<Option<bool>, String> {
        Ok(None)
    }
    /// Keeps what someone said. By itself an app asks again when it runs again.
    fn set_microphone(&self, _id: &str, _yes: bool) -> Result<(), String> {
        Ok(())
    }
}

impl Apps for Weak<Host> {
    fn window_url(&self, id: &str, path: &str) -> Result<String, String> {
        self.upgrade().ok_or("the host is closing")?.window_url(id, path)
    }
    fn state_dir(&self, id: &str) -> Result<PathBuf, String> {
        Ok(self.upgrade().ok_or("the host is closing")?.state_dir(id))
    }
}

/// Where data goes, unless the environment says otherwise.
pub fn data_dir(app: &AppHandle, name: &str) -> tauri::Result<PathBuf> {
    match std::env::var_os("CELL_DATA") {
        Some(dir) => Ok(dir.into()),
        None => Ok(app.path().data_dir()?.join(name)),
    }
}

/// A program that shows apps inside its own window. Its calls come on any thread.
pub trait Home: Send + Sync + 'static {
    /// The label of the window that apps show in.
    fn window(&self) -> &str;
    /// Where a window that opens with its app goes.
    fn place(&self, id: &str, name: &str) -> Place;
    /// An app has other windows now, or one has a new title or place.
    fn changed(&self, id: &str);
    /// An app asks for a window that is inside to come to the front.
    fn wanted(&self, id: &str, name: &str);
    /// Someone closed the window that an app opened with, so it's back inside.
    fn returned(&self, id: &str, name: &str);
    /// Other apps than before wait to hear whether they can use the microphone: see [`Windows::asking`].
    fn asking(&self);
}

/// The room that the home keeps for itself around the app, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Margins {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

/// An open window, for whoever lists them.
#[derive(Debug, Clone, Serialize)]
pub struct Opened {
    pub name: String,
    pub title: String,
    pub place: Place,
    /// Opened with the app or by the home, and not by a worker for the moment.
    pub stays: bool,
}

#[derive(Clone)]
struct View {
    id: String,
    name: String,
    /// What the app is called, which a window without a title has in its place.
    app: String,
    title: Option<String>,
    size: (f64, f64),
    /// The label of its own window, when it's in one.
    own: Option<String>,
    /// Opened with the app, so closing its own window puts it back inside.
    returns: bool,
}

impl View {
    fn title(&self) -> &str {
        self.title.as_ref().unwrap_or(&self.app)
    }

    fn place(&self) -> Place {
        if self.own.is_some() { Place::Own } else { Place::Inside }
    }
}

struct State {
    views: BTreeMap<String, View>,
    /// The one view inside that can be seen. The others are hidden there, and run on.
    shown: Option<String>,
    margins: Margins,
}

/// A link to another site can't lead a window or a frame there, so it's as if it asked for a window of its own, which
/// [`outside`] then gets.
const LINKS: &str = r#"addEventListener("click", (e) => {
  const a = e.composedPath().find((n) => n.localName === "a" && n.href);
  if (e.defaultPrevented || !a || a.hasAttribute("download") || !/^https?:$/.test(a.protocol) || a.origin === location.origin || !["", "_self", "_parent", "_top"].includes(a.target)) return;
  e.preventDefault();
  open(a.href, "_blank", "noopener");
});"#;
/// A click opens one page. What a page asks for so soon after another isn't one.
const ONE_CLICK: Duration = Duration::from_millis(400);

/// Shows a page in the person's own browser. Cell's own addresses aren't for pages to open: a browser may be signed in there.
fn outside(app: &str, to: &tauri::Url) {
    let of_cell = |host: &str| host == "cell.localhost" || host.ends_with(".cell.localhost");
    if !matches!(to.scheme(), "http" | "https") || to.host_str().is_none_or(|h| of_cell(h.trim_end_matches('.'))) {
        return eprintln!("{app}: a page asked for {}, which isn't opened in a browser", to.origin().ascii_serialization());
    }
    let mut browser = Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" });
    browser.arg(to.as_str());
    let app = app.to_owned();
    std::thread::spawn(move || match browser.status() {
        Ok(status) if status.success() => {}
        Ok(status) => eprintln!("{app}: can't open a link in the browser: {status}"),
        Err(e) => eprintln!("{app}: can't open a link in the browser: {e}"),
    });
}

/// The windows of every app that runs.
pub struct Windows {
    handle: AppHandle,
    home: Option<Box<dyn Home>>,
    apps: Box<dyn Apps>,
    // Never held while Tauri is called, which may wait for the main thread.
    state: Mutex<State>,
    /// The sites whose frames each app can show, as its app.json has them now.
    frames: Arc<Mutex<BTreeMap<String, Vec<Site>>>>,
    microphone: Mutex<Microphone>,
    count: AtomicU64,
    downloads: files::Downloads,
    /// Hears that another app may be in front now.
    front: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

/// Who asked for the microphone, by the apps' ids.
#[derive(Default)]
struct Microphone {
    /// The windows that wait for an answer, each with the number that [`microphone`] has for it.
    waits: BTreeMap<String, Vec<(String, u64)>>,
    /// What each app has heard.
    heard: BTreeMap<String, bool>,
}

/// How long an app that got a yes can take to show again. WebKit starts to listen only for a page that can be seen.
const SHOWS_WITHIN: Duration = Duration::from_secs(3);

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl Windows {
    /// Shows the apps of this host, and lets their workers open and control their own windows, through a
    /// windows binding.
    pub fn of_host(handle: &AppHandle, host: &Arc<Host>) -> Arc<Self> {
        let windows = Self::new(handle, Box::new(Arc::downgrade(host)), None);
        let answers = windows.clone();
        host.on_windows(move |app, call| answers.answer(app, call));
        windows
    }

    pub fn new(handle: &AppHandle, apps: Box<dyn Apps>, home: Option<Box<dyn Home>>) -> Arc<Self> {
        let margins = Margins { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 };
        Arc::new(Self {
            handle: handle.clone(),
            home,
            apps,
            state: Mutex::new(State { views: BTreeMap::new(), shown: None, margins }),
            frames: Arc::default(),
            microphone: Mutex::default(),
            count: AtomicU64::new(0),
            downloads: files::Downloads::default(),
            front: OnceLock::new(),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn view(&self, label: &str) -> Option<View> {
        self.state().views.get(label).cloned()
    }

    fn webview(&self, label: &str) -> Result<Webview, String> {
        self.handle.get_webview(label).ok_or_else(|| "the window has closed".into())
    }

    /// Whatever moves windows runs on the main thread, one thing after the other.
    fn on_main<T: Send + 'static>(self: &Arc<Self>, f: impl FnOnce(&Arc<Self>) -> Result<T, String> + Send + 'static) -> Result<T, String> {
        let (tx, rx) = mpsc::channel();
        let windows = self.clone();
        self.handle
            .run_on_main_thread(move || {
                let _ = tx.send(f(&windows));
            })
            .map_err(text)?;
        rx.recv().map_err(|_| "the program is closing".to_owned())?
    }

    fn know(&self, app: &App) {
        let sites = app.frames.iter().filter_map(|s| Site::parse(s).ok()).collect();
        self.frames.lock().unwrap().insert(app.id.clone(), sites);
    }

    /// Calls this whenever another app may have come to the front. Only the first one counts.
    pub(crate) fn on_front(&self, f: impl Fn() + Send + Sync + 'static) {
        let _ = self.front.set(Box::new(f));
    }

    /// Call this when the home's window comes to the front.
    pub fn front(&self) {
        if let Some(f) = self.front.get() {
            f();
        }
    }

    /// Each window, by its label, and the app whose menus it has. On a Mac that's only the one in front, and none when
    /// another program is.
    pub(crate) fn bars(&self) -> Vec<(String, Option<String>)> {
        let (own, shown) = {
            let state = self.state();
            let own: Vec<_> = state.views.values().filter_map(|v| Some((v.own.clone()?, Some(v.id.clone())))).collect();
            (own, state.shown.as_ref().and_then(|l| state.views.get(l)).map(|v| v.id.clone()))
        };
        let all = own.into_iter().chain(self.home.as_ref().map(|h| (h.window().to_owned(), shown)));
        if cfg!(target_os = "macos") {
            return all.filter(|(w, _)| self.handle.get_window(w).is_some_and(|w| w.is_focused().unwrap_or(false))).map(|(_, app)| (String::new(), app)).take(1).collect();
        }
        all.collect()
    }

    /// The app's window that's in front, or the one that shows inside.
    pub(crate) fn front_of(&self, id: &str) -> Option<String> {
        let views: Vec<_> = self.state().views.iter().filter(|(_, v)| v.id == id).map(|(l, v)| (l.clone(), v.clone())).collect();
        let shown = self.state().shown.clone();
        views.iter().find(|(l, v)| self.has_focus(l, v)).or_else(|| views.iter().find(|(l, _)| shown.as_ref() == Some(l))).or(views.first()).map(|(_, v)| v.name.clone())
    }

    /// The window that a dialog of this app's belongs to.
    pub(crate) fn over(&self, id: &str) -> Option<tauri::Window> {
        let view = self.front_of(id).and_then(|name| self.view(&label(id, &name)));
        view.and_then(|v| self.handle.get_window(&v.own?)).or_else(|| self.home_window().ok())
    }

    fn changed(&self, id: &str) {
        self.front();
        if let Some(home) = &self.home {
            home.changed(id);
        }
    }

    /// Opens one of an app's windows, or brings it to the front when it's open already. Without a
    /// home, every window is one of its own.
    pub fn open(self: &Arc<Self>, app: &App, name: &str, window: &Window, place: Place, returns: bool) -> Result<(), String> {
        self.know(app);
        let label = label(&app.id, name);
        if self.view(&label).is_some() {
            return self.focus(&app.id, name);
        }
        let url: tauri::Url = self.apps.window_url(&app.id, &window.path)?.parse().map_err(text)?;
        let storage = self.apps.state_dir(&app.id)?.join("webview");
        let view = View {
            id: app.id.clone(),
            name: name.to_owned(),
            app: app.name.clone(),
            title: window.title.clone(),
            size: (window.width.unwrap_or(900).into(), window.height.unwrap_or(700).into()),
            own: None,
            returns: returns && self.home.is_some(),
        };
        let place = if self.home.is_some() { place } else { Place::Own };
        self.on_main(move |windows| windows.build(label, view, url, storage, place))?;
        self.changed(&app.id);
        Ok(())
    }

    fn build(self: &Arc<Self>, label: String, mut view: View, url: tauri::Url, storage: PathBuf, place: Place) -> Result<(), String> {
        if self.view(&label).is_some() {
            return Ok(());
        }
        let (start, origin, id, frames) = (url.clone(), url.origin(), view.id.clone(), self.frames.clone());
        let hears = self.hears(&label, &view.id, url.clone());
        let listed = move |to: &tauri::Url| {
            let Some(host) = to.host_str() else { return false };
            frames.lock().unwrap().get(&id).is_some_and(|all| all.iter().any(|s| s.fits(to.scheme(), host, to.port())))
        };
        let (page, from, last) = (origin.clone(), view.id.clone(), Mutex::new(None::<Instant>));
        let (own, app, other) = (origin.clone(), view.id.clone(), listed.clone());
        let (downloads, whose) = (Arc::downgrade(self), view.id.clone());
        let builder = WebviewBuilder::new(&label, WebviewUrl::External(url))
            // The page has no Tauri commands, and it can't leave its own app. This is asked for frames too, and doesn't
            // say for which, so a page that went to a site whose frames it can show is brought back below.
            .on_navigation(move |to| {
                let ok = to.origin() == own || matches!(to.as_str(), "about:blank" | "about:srcdoc") || listed(to);
                if !ok {
                    eprintln!("{app}: its window didn't show {}. To show a site in a frame, add it to \"frames\" in app.json", to.origin().ascii_serialization());
                }
                ok
            })
            .on_page_load(move |webview, page| {
                if page.event() == PageLoadEvent::Started && page.url().origin() != origin && other(page.url()) {
                    let _ = webview.navigate(start.clone());
                }
            })
            .initialization_script_for_all_frames(LINKS)
            .on_new_window(move |to, _| {
                let mut last = last.lock().unwrap();
                if to.origin() != page && last.is_none_or(|at| at.elapsed() > ONE_CLICK) {
                    *last = Some(Instant::now());
                    outside(&from, &to);
                }
                NewWindowResponse::Deny
            })
            // Without this, a page's link to download does nothing on a Mac.
            .on_download(move |_, event| downloads.upgrade().is_some_and(|w| w.download(&whose, event)))
            // Like a tab in the background, and never suspended: it may hold a connection.
            .background_throttling(BackgroundThrottlingPolicy::Throttle);
        // Every app has its own cookies and storage. They all live on 127.0.0.1, and cookies don't
        // tell ports apart, so sharing them would show one app's cookies to another.
        let builder = separate_storage(builder, storage, &view.id);
        // Who asks for the microphone is heard below. Without this, a Mac would give it, and the camera, to whoever asks.
        #[cfg(target_os = "macos")]
        let builder = builder.on_permission_request(|_, _| tauri::webview::PermissionResponse::Deny);
        let ready = move |webview: Webview| only_after_a_click(&webview).and_then(|()| hears(&webview));
        if place == Place::Own {
            let window = self.own_window(&label, &view)?;
            view.own = Some(window.label().to_owned());
            let size = window.inner_size().map_err(text)?;
            self.state().views.insert(label.clone(), view);
            return window.add_child(builder.auto_resize(), LogicalPosition::new(0, 0), size).and_then(ready).map_err(|e| {
                self.state().views.remove(&label);
                let _ = window.destroy();
                e.to_string()
            });
        }
        let room = self.room()?;
        let window = self.home_window()?;
        // Past the window's edge until it's hidden, so that it can't flash over another app.
        let away = LogicalPosition::new(window.inner_size().map_err(text)?.width, 0);
        let webview = window.add_child(builder.focused(false), away, room.size).map_err(text)?;
        ready(webview.clone()).map_err(text)?;
        self.state().views.insert(label, view);
        webview.hide().map_err(text)?;
        self.arrange()
    }

    fn own_window(self: &Arc<Self>, label: &str, view: &View) -> Result<tauri::Window, String> {
        // A number, because the last one may not have quite gone.
        let own = format!("{label}:{}", self.count.fetch_add(1, Ordering::Relaxed));
        let window = WindowBuilder::new(&self.handle, own).title(view.title()).inner_size(view.size.0, view.size.1).build().map_err(text)?;
        let (windows, label, own) = (self.clone(), label.to_owned(), window.label().to_owned());
        window.on_window_event(move |event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                if let Some(view) = windows.view(&label).filter(|v| v.returns && v.own.as_ref() == Some(&own)) {
                    api.prevent_close();
                    if windows.put_inside(&label).is_ok()
                        && let Some(home) = &windows.home
                    {
                        home.returned(&view.id, &view.name);
                    }
                }
            }
            WindowEvent::Focused(true) => windows.front(),
            WindowEvent::Destroyed => {
                let gone = {
                    let mut state = windows.state();
                    let here = state.views.get(&label).is_some_and(|v| v.own.as_ref() == Some(&own));
                    if here { state.views.remove(&label) } else { None }
                };
                if let Some(view) = gone {
                    windows.changed(&view.id);
                }
            }
            _ => {}
        });
        Ok(window)
    }

    fn home_window(&self) -> Result<tauri::Window, String> {
        self.home.as_ref().and_then(|h| self.handle.get_window(h.window())).ok_or_else(|| "there is no window to show apps in".into())
    }

    /// Where the app inside goes: what the home's margins leave of its window.
    fn room(&self) -> Result<Rect, String> {
        let window = self.home_window()?;
        let size = window.inner_size().map_err(text)?.to_logical::<f64>(window.scale_factor().map_err(text)?);
        let (position, size) = fit(size, self.state().margins, under_title_bar(&window)?);
        Ok(Rect { position: position.into(), size: size.into() })
    }

    /// Puts what's inside in its place, and shows the one that is to be seen.
    fn arrange(&self) -> Result<(), String> {
        let room = self.room()?;
        let (inside, shown) = {
            let state = self.state();
            let inside: Vec<_> = state.views.iter().filter(|(_, v)| v.own.is_none()).map(|(l, _)| l.clone()).collect();
            (inside, state.shown.clone())
        };
        for label in inside {
            // One that is on its way out needs no place.
            let Some(webview) = self.handle.get_webview(&label) else { continue };
            webview.set_bounds(room).map_err(text)?;
            if shown.as_ref() == Some(&label) { webview.show() } else { webview.hide() }.map_err(text)?;
        }
        Ok(())
    }

    /// Call this when the home's window has a new size.
    pub fn refit(self: &Arc<Self>) {
        let _ = self.on_main(|windows| windows.arrange());
    }

    /// Shows one window inside the home, or none. The others there are hidden and run on.
    pub fn show(self: &Arc<Self>, which: Option<(&str, &str)>, margins: Margins, focus: bool) -> Result<(), String> {
        let shown = which.map(|(id, name)| label(id, name));
        self.on_main(move |windows| {
            let left = {
                let mut state = windows.state();
                state.margins = margins;
                std::mem::replace(&mut state.shown, shown.clone()) != shown
            };
            windows.arrange()?;
            if left {
                windows.front();
            }
            let inside = shown.filter(|l| windows.view(l).is_some_and(|v| v.own.is_none()));
            match inside {
                Some(label) if focus => windows.webview(&label)?.set_focus().map_err(text),
                None if left => match windows.home.as_ref().and_then(|h| windows.handle.get_webview(h.window())) {
                    // A hidden page would keep the keyboard.
                    Some(home) => home.set_focus().map_err(text),
                    None => Ok(()),
                },
                _ => Ok(()),
            }
        })
    }

    /// What a window shows now, as a PNG or JPEG. The home can draw it where the window was, for as
    /// long as something of its own has to be in front. Not for the main thread, which does the work.
    pub fn picture(&self, id: &str, name: &str) -> Result<Vec<u8>, String> {
        let (tx, rx) = mpsc::channel();
        self.webview(&label(id, name))?
            .with_webview(move |webview| {
                take_picture(&webview, move |picture| {
                    let _ = tx.send(picture);
                });
            })
            .map_err(text)?;
        rx.recv_timeout(Duration::from_secs(2)).map_err(|_| "the window gave no picture".to_owned())?
    }

    /// Moves an open window to another place. Its page doesn't notice.
    pub fn put(self: &Arc<Self>, id: &str, name: &str, place: Place) -> Result<(), String> {
        let label = label(id, name);
        self.on_main(move |windows| match place {
            Place::Inside => windows.put_inside(&label),
            Place::Own => windows.put_out(&label),
        })
    }

    fn put_out(self: &Arc<Self>, label: &str) -> Result<(), String> {
        let view = self.view(label).ok_or("the window isn't open")?;
        if view.own.is_some() {
            return self.focus(&view.id, &view.name);
        }
        let webview = self.webview(label)?;
        let window = self.own_window(label, &view)?;
        // Now, since on a Mac a window that gets a webview says that one's size for its own.
        let size = window.inner_size().map_err(text)?;
        webview.reparent(&window).map_err(|e| {
            let _ = window.destroy();
            e.to_string()
        })?;
        {
            let mut state = self.state();
            if let Some(view) = state.views.get_mut(label) {
                view.own = Some(window.label().to_owned());
            }
            state.shown.take_if(|s| s == label);
        }
        webview.set_bounds(Rect { position: LogicalPosition::new(0, 0).into(), size: size.into() }).map_err(text)?;
        webview.set_auto_resize(true).map_err(text)?;
        webview.show().map_err(text)?;
        window.set_focus().map_err(text)?;
        webview.set_focus().map_err(text)?;
        self.changed(&view.id);
        Ok(())
    }

    fn put_inside(self: &Arc<Self>, label: &str) -> Result<(), String> {
        let view = self.view(label).ok_or("the window isn't open")?;
        let Some(own) = view.own else { return Ok(()) };
        let webview = self.webview(label)?;
        webview.set_auto_resize(false).map_err(text)?;
        webview.hide().map_err(text)?;
        webview.reparent(&self.home_window()?).map_err(text)?;
        if let Some(view) = self.state().views.get_mut(label) {
            view.own = None;
        }
        if let Some(window) = self.handle.get_window(&own) {
            window.destroy().map_err(text)?;
        }
        self.arrange()?;
        self.changed(&view.id);
        Ok(())
    }

    /// Brings one of an app's windows to the front, wherever it is.
    pub fn focus(&self, id: &str, name: &str) -> Result<(), String> {
        let view = self.view(&label(id, name)).ok_or("the window isn't open")?;
        let window = match &view.own {
            Some(own) => self.handle.get_window(own).ok_or("the window has closed")?,
            None => self.home_window()?,
        };
        // It can be out of sight, and then a Mac wouldn't bring it to the front.
        let _ = window.show();
        let _ = window.unminimize();
        window.set_focus().map_err(text)?;
        if view.own.is_none()
            && let Some(home) = &self.home
        {
            home.wanted(id, name);
        }
        Ok(())
    }

    fn close(self: &Arc<Self>, label: &str) -> Result<(), String> {
        let label = label.to_owned();
        self.on_main(move |windows| {
            let view = {
                let mut state = windows.state();
                state.shown.take_if(|s| *s == label);
                state.views.remove(&label)
            };
            let Some(view) = view else { return Ok(()) };
            match &view.own {
                Some(own) => windows.handle.get_window(own).map_or(Ok(()), |w| w.destroy()).map_err(text)?,
                None => windows.webview(&label)?.close().map_err(text)?,
            }
            windows.changed(&view.id);
            Ok(())
        })
    }

    /// Opens the windows that open with the app.
    pub fn open_all(self: &Arc<Self>, app: &App) -> Result<(), String> {
        for (name, window) in app.windows.iter().filter(|(_, w)| w.open) {
            self.open_or_focus(app, name, window)?;
        }
        Ok(())
    }

    /// The same, but leaves those that are open where they are.
    pub fn open_missing(self: &Arc<Self>, app: &App) -> Result<(), String> {
        self.know(app);
        for (name, window) in app.windows.iter().filter(|(name, w)| w.open && self.view(&label(&app.id, name)).is_none()) {
            self.open_or_focus(app, name, window)?;
        }
        Ok(())
    }

    fn open_or_focus(self: &Arc<Self>, app: &App, name: &str, window: &Window) -> Result<(), String> {
        let place = self.home.as_ref().map_or(Place::Own, |h| h.place(&app.id, name));
        self.open(app, name, window, place, true)
    }

    pub fn close_all(self: &Arc<Self>, id: &str) {
        let labels: Vec<_> = self.state().views.iter().filter(|(_, v)| v.id == id).map(|(l, _)| l.clone()).collect();
        for label in labels {
            let _ = self.close(&label);
        }
        // By itself, an app that comes back after an error has still heard what it heard.
        if self.home.is_some() {
            self.listening().heard.remove(id);
        }
        self.say_to_all(id, false, false);
    }

    fn listening(&self) -> MutexGuard<'_, Microphone> {
        self.microphone.lock().unwrap()
    }

    /// Hears when a page of an app wants the microphone.
    fn hears(self: &Arc<Self>, label: &str, id: &str, own: tauri::Url) -> impl FnOnce(&Webview) -> tauri::Result<()> + use<> {
        let (windows, label) = (self.clone(), label.to_owned());
        let (frames, id) = (self.frames.clone(), id.to_owned());
        move |webview| {
            let mixed = move || frames.lock().unwrap().get(&id).is_some_and(|all| !all.is_empty());
            microphone::listen(webview, &own, mixed, move |asked| {
                let n = windows.count.fetch_add(1, Ordering::Relaxed);
                microphone::hold(n, asked);
                let (windows, label) = (windows.clone(), label.clone());
                // Whoever knows the answer may wait for the main thread.
                std::thread::spawn(move || windows.look_up_microphone(&label, n));
            })
        }
    }

    fn look_up_microphone(self: &Arc<Self>, label: &str, n: u64) {
        let Some(view) = self.view(label) else { return self.say_to(n, false) };
        // It waits before this looks, so an answer that comes right now isn't missed.
        let first = {
            let mut all = self.listening();
            let waits = all.waits.entry(view.id.clone()).or_default();
            waits.push((label.to_owned(), n));
            waits.len() == 1
        };
        match self.known_microphone(&view.id) {
            Ok(Some(yes)) => {
                self.listening().heard.insert(view.id.clone(), yes);
                self.say_to_all(&view.id, yes, false);
            }
            Ok(None) if first => self.ask_for_microphone(&view.id, label),
            Ok(None) => {}
            Err(e) => {
                eprintln!("{}: {e}", view.id);
                self.say_to_all(&view.id, false, false);
            }
        }
    }

    fn known_microphone(&self, id: &str) -> Result<Option<bool>, String> {
        let known = self.apps.microphone(id)?;
        Ok(known.or_else(|| if self.home.is_none() { self.listening().heard.get(id).copied() } else { None }))
    }

    /// Asks whoever sits here: the home for an app that's inside it, and else in front of the app's own window.
    fn ask_for_microphone(self: &Arc<Self>, id: &str, label: &str) {
        let Some(view) = self.view(label) else { return };
        let Some(own) = view.own.as_ref().and_then(|own| self.handle.get_window(own)) else {
            if let Some(home) = &self.home {
                home.asking();
            }
            return;
        };
        let (yes, no) = ("Allow".to_owned(), "Don't allow".to_owned());
        // On a Mac the first one is what Return presses, and someone may be typing when this comes up. Elsewhere the last one is what
        // closing the question comes to.
        let buttons = if cfg!(target_os = "macos") { MessageDialogButtons::OkCancelCustom(no, yes.clone()) } else { MessageDialogButtons::OkCancelCustom(yes.clone(), no) };
        let says = if self.home.is_some() { "It can then listen whenever it runs, until you change that in its settings, under Reach. Other apps still have to ask." } else { "It can then listen for as long as it runs." };
        let (windows, id) = (self.clone(), id.to_owned());
        self.handle.dialog().message(says).title(format!("Let {} use the microphone?", view.app)).buttons(buttons).parent(&own).show_with_result(move |pressed| {
            if let Err(e) = windows.answer_microphone(&id, matches!(pressed, MessageDialogResult::Custom(what) if what == yes)) {
                eprintln!("{id}: {e}");
            }
        });
    }

    /// The apps inside the home that wait to hear whether they can use the microphone.
    pub fn asking(&self) -> Vec<String> {
        let all = self.listening().waits.clone();
        all.into_iter().filter(|(_, waits)| waits.iter().any(|(label, _)| self.view(label).is_some_and(|v| v.own.is_none()))).map(|(id, _)| id).collect()
    }

    /// What someone said about an app that asked. Not for the main thread.
    pub fn answer_microphone(self: &Arc<Self>, id: &str, yes: bool) -> Result<(), String> {
        // First, since whoever keeps it tells everyone that something changed.
        self.listening().heard.insert(id.to_owned(), yes);
        let kept = self.apps.set_microphone(id, yes);
        if kept.is_err() {
            self.listening().heard.remove(id);
        }
        self.say_to_all(id, yes && kept.is_ok(), true);
        kept
    }

    /// An app that the system itself asks about, by its own name. Asking here too would be once too often.
    pub fn leave_microphone_to_the_system(&self, id: &str) {
        self.listening().heard.insert(id.to_owned(), true);
    }

    /// Someone may have said something else about an app than it has heard. Its pages then load again, which ends what listens
    /// and has WebKit forget what it was told.
    pub fn look_at_microphones(self: &Arc<Self>) {
        let (waits, heard) = {
            let all = self.listening();
            (all.waits.keys().cloned().collect::<Vec<_>>(), all.heard.clone())
        };
        for id in waits {
            if let Ok(Some(yes)) = self.apps.microphone(&id) {
                self.listening().heard.insert(id.clone(), yes);
                self.say_to_all(&id, yes, true);
            }
        }
        for (id, was) in heard {
            if self.apps.microphone(&id).is_ok_and(|now| now != Some(was)) {
                self.listening().heard.remove(&id);
                let labels: Vec<_> = self.state().views.iter().filter(|(_, v)| v.id == id).map(|(l, _)| l.clone()).collect();
                for webview in labels.iter().filter_map(|label| self.handle.get_webview(label)) {
                    let _ = webview.reload();
                }
            }
        }
    }

    /// Answers all windows of an app that wait. `comes_back` is for when it was out of sight, behind a question or someone's settings.
    fn say_to_all(self: &Arc<Self>, id: &str, yes: bool, comes_back: bool) {
        let waits = self.listening().waits.remove(id).unwrap_or_default();
        if waits.is_empty() {
            return;
        }
        if let Some(home) = &self.home {
            home.asking();
        }
        for (label, n) in waits {
            if !yes || !comes_back || self.view(&label).is_none_or(|v| v.own.is_some()) {
                self.say_to(n, yes);
                continue;
            }
            let windows = self.clone();
            std::thread::spawn(move || {
                let until = Instant::now() + SHOWS_WITHIN;
                while windows.state().shown.as_ref() != Some(&label) && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(20));
                }
                std::thread::sleep(Duration::from_millis(150));
                windows.say_to(n, true);
            });
        }
    }

    fn say_to(&self, n: u64, yes: bool) {
        let _ = self.handle.run_on_main_thread(move || microphone::answer(n, yes));
    }

    /// An app's open windows, by name.
    pub fn list(&self, id: &str) -> Vec<Opened> {
        let view = |v: &View| Opened { name: v.name.clone(), title: v.title().to_owned(), place: v.place(), stays: v.returns };
        self.state().views.values().filter(|v| v.id == id).map(view).collect()
    }

    /// An app is called something else now, and so are its windows that have no title.
    pub fn rename(&self, id: &str, name: &str) {
        let (mut renamed, mut own) = (false, Vec::new());
        for view in self.state().views.values_mut().filter(|v| v.id == id && v.app != name) {
            name.clone_into(&mut view.app);
            renamed = true;
            own.extend(view.own.clone().filter(|_| view.title.is_none()));
        }
        for window in own.iter().filter_map(|own| self.handle.get_window(own)) {
            let _ = window.set_title(name);
        }
        if renamed {
            self.changed(id);
        }
    }

    fn has_focus(&self, label: &str, view: &View) -> bool {
        let window = match &view.own {
            Some(own) => self.handle.get_window(own),
            None => self.home_window().ok().filter(|_| self.state().shown.as_deref() == Some(label)),
        };
        window.is_some_and(|w| w.is_focused().unwrap_or(false))
    }

    /// The app comes from the host, which knows who called. Every label below starts with its id, so
    /// no call can reach another app's windows.
    pub fn answer(self: &Arc<Self>, app: &App, call: WindowCall) -> Result<Value, String> {
        let is_open = |name: &str| self.view(&label(&app.id, name)).is_some();
        match call {
            WindowCall::Open { name, path, title, width, height } => {
                if !is_name(&name) || name.len() > 100 {
                    return Err("use letters, digits, - and _ in a window's name".into());
                }
                if path.as_ref().is_some_and(|p| !is_path(p)) {
                    return Err("a window's path starts with one /".into());
                }
                if !is_open(&name) && self.list(&app.id).len() >= MOST_WINDOWS {
                    return Err(format!("an app can have {MOST_WINDOWS} windows open"));
                }
                let mut window = app.windows.get(&name).cloned().unwrap_or_else(|| Window { path: "/".into(), ..Window::default() });
                let returns = window.open;
                window.path = path.unwrap_or(window.path);
                window.title = title.or(window.title);
                window.width = width.or(window.width);
                window.height = height.or(window.height);
                // An app that asks for one more window gets a window.
                self.open(app, &name, &window, Place::Own, returns)?;
                Ok(json!(true))
            }
            WindowCall::Close { name } | WindowCall::Focus { name } | WindowCall::SetTitle { name, .. } if !is_open(&name) => Ok(json!(false)),
            WindowCall::Close { name } => self.close(&label(&app.id, &name)).map(|()| json!(true)),
            WindowCall::Focus { name } => self.focus(&app.id, &name).map(|()| json!(true)),
            WindowCall::SetTitle { name, title } => {
                let own = self.state().views.get_mut(&label(&app.id, &name)).and_then(|v| {
                    v.title = Some(title.clone());
                    v.own.clone()
                });
                if let Some(window) = own.and_then(|own| self.handle.get_window(&own)) {
                    window.set_title(&title).map_err(text)?;
                }
                self.changed(&app.id);
                Ok(json!(true))
            }
            WindowCall::List {} => {
                let views: Vec<_> = self.state().views.iter().filter(|(_, v)| v.id == app.id).map(|(l, v)| (l.clone(), v.clone())).collect();
                Ok(views.iter().map(|(l, v)| json!({ "name": v.name, "title": v.title(), "focused": self.has_focus(l, v) })).collect())
            }
        }
    }
}

/// The margins count from the top of the home's page, which starts `above` lower than the window.
fn fit(window: LogicalSize<f64>, m: Margins, above: f64) -> (LogicalPosition<f64>, LogicalSize<f64>) {
    let top = above + m.top;
    (LogicalPosition::new(m.left, top), LogicalSize::new((window.width - m.left - m.right).max(1.0), (window.height - top - m.bottom).max(1.0)))
}

#[cfg(not(target_os = "macos"))]
fn under_title_bar(_: &tauri::Window) -> Result<f64, String> {
    Ok(0.0)
}

/// How much of the window's content lies under its title bar. Tauri lets the content reach up there,
/// and WebKit starts the page below it, going by the same layout rectangle. A webview's own place
/// counts from the very top. In full screen there is no title bar, and this is 0.
#[cfg(target_os = "macos")]
fn under_title_bar(window: &tauri::Window) -> Result<f64, String> {
    let window = window.ns_window().map_err(text)?.cast::<objc2_app_kit::NSWindow>();
    // SAFETY: the window is open, and everything here that asks runs on the main thread.
    let window = unsafe { window.as_ref() }.ok_or("the window has closed")?;
    // WebKit leaves the page at the top when the title bar is see-through.
    if window.titlebarAppearsTransparent() {
        return Ok(0.0);
    }
    let content = window.contentView().ok_or("the window is empty")?.frame();
    let clear = window.contentLayoutRect();
    // Both count from the bottom of the window.
    Ok((content.origin.y + content.size.height - clear.origin.y - clear.size.height).max(0.0))
}

#[cfg(target_os = "linux")]
fn take_picture(webview: &PlatformWebview, done: impl FnOnce(Result<Vec<u8>, String>) + 'static) {
    use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt, gio::Cancellable};
    webview.inner().snapshot(SnapshotRegion::Visible, SnapshotOptions::NONE, None::<&Cancellable>, move |surface| {
        let png = |surface: cairo::Surface| {
            let mut bytes = Vec::new();
            cairo::ImageSurface::try_from(surface).map_err(|_| "not an image")?.write_to_png(&mut bytes).map_err(text)?;
            Ok(bytes)
        };
        done(surface.map_err(text).and_then(png));
    });
}

#[cfg(target_os = "macos")]
fn take_picture(webview: &PlatformWebview, done: impl Fn(Result<Vec<u8>, String>) + 'static) {
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
    use objc2_foundation::{NSDictionary, NSError};
    let done = block2::RcBlock::new(move |image: *mut NSImage, _: *mut NSError| {
        // SAFETY: WebKit gives an image or null, and the image lives as long as this call.
        let tiff = unsafe { image.as_ref() }.and_then(|image| image.TIFFRepresentation());
        let bits = tiff.and_then(|tiff| NSBitmapImageRep::imageRepWithData(&tiff));
        // SAFETY: no properties, so none has the wrong type.
        let jpeg = bits.and_then(|bits| unsafe { bits.representationUsingType_properties(NSBitmapImageFileType::JPEG, &NSDictionary::new()) });
        done(jpeg.map(|jpeg| jpeg.to_vec()).ok_or_else(|| "the window gave no picture".into()));
    });
    // SAFETY: on a Mac this is the WKWebView, and Tauri runs this on the main thread.
    unsafe { (*webview.inner().cast::<objc2_web_kit::WKWebView>()).takeSnapshotWithConfiguration_completionHandler(None, &done) };
}

#[cfg(not(target_os = "macos"))]
fn separate_storage(builder: WebviewBuilder<Wry>, storage: PathBuf, _: &str) -> WebviewBuilder<Wry> {
    builder.data_directory(storage)
}

/// A page can open another one only when someone clicks. Elsewhere that's so from the start.
#[cfg(target_os = "macos")]
fn only_after_a_click(webview: &Webview) -> tauri::Result<()> {
    webview.with_webview(|w| unsafe { (*w.inner().cast::<objc2_web_kit::WKWebView>()).configuration().preferences().setJavaScriptCanOpenWindowsAutomatically(false) })
}
#[cfg(not(target_os = "macos"))]
fn only_after_a_click(_: &Webview) -> tauri::Result<()> {
    Ok(())
}

/// macOS 14 and later. Before that, the apps in one manager share their web storage.
#[cfg(target_os = "macos")]
fn separate_storage(builder: WebviewBuilder<Wry>, _: PathBuf, id: &str) -> WebviewBuilder<Wry> {
    // FNV-1a, 128 bits: the same id gives the same store, on every run and version.
    let hash = id.bytes().fold(0x6c62272e07bb014262b821756295c58d_u128, |h, b| {
        (h ^ u128::from(b)).wrapping_mul(0x0000000001000000000000000000013b)
    });
    builder.profile_identifier(hash.to_be_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_inside_starts_below_the_title_bar_and_ends_where_the_page_does() {
        let (window, m) = (LogicalSize::new(1080.0, 752.0), Margins { left: 216.0, top: 106.0, right: 0.0, bottom: 10.0 });
        assert_eq!(fit(window, m, 32.0), (LogicalPosition::new(216.0, 138.0), LogicalSize::new(864.0, 604.0)));
        assert_eq!(fit(window, m, 0.0), (LogicalPosition::new(216.0, 106.0), LogicalSize::new(864.0, 636.0)));
        assert_eq!(fit(LogicalSize::new(10.0, 10.0), m, 32.0).1, LogicalSize::new(1.0, 1.0));
    }
}

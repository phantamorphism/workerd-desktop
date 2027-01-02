//! Linux: the desktop's own service for them, over D-Bus. <https://specifications.freedesktop.org/notification-spec/latest/>

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use dbus::arg::{PropMap, Variant};
use dbus::blocking::LocalConnection as Connection;
use dbus::message::MatchRule;

use crate::{Ask, Notice, Pressed};

const AT: (&str, &str, &str) = ("org.freedesktop.Notifications", "/org/freedesktop/Notifications", "org.freedesktop.Notifications");
const ANSWERS: Duration = Duration::from_secs(4);
/// How soon a press is heard of. Only while there's a notification that someone could press.
const LOOK: Duration = Duration::from_millis(200);

/// One that shows: its key, and the names of its buttons.
type Shown = Rc<RefCell<HashMap<u32, (String, Vec<String>)>>>;

struct Service {
    bus: Connection,
    /// Whether it reads `<b>` in the text as bold.
    marks: bool,
    shown: Shown,
}

fn why(e: &dbus::Error) -> String {
    match e.name() {
        Some("org.freedesktop.DBus.Error.ServiceUnknown") => "nothing on this computer shows notifications".into(),
        _ => format!("notifications can't be shown: {}", e.message().unwrap_or("D-Bus says no more")),
    }
}

impl Service {
    fn open(pressed: &Pressed) -> Result<Self, String> {
        let bus = Connection::new_session().map_err(|_| "there's no D-Bus session here, so nothing shows notifications".to_owned())?;
        let (can,): (Vec<String>,) = bus.with_proxy(AT.0, AT.1, ANSWERS).method_call(AT.2, "GetCapabilities", ()).map_err(|e| why(&e))?;
        let shown = Shown::default();
        let (here, tell) = (shown.clone(), pressed.clone());
        bus.add_match(MatchRule::new_signal(AT.2, "ActionInvoked"), move |(id, action): (u32, String), _, _| {
            // Every program hears of every press.
            let Some((key, buttons)) = here.borrow().get(&id).cloned() else { return true };
            let button = action.parse::<usize>().ok().and_then(|i| buttons.get(i).cloned());
            if button.is_some() || action == "default" {
                tell(key, button);
            }
            true
        })
        .map_err(|e| why(&e))?;
        let here = shown.clone();
        bus.add_match(MatchRule::new_signal(AT.2, "NotificationClosed"), move |(id, _): (u32, u32), _, _| {
            here.borrow_mut().remove(&id);
            true
        })
        .map_err(|e| why(&e))?;
        Ok(Self { bus, marks: can.iter().any(|c| c == "body-markup"), shown })
    }

    fn id(&self, key: &str) -> Option<u32> {
        self.shown.borrow().iter().find(|(_, (k, _))| k == key).map(|(id, _)| *id)
    }

    fn show(&self, n: Notice) -> Result<(), dbus::Error> {
        let plain = |text: &str| if self.marks { text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;") } else { text.to_owned() };
        let mut hints = PropMap::new();
        let mut hint = |name: &str, value: Variant<Box<dyn dbus::arg::RefArg>>| drop(hints.insert(name.into(), value));
        let icon = n.icon.as_ref().map(|i| i.to_string_lossy().into_owned()).unwrap_or_default();
        if !icon.is_empty() {
            hint("image-path", Variant(Box::new(icon.clone())));
        }
        if n.silent {
            hint("suppress-sound", Variant(Box::new(true)));
        }
        // The button by its place in the list, since its name could be "default" too.
        let named = n.buttons.iter().enumerate().flat_map(|(i, (_, label))| [i.to_string(), label.clone()]);
        let actions: Vec<String> = ["default".to_owned(), "Open".to_owned()].into_iter().chain(named).collect();
        let said = (n.app.as_str(), self.id(&n.key).unwrap_or(0), icon.as_str(), n.title.as_str(), plain(&n.body), actions, hints, -1i32);
        let (id,): (u32,) = self.bus.with_proxy(AT.0, AT.1, ANSWERS).method_call(AT.2, "Notify", said)?;
        let mut shown = self.shown.borrow_mut();
        shown.retain(|_, (key, _)| *key != n.key);
        shown.insert(id, (n.key, n.buttons.into_iter().map(|(name, _)| name).collect()));
        Ok(())
    }

    fn remove(&self, key: &str) {
        if let Some(id) = self.id(key) {
            self.shown.borrow_mut().remove(&id);
            let _ = self.bus.with_proxy(AT.0, AT.1, ANSWERS).method_call::<(), _, _, _>(AT.2, "CloseNotification", (id,));
        }
    }
}

pub fn work(_: &Path, asks: &Receiver<Ask>, pressed: &Pressed) {
    let mut service: Option<Service> = None;
    loop {
        let waits = service.as_ref().is_some_and(|s| !s.shown.borrow().is_empty());
        let ask = if waits { asks.try_recv() } else { asks.recv().map_err(|_| TryRecvError::Disconnected) };
        match ask {
            Ok(Ask::Show(notice, to)) => {
                let once = |service: &mut Option<Service>, notice: Notice| -> Result<(), String> {
                    if service.is_none() {
                        *service = Some(Service::open(pressed)?);
                    }
                    service.as_ref().expect("open").show(notice).map_err(|e| why(&e))
                };
                let mut done = once(&mut service, (*notice).clone());
                if done.is_err() && service.take().is_some() {
                    // Whoever showed them may have been replaced since the last one.
                    done = once(&mut service, *notice);
                }
                let _ = to.send(done);
            }
            Ok(Ask::Remove(key)) => {
                if let Some(s) = &service {
                    s.remove(&key);
                }
            }
            Err(TryRecvError::Disconnected) => return,
            Err(TryRecvError::Empty) => {
                // Without the bus no press comes any more.
                if service.as_ref().is_some_and(|s| s.bus.process(LOOK).is_err()) {
                    service = None;
                }
            }
        }
    }
}

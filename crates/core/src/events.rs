//! What happens in the core, for everyone who watches: the window, and each page in a browser.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cell_host::{App, WindowCall};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Answer;

/// How many events someone can be behind. Whoever is further behind is cut off, and starts afresh.
const BEHIND: usize = 10_000;
/// How long a window can take to open.
const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    /// Counts up, so that whoever gets an answer can tell which events came before it.
    pub n: u64,
    pub event: String,
    pub payload: Value,
}

struct Watcher {
    to: SyncSender<Arc<str>>,
    id: u64,
    /// Whether this is the desktop window, which alone can open more of them.
    window: bool,
}

#[derive(Default)]
struct Inside {
    n: u64,
    watches: u64,
    watchers: Vec<Watcher>,
    asks: u64,
    asked: HashMap<u64, Sender<Answer<Value>>>,
}

#[derive(Default)]
pub struct Events(Mutex<Inside>);

impl Events {
    pub fn tell(&self, event: &str, payload: impl Serialize) {
        self.send(event, json!(payload), |_| true);
    }

    /// The same for pages in a browser alone. Gives back whether there is one.
    pub fn tell_pages(&self, event: &str, payload: impl Serialize) -> bool {
        self.send(event, json!(payload), |w| !w.window);
        self.0.lock().unwrap().watchers.iter().any(|w| !w.window)
    }

    fn send(&self, event: &str, payload: Value, to: impl Fn(&Watcher) -> bool) {
        let mut inside = self.0.lock().unwrap();
        inside.n += 1;
        let n = inside.n;
        let line: Arc<str> = json!(Event { n, event: event.to_owned(), payload }).to_string().into();
        inside.watchers.retain(|w| !to(w) || w.to.try_send(line.clone()).is_ok());
    }

    /// The number of the last event.
    pub fn last(&self) -> u64 {
        self.0.lock().unwrap().n
    }

    /// Everything from now on, and a number to leave with. It starts with where the count is now. Nothing when
    /// there is a window already and this would be another.
    pub fn watch(&self, window: bool) -> Option<(u64, Receiver<Arc<str>>)> {
        let mut inside = self.0.lock().unwrap();
        if window && inside.watchers.iter().any(|w| w.window) {
            return None;
        }
        inside.watches += 1;
        let (id, (to, from)) = (inside.watches, mpsc::sync_channel(BEHIND));
        let first = Event { n: inside.n, event: "watching".into(), payload: Value::Null };
        let _ = to.try_send(json!(first).to_string().into());
        inside.watchers.push(Watcher { to, id, window });
        Some((id, from))
    }

    pub fn leave(&self, id: u64) {
        self.0.lock().unwrap().watchers.retain(|w| w.id != id);
    }

    pub fn watched(&self) -> bool {
        !self.0.lock().unwrap().watchers.is_empty()
    }

    pub fn has_window(&self) -> bool {
        self.0.lock().unwrap().watchers.iter().any(|w| w.window)
    }

    /// Has the desktop window carry out what a worker asks of its app's windows. Without one, the answer is
    /// that there are none.
    pub fn ask(&self, app: &App, call: &WindowCall) -> Answer<Value> {
        Ok(self.of_window("window-call", vec![json!(app), json!(call)], Some(PATIENCE))?.unwrap_or_else(|| call.without_windows()))
    }

    /// Asks the desktop window for something, and waits for its answer: this long, or for as long as the window is there.
    /// Nothing without one, or when it closes meanwhile. `what` gets a number in front, to answer with.
    pub fn of_window(&self, event: &str, mut what: Vec<Value>, patience: Option<Duration>) -> Answer<Option<Value>> {
        let (tx, rx) = mpsc::channel();
        let (n, window) = {
            let mut inside = self.0.lock().unwrap();
            let Some(window) = inside.watchers.iter().find(|w| w.window).map(|w| w.id) else { return Ok(None) };
            inside.asks += 1;
            let n = inside.asks;
            inside.asked.insert(n, tx);
            (n, window)
        };
        what.insert(0, json!(n));
        self.send(event, json!(what), |w| w.window);
        let since = Instant::now();
        let answer = loop {
            match rx.recv_timeout(Duration::from_secs(1).min(patience.unwrap_or(Duration::MAX))) {
                Ok(answer) => break answer.map(Some),
                Err(_) if patience.is_some_and(|p| since.elapsed() >= p) => break Err("the window didn't answer".into()),
                Err(_) if !self.0.lock().unwrap().watchers.iter().any(|w| w.id == window) => break Ok(None),
                Err(_) => {}
            }
        };
        self.0.lock().unwrap().asked.remove(&n);
        answer
    }

    /// What the window did about a call.
    pub fn answered(&self, n: u64, answer: Answer<Value>) {
        if let Some(to) = self.0.lock().unwrap().asked.remove(&n) {
            let _ = to.send(answer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_one_window_and_whoever_falls_behind_is_cut_off() {
        let events = Events::default();
        let (id, window) = events.watch(true).unwrap();
        assert!(events.watch(true).is_none() && events.watch(false).is_some());
        events.tell("status", ("a", "b"));
        let next = || serde_json::from_str::<Event>(&window.recv().unwrap()).unwrap();
        assert_eq!(next().event, "watching");
        let got = next();
        assert_eq!((got.event.as_str(), got.payload, got.n), ("status", json!(["a", "b"]), events.last()));
        for _ in 0..=BEHIND {
            events.tell("log", 1);
        }
        assert!(!events.has_window());
        events.leave(id);
        assert!(events.watch(true).is_some());
    }
}

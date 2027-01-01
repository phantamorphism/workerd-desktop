//! Waiting for an app that's in the middle of something, before it stops. An app says what that is through its binding
//! `busy`. One without that is never asked, and one that doesn't answer isn't waited for.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::{Event, Inner, Status, clock, get};

/// The longest wait, whatever the app says. Nobody may be there to choose otherwise.
const LONGEST: Duration = Duration::from_secs(60 * 60);
/// How long an app has for its answer. It's in the same computer, and has only to read a list.
const PATIENCE: Duration = Duration::from_secs(3);
/// How long one that was busy can be too busy to answer.
const SILENCE: Duration = Duration::from_secs(30);
/// How often to ask again.
const LOOK: Duration = Duration::from_millis(400);

/// What a wait ends with when someone chose that the app goes on.
pub const KEPT: &str = "It goes on, as someone chose that.";

/// What an app is about to stop for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StopsFor {
    Stop,
    Restart,
    Update,
    Restore,
    Move,
    Remove,
    Quit,
}

/// A piece of work that an app is in the middle of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Work {
    /// What it is, in the app's words.
    pub what: String,
    /// In milliseconds since 1970.
    pub since: i64,
}

/// An app that stops once it's done.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Waiting {
    pub id: String,
    pub name: String,
    #[serde(rename = "for")]
    pub stops_for: StopsFor,
    /// Empty when it's the app's containers that finish what they do.
    pub work: Vec<Work>,
    /// When it stops in any case, in milliseconds since 1970.
    pub until: i64,
    /// Whether it can still go on instead.
    pub keeps: bool,
}

/// How a wait for one app stands.
#[derive(Default)]
pub(crate) struct Wait {
    /// One for each of those that wait for it now.
    now: BTreeMap<u64, (StopsFor, Vec<Work>, i64)>,
    /// How many have waited for it already and are about to stop it. Nobody waits again meanwhile.
    ready: u32,
    /// Which run of it that is about.
    run: u64,
    /// What it was last about to stop for.
    last: Option<StopsFor>,
    /// How often someone chose not to wait, or to let it go on.
    hurried: u64,
    kept: u64,
}

impl Wait {
    /// The app starts anew, so whoever waited for it has stopped it by now.
    pub fn anew(&mut self) {
        self.run += 1;
        self.ready = 0;
    }
}

/// Apps that can be stopped now: none of them takes on anything new. They do again once this goes, if they still run.
pub struct Ready {
    inner: Arc<Inner>,
    /// Each with the run that was waited for, once it has been.
    apps: Vec<(String, Option<u64>)>,
}

impl Drop for Ready {
    fn drop(&mut self) {
        for (id, run) in &self.apps {
            let over = {
                let mut apps = self.inner.apps();
                let Some(app) = apps.get_mut(id) else { continue };
                if Some(app.wait.run) == *run {
                    app.wait.ready -= 1;
                }
                app.wait.ready == 0
            };
            if over {
                let _ = self.inner.ask_busy(id, false);
            }
        }
    }
}

impl Inner {
    fn says_busy(&self, id: &str) -> bool {
        self.apps().get(id).is_some_and(|a| matches!(a.status, Some(Status::Running { .. })) && a.app.as_ref().is_some_and(|app| app.says_busy()))
    }

    /// What an app is in the middle of. With `stopping` it takes on nothing new from now on.
    fn ask_busy(&self, id: &str, stopping: bool) -> Option<Vec<Work>> {
        let (port, session) = self.says_busy(id).then(|| self.way_to(id))??;
        let (status, said) = get(port, &format!("/.host/busy?stopping={}", if stopping { "yes" } else { "no" }), &session, PATIENCE).ok()?;
        (status == 200).then(|| serde_json::from_str(&said).ok())?
    }

    /// Waits until none of these apps is in the middle of something, or someone chooses not to. An error says that all of
    /// them go on instead. An app that says nothing about that costs nothing here.
    pub(crate) fn settle(self: &Arc<Self>, ids: &[String], stops_for: StopsFor) -> Result<Ready, String> {
        /// One of those that are asked, and what it said last.
        struct Asked {
            id: String,
            hurried: u64,
            kept: u64,
            heard: Option<(Instant, Vec<Work>)>,
            waits: bool,
        }
        static WAITERS: AtomicU64 = AtomicU64::new(0);
        let me = WAITERS.fetch_add(1, Ordering::Relaxed);
        let (end, until) = (Instant::now() + LONGEST, clock::now() + LONGEST.as_millis() as i64);
        let (mut ready, mut all) = {
            let mut apps = self.apps();
            let (mut known, mut all) = (Vec::new(), Vec::new());
            for id in ids {
                let Some(app) = apps.get_mut(id) else { continue };
                // Whoever is about to stop it has waited for it already.
                if app.wait.ready == 0 {
                    all.push(Asked { id: id.clone(), hurried: app.wait.hurried, kept: app.wait.kept, heard: None, waits: true });
                }
                app.wait.last = Some(stops_for);
                known.push((id.clone(), None));
            }
            // From here on, what was asked not to begin anything new can again, whichever way this ends.
            (Ready { inner: self.clone(), apps: known }, all)
        };
        all.retain(|a| self.says_busy(&a.id));
        let mut waited = false;
        while !all.is_empty() {
            // Those that are done are asked again, so that they begin nothing else while another one finishes.
            let answers: Vec<_> = thread::scope(|scope| {
                let asks: Vec<_> = all.iter().map(|a| scope.spawn(|| self.ask_busy(&a.id, true))).collect();
                asks.into_iter().map(|ask| ask.join().ok().flatten()).collect()
            });
            for (a, answer) in all.iter_mut().zip(answers) {
                a.heard = match (answer, a.heard.take()) {
                    (Some(work), _) => Some((Instant::now(), work)),
                    // It may have its hands full. One that never answered isn't waited for.
                    (None, Some(before)) if self.says_busy(&a.id) && before.0.elapsed() < SILENCE => Some(before),
                    _ => None,
                };
            }
            let over = Instant::now() >= end || self.closing.load(Ordering::SeqCst);
            let (kept, changed) = {
                let mut apps = self.apps();
                for a in &mut all {
                    let wait = &apps[&a.id].wait;
                    a.waits = !over && wait.hurried == a.hurried && a.heard.as_ref().is_some_and(|(_, work)| !work.is_empty());
                }
                let kept = all.iter().any(|a| apps[&a.id].wait.kept != a.kept);
                let mut changed = false;
                for a in &all {
                    let wait = &mut apps.get_mut(&a.id).expect("nobody takes one away").wait;
                    let now = a.heard.as_ref().filter(|_| a.waits && !kept).map(|(_, work)| (stops_for, work.clone(), until));
                    changed |= wait.now.get(&me) != now.as_ref();
                    match now {
                        Some(now) => wait.now.insert(me, now),
                        None => wait.now.remove(&me),
                    };
                }
                (kept, changed)
            };
            waited |= changed;
            if changed {
                (self.on_event)(Event::Waiting);
            }
            if kept {
                return Err(KEPT.into());
            }
            if !all.iter().any(|a| a.waits) {
                break;
            }
            let apps = self.apps();
            drop(self.changed.wait_timeout(apps, LOOK).unwrap());
        }
        if waited {
            all.iter().for_each(|a| self.log(&a.id, "host", "what it was busy with is done, or someone chose not to wait".into()));
        }
        let mut apps = self.apps();
        for (id, run) in &mut ready.apps {
            let wait = &mut apps.get_mut(id).expect("nobody takes one away").wait;
            wait.ready += 1;
            *run = Some(wait.run);
        }
        drop(apps);
        Ok(ready)
    }

    /// Ends the wait for an app, or for all of them: it stops now, or it goes on.
    pub(crate) fn end_wait(&self, id: Option<&str>, stops: bool) {
        for (_, app) in self.apps().iter_mut().filter(|(other, _)| id.is_none_or(|id| id == *other)) {
            if !app.wait.now.is_empty() {
                if stops { app.wait.hurried += 1 } else { app.wait.kept += 1 }
            }
        }
        if stops {
            self.engine.finishing().iter().filter(|(other, _)| id.is_none_or(|id| id == other)).for_each(|(other, _)| self.engine.hurry(other));
        }
        self.changed.notify_all();
    }

    pub(crate) fn waiting(&self) -> Vec<Waiting> {
        let finishing = self.engine.finishing();
        let apps = self.apps();
        let name = |id: &str| apps.get(id).and_then(|a| a.app.as_ref()).map_or_else(|| id.to_owned(), |app| app.name.clone());
        let mut all: Vec<_> = apps.iter().filter_map(|(id, app)| {
            let (_, (stops_for, work, until)) = app.wait.now.last_key_value()?;
            let (stops_for, work, until) = (*stops_for, work.clone(), *until);
            Some(Waiting { id: id.clone(), name: name(id), stops_for, work, until, keeps: true })
        }).collect();
        all.extend(finishing.into_iter().map(|(id, until)| {
            let stops_for = apps.get(&id).and_then(|a| a.wait.last).unwrap_or(StopsFor::Stop);
            Waiting { name: name(&id), id, stops_for, work: Vec::new(), until, keeps: false }
        }));
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all
    }
}

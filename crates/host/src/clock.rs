//! Calls each worker's `scheduled()` when its expressions say so. It goes by the time of day and not by how long
//! it has waited, so a computer that slept is no trouble. What ran last and what comes next are in a file with
//! the app's data, which is how a run that was missed is noticed.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::{App, Missed};
use crate::cron::Cron;

const FILE: &str = "schedules.json";
/// How late a run can be and still count as on time.
const ON_TIME: i64 = 60_000;
/// How often a run that failed is tried again, and how long after the first. Each pause is twice the one before.
const RETRIES: u32 = 6;
const PAUSE: i64 = 2_000;

/// Milliseconds since 1970.
pub(crate) fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// How a run went.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ran {
    /// The time that it was for.
    pub scheduled: i64,
    pub started: i64,
    pub ended: i64,
    /// Why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
    /// How many times it was tried.
    pub tries: u32,
}

/// A schedule, as whoever shows it needs it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    pub worker: String,
    pub cron: String,
    /// When it runs next. Nothing while the app is stopped.
    pub next: Option<i64>,
    pub running: bool,
    pub last: Option<Ran>,
}

/// What's in the file about one schedule.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Kept {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    next: Option<i64>,
    /// The time that a run is for which hasn't ended yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owed: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last: Option<Ran>,
}

fn key(worker: &str, cron: &str) -> String {
    format!("{worker}: {cron}")
}

fn read(state: &Path) -> BTreeMap<String, Kept> {
    fs::read(state.join(FILE)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

/// One more try at something that failed.
#[derive(Debug, Clone, PartialEq)]
struct Retry {
    at: i64,
    scheduled: i64,
    tries: u32,
}

struct Schedule {
    worker: String,
    text: String,
    cron: Cron,
    missed: Missed,
    next: i64,
    retry: Option<Retry>,
    /// The run that's going on.
    run: Option<Run>,
    last: Option<Ran>,
}

/// A run to start.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Run {
    pub app: String,
    pub worker: String,
    pub cron: String,
    pub scheduled: i64,
    pub started: i64,
    tries: u32,
    /// Someone asked for it, so a failure is theirs to see and isn't tried again.
    by_hand: bool,
}

impl Schedule {
    fn new(worker: &str, text: &str, missed: Missed, kept: Option<Kept>, now: i64) -> Option<Self> {
        let cron = Cron::parse(text).ok()?;
        let Kept { next, owed, last } = kept.unwrap_or_default();
        let next = next.or_else(|| cron.next(now))?;
        // The app stopped in the middle of this one.
        let retry = owed.filter(|_| missed == Missed::Run).map(|scheduled| Retry { at: now, scheduled, tries: 0 });
        Some(Self { worker: worker.to_owned(), text: text.to_owned(), cron, missed, next, retry, run: None, last })
    }

    /// The time and the try of the run that should start now, if one should.
    fn due(&mut self, now: i64) -> Option<(i64, u32)> {
        if self.run.is_some() {
            return None;
        }
        if self.next <= now {
            self.retry = None;
            let latest = self.cron.last(now).unwrap_or(self.next).max(self.next);
            self.next = self.cron.next(now)?;
            return (now - latest < ON_TIME || self.missed == Missed::Run).then_some((latest, 1));
        }
        let retry = self.retry.take_if(|r| r.at <= now)?;
        Some((retry.scheduled, retry.tries + 1))
    }

    /// When there may be something to do.
    fn wakes(&self) -> i64 {
        if self.run.is_some() { i64::MAX } else { self.retry.as_ref().map_or(self.next, |r| r.at.min(self.next)) }
    }

    fn ended(&mut self, run: &Run, now: i64, failed: Option<String>, again: bool) {
        self.run = None;
        // What came due while this one ran is skipped.
        if self.next <= now {
            self.next = self.cron.next(now).unwrap_or(self.next);
        }
        let at = now + (PAUSE << run.tries.saturating_sub(1).min(RETRIES));
        if failed.is_some() && again && !run.by_hand && run.tries <= RETRIES && at < self.next {
            self.retry = Some(Retry { at, scheduled: run.scheduled, tries: run.tries });
        }
        self.last = Some(Ran { scheduled: run.scheduled, started: run.started, ended: now, failed, tries: run.tries });
    }

    fn kept(&self) -> Kept {
        Kept { next: Some(self.next), owed: self.run.as_ref().map(|r| r.scheduled).or(self.retry.as_ref().map(|r| r.scheduled)), last: self.last.clone() }
    }
}

struct Timetable {
    state: PathBuf,
    all: Vec<Schedule>,
}

impl Timetable {
    /// What can't be saved is only known until the app stops.
    fn save(&self) {
        let kept: BTreeMap<_, _> = self.all.iter().map(|s| (key(&s.worker, &s.text), s.kept())).collect();
        let temp = self.state.join(format!("{FILE}.tmp"));
        if let Ok(text) = serde_json::to_vec_pretty(&kept)
            && fs::write(&temp, text).is_ok()
        {
            let _ = fs::rename(&temp, self.state.join(FILE));
        }
    }
}

/// The schedules of every app that runs.
#[derive(Default)]
pub(crate) struct Clock(Mutex<HashMap<String, Timetable>>);

impl Clock {
    /// Goes by an app's schedules from now on.
    pub fn follow(&self, app: &App, state: &Path, now: i64) {
        if app.workers.values().all(|w| w.schedules.is_empty()) {
            return;
        }
        let mut kept = read(state);
        let all = app.workers.iter().flat_map(|(name, w)| w.schedules.iter().map(move |s| (name, s)));
        let all = all.filter_map(|(name, s)| Schedule::new(name, &s.cron, s.missed, kept.remove(&key(name, &s.cron)), now)).collect();
        let table = Timetable { state: state.to_owned(), all };
        table.save();
        self.0.lock().unwrap().insert(app.id.clone(), table);
    }

    /// Lets go of an app that stopped. What was running is owed.
    pub fn leave(&self, app: &str) {
        self.0.lock().unwrap().remove(app);
    }

    /// What should start now, and when to look again.
    pub fn due(&self, now: i64) -> (Vec<Run>, i64) {
        let (mut runs, mut wake) = (Vec::new(), i64::MAX);
        for (app, table) in self.0.lock().unwrap().iter_mut() {
            let before = runs.len();
            let mut moved = false;
            for s in &mut table.all {
                let next = s.next;
                if let Some((scheduled, tries)) = s.due(now) {
                    let run = Run { app: app.clone(), worker: s.worker.clone(), cron: s.text.clone(), scheduled, started: now, tries, by_hand: false };
                    s.run = Some(run.clone());
                    runs.push(run);
                }
                moved |= s.next != next;
                wake = wake.min(s.wakes());
            }
            if moved || runs.len() > before {
                table.save();
            }
        }
        (runs, wake)
    }

    /// Runs one now, whatever the time.
    pub fn by_hand(&self, app: &str, worker: &str, cron: &str, now: i64) -> Result<Run, String> {
        let mut all = self.0.lock().unwrap();
        let table = all.get_mut(app).ok_or("start the app first")?;
        let s = table.all.iter_mut().find(|s| s.worker == worker && s.text == cron).ok_or("the app that runs doesn't have this schedule. Restart it after a change")?;
        if s.run.is_some() {
            return Err("it runs already".into());
        }
        let run = Run { app: app.to_owned(), worker: worker.to_owned(), cron: cron.to_owned(), scheduled: now, started: now, tries: 1, by_hand: true };
        s.run = Some(run.clone());
        Ok(run)
    }

    /// Notes how a run went. Gives back in how many milliseconds it's tried again, if it is.
    pub fn ended(&self, run: &Run, now: i64, failed: Option<String>, again: bool) -> Option<i64> {
        let mut all = self.0.lock().unwrap();
        let table = all.get_mut(&run.app)?;
        // The app may have been started again since.
        let s = table.all.iter_mut().find(|s| s.run.as_ref() == Some(run))?;
        s.ended(run, now, failed, again);
        let again = s.retry.as_ref().map(|r| r.at - now);
        table.save();
        again
    }

    /// The schedules of an app that runs, or of one that doesn't from its file.
    pub fn show(&self, app: &App, state: &Path) -> Vec<Shown> {
        if let Some(table) = self.0.lock().unwrap().get(&app.id) {
            let show = |s: &Schedule| Shown { worker: s.worker.clone(), cron: s.text.clone(), next: Some(s.wakes()).filter(|t| *t != i64::MAX), running: s.run.is_some(), last: s.last.clone() };
            return table.all.iter().map(show).collect();
        }
        let mut kept = read(state);
        let all = app.workers.iter().flat_map(|(name, w)| w.schedules.iter().map(move |s| (name, &s.cron)));
        all.map(|(name, cron)| Shown { worker: name.clone(), cron: cron.clone(), next: None, running: false, last: kept.remove(&key(name, cron)).and_then(|k| k.last) }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;
    fn hourly(missed: Missed, kept: Option<Kept>, now: i64) -> Schedule {
        Schedule::new("web", "0 * * * *", missed, kept, now).unwrap()
    }
    fn run(scheduled: i64, tries: u32) -> Run {
        Run { app: "a".into(), worker: "web".into(), cron: "0 * * * *".into(), scheduled, started: scheduled, tries, by_hand: false }
    }

    #[test]
    fn a_run_comes_once_and_on_time() {
        let mut s = hourly(Missed::Skip, None, HOUR + 5);
        assert_eq!((s.due(2 * HOUR - 1), s.due(2 * HOUR + 400), s.due(2 * HOUR + 500)), (None, Some((2 * HOUR, 1)), None));
        assert_eq!(s.next, 3 * HOUR);
    }

    #[test]
    fn several_missed_runs_become_one_or_none() {
        for (missed, expected) in [(Missed::Run, Some((9 * HOUR, 1))), (Missed::Skip, None)] {
            let kept = Kept { next: Some(3 * HOUR), ..Kept::default() };
            let mut s = hourly(missed, Some(kept), 9 * HOUR + HOUR / 2);
            assert_eq!(s.due(9 * HOUR + HOUR / 2), expected);
            assert_eq!(s.next, 10 * HOUR);
        }
        // Back just in time for the last of them.
        let mut s = hourly(Missed::Skip, Some(Kept { next: Some(3 * HOUR), ..Kept::default() }), 9 * HOUR);
        assert_eq!(s.due(9 * HOUR + 1000), Some((9 * HOUR, 1)));
    }

    #[test]
    fn a_failure_is_tried_again_until_the_next_run() {
        let mut s = hourly(Missed::Run, None, HOUR);
        let (mut now, mut tries) = (2 * HOUR, 0);
        while let Some((scheduled, n)) = s.due(now) {
            assert_eq!((scheduled, n), (2 * HOUR, tries + 1));
            tries = n;
            s.run = Some(run(scheduled, n));
            s.ended(&run(scheduled, n), now, Some("no".into()), true);
            now = s.retry.as_ref().map_or(now, |r| r.at);
        }
        assert_eq!((tries, now - 2 * HOUR), (1 + RETRIES, PAUSE * 63));
        // And not at all when the worker said so, or when the next run is sooner.
        for (again, at) in [(false, 3 * HOUR), (true, 4 * HOUR - 1000)] {
            s.ended(&run(3 * HOUR, 1), at, Some("no".into()), again);
            assert_eq!(s.retry, None);
        }
    }

    #[test]
    fn a_run_that_was_cut_short_is_owed() {
        let mut s = hourly(Missed::Run, None, HOUR);
        let (scheduled, tries) = s.due(2 * HOUR).unwrap();
        s.run = Some(run(scheduled, tries));
        assert_eq!(hourly(Missed::Run, Some(s.kept()), 2 * HOUR + 9).due(2 * HOUR + 9), Some((2 * HOUR, 1)));
        assert_eq!(hourly(Missed::Skip, Some(s.kept()), 2 * HOUR + 9).due(2 * HOUR + 9), None);
    }

    #[test]
    fn what_comes_due_during_a_run_is_skipped() {
        let mut s = hourly(Missed::Run, None, HOUR);
        s.due(2 * HOUR);
        s.run = Some(run(2 * HOUR, 1));
        assert_eq!(s.due(3 * HOUR), None);
        s.ended(&run(2 * HOUR, 1), 4 * HOUR + 5, None, true);
        assert_eq!((s.due(4 * HOUR + 6), s.next), (None, 5 * HOUR));
    }
}

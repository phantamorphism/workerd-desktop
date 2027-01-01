//! Keeps copies of an app's data somewhere else, and puts one back together.
//!
//! [`take`] reads the data of an app, also while it runs: what it can before it asks for the app to be held still,
//! and only what changed since while it is. [`Copies`] keeps that in a [`Place`], in pieces named by what's in them,
//! so a piece that's there already isn't sent again.

mod bucket;
mod copies;
mod database;
mod live;
mod place;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub use bucket::{At, Bucket, Keys};
pub use copies::{About, Copies, Copy, Item, Manifest, Saved, What, Why, surplus};
pub use database::count_on;
pub use live::{Seen, Taken, take};
pub use place::{Folder, Place};

pub type Answer<T> = Result<T, String>;

/// How far something is that takes a while, and a way to end it.
#[derive(Debug, Default)]
pub struct Work {
    stop: AtomicBool,
    done: AtomicU64,
    total: AtomicU64,
}

impl Work {
    /// Has it end at the next piece.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// How many bytes are done, and how many there are in all once that's known.
    pub fn far(&self) -> (u64, u64) {
        (self.done.load(Ordering::Relaxed), self.total.load(Ordering::Relaxed))
    }

    fn expect(&self, bytes: u64) {
        self.done.store(0, Ordering::Relaxed);
        self.total.store(bytes, Ordering::Relaxed);
    }

    fn did(&self, bytes: u64) {
        self.done.fetch_add(bytes, Ordering::Relaxed);
    }

    fn go_on(&self) -> Answer<()> {
        if self.stopped() { Err("it was stopped".into()) } else { Ok(()) }
    }
}

fn at(path: &std::path::Path) -> impl FnOnce(std::io::Error) -> String {
    move |e| format!("{}: {e}", path.display())
}

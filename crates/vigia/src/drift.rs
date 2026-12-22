//! How far the pane's branch is from its upstream, counted off the loop thread.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use vigia_core::{AHEAD_CAP, Drift, Worktree};

/// How long after the last write the refs are read once more. inotify watches a
/// new folder only after it exists, so the ref written into it sends no event.
const REREAD_AFTER: Duration = Duration::from_millis(100);

/// The last count, shared with the thread that takes it.
#[derive(Clone, Default)]
pub struct Drifts(Arc<Mutex<Option<Drift>>>);

/// Asks for another count. The counting thread ends when the last one is dropped.
#[derive(Clone)]
pub struct Recount(Sender<()>);

impl Recount {
    /// Say that a ref may have moved.
    pub fn ask(&self) {
        let _ = self.0.send(());
    }
}

impl Drifts {
    /// Count `workdir`'s branch on a thread of its own each time [`Recount::ask`]
    /// asks. `wake` is called only when what the header draws of it changed.
    #[must_use]
    pub fn start(workdir: PathBuf, wake: impl Fn() + Send + 'static) -> (Self, Recount) {
        let (asks, asked) = mpsc::channel();
        let held = Self::default();
        let shared = held.clone();
        let _ = std::thread::Builder::new()
            .name("vigia-drift".to_owned())
            .spawn(move || count_asked(&workdir, &asked, &shared, &wake));
        (held, Recount(asks))
    }

    /// The last count, or `None` before the first and with nothing to count
    /// against.
    #[must_use]
    pub fn current(&self) -> Option<Drift> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

fn count_asked(workdir: &Path, asked: &Receiver<()>, held: &Drifts, wake: &dyn Fn()) {
    let count = || {
        let was = held.current();
        // Opened for one count, or the packs a long history maps stay in memory.
        let now = Worktree::discover(workdir)
            .ok()
            .and_then(|worktree| worktree.drift(was.as_ref()));
        let moved = drawn(was.as_ref()) != drawn(now.as_ref());
        *held.0.lock().unwrap_or_else(PoisonError::into_inner) = now;
        if moved {
            wake();
        }
    };
    while asked.recv().is_ok() {
        loop {
            while asked.try_recv().is_ok() {}
            count();
            if asked.recv_timeout(REREAD_AFTER).is_err() {
                break;
            }
        }
        count();
    }
}

/// What the header draws of `drift`: nothing when it is level.
fn drawn(drift: Option<&Drift>) -> Option<(&str, u32, u32)> {
    drift.filter(|drift| !drift.is_level()).map(|drift| {
        // Every count past the cap draws alike.
        let shown = |count: u32| count.min(AHEAD_CAP + 1);
        (
            drift.branch.as_str(),
            shown(drift.ahead),
            shown(drift.behind),
        )
    })
}

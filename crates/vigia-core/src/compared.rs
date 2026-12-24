//! Files past [`READ_BY_WALK`] whose length is the one the index holds, so that
//! only their bytes say whether they changed.
//!
//! With a worker to read them the walk reads none itself: it answers from the
//! last read of that version, or from its `stat` until the worker has read it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use crate::change::PathKey;
use crate::frame::{Fingerprint, SETTLE_MARGIN, settled};

/// The size up to which the walk reads such a file itself, in about 1ms.
pub(crate) const READ_BY_WALK: u64 = 1024 * 1024;

/// One version of a file, against one version of its index entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Version {
    pub(crate) print: Fingerprint,
    /// The blob the index holds.
    pub(crate) id: gix::ObjectId,
    /// How git would store the file, as `Filter::storing` has it.
    pub(crate) stored: u64,
    /// How often the configuration was loaded, which `stored` does not say.
    pub(crate) config: u64,
}

/// What a read of one version found.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Verdict {
    version: Version,
    changed: bool,
    /// Whether the version's print proves the bytes that were read.
    settled: bool,
}

impl Verdict {
    /// Of a read that began at `started` and ended with the file at the same print.
    pub(crate) fn new(version: Version, changed: bool, started: SystemTime) -> Self {
        Self {
            version,
            changed,
            settled: settled(version.print.settles_from(), started),
        }
    }

    /// Whether the settle margin ended while the file was being read.
    fn overtaken(self, now: SystemTime) -> bool {
        !self.settled && settled(self.version.print.settles_from(), now)
    }
}

pub(crate) type Verdicts = HashMap<PathKey, Verdict>;

/// A version for the worker to read.
#[derive(Debug, Clone)]
pub(crate) struct Unread {
    pub(crate) key: PathKey,
    pub(crate) version: Version,
    /// Whether the walk listed the file as changed meanwhile.
    pub(crate) listed: bool,
}

impl Unread {
    pub(crate) fn same_version(&self, other: &Self) -> bool {
        self.key == other.key && self.version == other.version
    }
}

/// One [`Unread`], read.
pub(crate) struct Compared {
    pub(crate) unread: Unread,
    /// `None` where the file moved under the read, which an event follows, or
    /// could not be read, which the next walk tries again.
    pub(crate) verdict: Option<Verdict>,
}

impl Compared {
    /// Whether the pane should walk again: the file is not what the walk listed
    /// it as, or has to be read once more and no wake is set for it.
    pub(crate) fn walk_due(&self) -> bool {
        self.verdict.is_some_and(|verdict| {
            verdict.changed != self.unread.listed || verdict.overtaken(SystemTime::now())
        })
    }
}

/// What one walk met.
#[derive(Default)]
pub(crate) struct Met {
    /// The verdicts still of use: a file the walk did not ask about has none.
    pub(crate) verdicts: Verdicts,
    pub(crate) unread: Vec<Unread>,
    /// When the last file read inside the settle margin leaves it.
    pub(crate) settles: Option<SystemTime>,
}

/// One walk's comparisons, shared by its threads.
#[derive(Default)]
pub(crate) struct Comparing {
    /// Whether a worker reads what no verdict covers.
    aside: bool,
    /// As [`Version::config`].
    pub(crate) config: u64,
    known: Arc<Verdicts>,
    met: Mutex<Met>,
}

impl Comparing {
    pub(crate) fn new(aside: bool, config: u64, known: Arc<Verdicts>) -> Self {
        Self {
            aside,
            config,
            known,
            met: Mutex::default(),
        }
    }

    /// Whether `version` of `key` changed, or `None` where the walk has to read
    /// it. `clean` is whether its `stat` is the one the index holds.
    pub(crate) fn answer(&self, key: &[u8], version: Version, clean: bool) -> Option<bool> {
        // Read as git stored it before, which is still the best guess.
        let held = self
            .known
            .get(key)
            .filter(|held| (held.version.print, held.version.id) == (version.print, version.id));
        let now = SystemTime::now();
        // A read inside the margin is made again once, after it.
        let settling = settling(version.print, now);
        let stands = held
            .is_some_and(|held| held.version == version && (held.settled || settling.is_some()));
        if !stands && !self.aside {
            return None;
        }
        // Every file is in doubt just after a checkout, and none has changed.
        let changed = held.map_or(!clean, |held| held.changed);
        let mut met = self.met();
        if let Some(held) = held {
            met.verdicts.insert(Box::from(key), *held);
        }
        if !stands {
            met.unread.push(Unread {
                key: Box::from(key),
                version,
                listed: changed,
            });
        }
        met.settles = met.settles.max(settling);
        Some(changed)
    }

    /// Keep what the walk read itself.
    pub(crate) fn learn(&self, key: &[u8], verdict: Verdict) {
        let mut met = self.met();
        let print = verdict.version.print;
        // Though the margin ended meanwhile, which is a wake at once.
        if !verdict.settled && !print.ahead_of(SystemTime::now()) {
            met.settles = met
                .settles
                .max(print.settles_from().checked_add(SETTLE_MARGIN));
        }
        met.verdicts.insert(Box::from(key), verdict);
    }

    pub(crate) fn take(&self) -> Met {
        std::mem::take(&mut self.met())
    }

    fn met(&self) -> MutexGuard<'_, Met> {
        self.met.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// When a file at `print` leaves the settle margin, if `now` is inside it.
fn settling(print: Fingerprint, now: SystemTime) -> Option<SystemTime> {
    let from = print.settles_from();
    if print.ahead_of(now) || settled(from, now) {
        return None;
    }
    from.checked_add(SETTLE_MARGIN)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::frame::WalkStat;

    const KEY: &[u8] = b"large";

    /// A version written `ago`.
    fn version(ago: Duration, config: u64) -> Version {
        let at = SystemTime::now() - ago;
        Version {
            print: WalkStat::new(1, at, at).print(),
            id: gix::ObjectId::null(gix::hash::Kind::Sha1),
            stored: 0,
            config,
        }
    }

    fn walk(known: Verdict, now: Version) -> (Option<bool>, Met) {
        let known = Arc::new(HashMap::from([(Box::from(KEY), known)]));
        let comparing = Comparing::new(true, now.config, known);
        (comparing.answer(KEY, now, true), comparing.take())
    }

    /// A write in the same instant as a read leaves the same `stat`, so the read
    /// counts until the margin ends and is made again then.
    #[test]
    fn margin_reads_again() {
        let young = version(Duration::from_secs(1), 0);
        let read = Verdict::new(young, true, SystemTime::now());
        let (listed, met) = walk(read, young);
        assert_eq!(listed, Some(true));
        assert!(met.unread.is_empty(), "read twice inside the margin");
        assert!(met.settles.is_some(), "no wake to read it again");

        let old = version(Duration::from_secs(10), 0);
        let early = SystemTime::now() - Duration::from_secs(9);
        let (listed, met) = walk(Verdict::new(old, true, early), old);
        assert_eq!(listed, Some(true));
        assert_eq!(met.unread.len(), 1, "never read again");

        let (_, met) = walk(Verdict::new(old, true, SystemTime::now()), old);
        assert!(met.unread.is_empty(), "a settled version read again");
    }

    /// A read that outlives the margin is made again though it agrees.
    #[test]
    fn overtaken_read_walks() {
        let old = version(Duration::from_secs(10), 0);
        let read = |started| Compared {
            unread: Unread {
                key: Box::from(KEY),
                version: old,
                listed: true,
            },
            verdict: Some(Verdict::new(old, true, started)),
        };
        assert!(read(SystemTime::now() - Duration::from_secs(9)).walk_due());
        assert!(!read(SystemTime::now()).walk_due());
    }

    /// The old answer stands on the list while a new configuration is read under.
    #[test]
    fn config_reads_again() {
        let read = Verdict::new(version(Duration::from_secs(10), 0), true, SystemTime::now());
        let now = Version {
            config: 1,
            ..read.version
        };
        let (listed, met) = walk(read, now);
        assert_eq!(listed, Some(true));
        assert_eq!(met.unread.len(), 1);
    }
}

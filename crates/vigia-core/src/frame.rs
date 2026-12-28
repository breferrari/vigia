//! The frame path: I2a.

use std::any::Any;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::breadth::{Breadths, Gauge};
use crate::change::{ChangeKind, FileChange, Origin, PathKey, Side};
use crate::compared::Compared;
use crate::error::Result;
use crate::hidden::Hidden;
use crate::hunk::{FileDiff, FileSpan, Freshness, Outline};
use crate::rediff::{
    Answer, Ask, Asked, Counts, DRAWN_SHARE, Found, HANDED_BYTES, HANDED_WAIT, Images, Rediff, Want,
};
use crate::standing::Standing;
use crate::watch::Named;
use crate::worktree::{ChangeOptions, Worktree};

/// What a [`Frame`] has done since it was created.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameStats {
    /// Diffs computed from content.
    #[doc(hidden)]
    pub computed: u64,
    /// Diffs served unchanged from an earlier frame.
    #[doc(hidden)]
    pub reused: u64,
    /// Files counted by [`Frame::height`] without their text being built.
    #[doc(hidden)]
    pub measured: u64,
    /// Large files the worker read to say whether they changed.
    #[doc(hidden)]
    pub compared: u64,
    /// Bytes compared by computed diffs.
    #[doc(hidden)]
    pub bytes: u64,
    /// Bytes read by [`Frame::height`] to count files it did not diff.
    #[doc(hidden)]
    pub measured_bytes: u64,
    /// `stat` calls made, either to record a fingerprint or to check one.
    #[doc(hidden)]
    pub probes: u64,
    /// Cached diffs dropped because their path stopped being changed.
    #[doc(hidden)]
    pub evicted: u64,
    /// Heights kept from an earlier read because their file moved inside the
    /// settle margin, each to be read again once it settles.
    #[doc(hidden)]
    pub deferred: u64,
    /// Values [`Frame::diff_with`] derived from a diff, each once per diff.
    #[doc(hidden)]
    pub derived: u64,
    /// Bytes read on the frame path to score binaries as renames.
    #[doc(hidden)]
    pub paired_bytes: u64,
    /// Rename pairs scored on the frame path.
    #[doc(hidden)]
    pub pairs_scored: u64,
    /// Rename sides read on the frame path, a header, a head or a whole side.
    #[doc(hidden)]
    pub side_reads: u64,
    /// Status walks: each [`Frame::advance`] that ran.
    pub walks: u64,
    /// Files given to the worker to diff or count.
    #[doc(hidden)]
    pub handed: u64,
    /// Answers from the worker dropped because the file or the comparison had
    /// moved since.
    #[doc(hidden)]
    pub dropped: u64,
}

/// A working-tree fingerprint that costs no read: size, modification time and
/// change time, from one `stat` on Unix and one handle on Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fingerprint {
    len: u64,
    mtime: SystemTime,
    /// The inode's change time, or NTFS's `ChangeTime`, which a write that
    /// restores `mtime` still moves. `mtime` where there is none.
    changed: SystemTime,
    /// Whether the file may have a second name. Read on Windows alone, where a
    /// folder listing misses a write made through one.
    linked: bool,
}

/// The `stat` a changed file came with: the status walk's, or on Windows its entry
/// in a folder listing, which can lag the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WalkStat {
    len: u64,
    mtime: SystemTime,
    /// The change time on Unix, and on Windows the creation time, as git has it.
    ctime: SystemTime,
}

impl WalkStat {
    pub(crate) fn new(len: u32, mtime: SystemTime, ctime: SystemTime) -> Self {
        Self {
            len: u64::from(len),
            mtime,
            ctime,
        }
    }

    fn listed(meta: &std::fs::Metadata) -> Option<Self> {
        let mtime = meta.modified().ok()?;
        Some(Self {
            len: meta.len(),
            mtime,
            ctime: meta.created().unwrap_or(mtime),
        })
    }

    /// The file's fingerprint, where `ctime` is its change time.
    pub(crate) fn print(self) -> Fingerprint {
        Fingerprint {
            len: self.len,
            mtime: self.mtime,
            changed: self.ctime,
            linked: false,
        }
    }

    /// `held` when nothing here says the file moved since, where `ctime` is not
    /// its change time. A listing misses a write through a second name.
    fn confirms(self, held: Fingerprint) -> Option<Fingerprint> {
        (!held.linked && (held.len, held.mtime) == (self.len, self.mtime)).then_some(held)
    }
}

/// How many changed files a tick looks at in turn, where the walk's `stat` has no
/// change time.
const ROUND_FILES: usize = 16;

/// How many files [`Rounds`] keeps looking at on every tick.
const BEHIND_FILES: usize = 64;

/// The files a tick looks at though nothing named them, since Windows sends no
/// event for a write to a file held open, and lists its old length and time.
#[derive(Debug, Default)]
struct Rounds {
    /// The file whose turn came last. The next turn takes the paths after it.
    last: Option<String>,
    /// Files the listing was behind on, which something holds open, the one seen
    /// so longest ago first. They stay while they are changed and newer ones leave
    /// room. A look brings the listing up to date, and Windows sends an event for
    /// that, so neither agreeing once nor an event says the file was closed.
    behind: VecDeque<String>,
}

impl Rounds {
    /// The places in `files` this tick looks at.
    fn pick(&mut self, files: &[FileChange]) -> Vec<usize> {
        // One with no `stat` from the walk is looked at on every tick anyway.
        let undecided = |at: &usize| files[*at].walked.is_some();
        let behind: HashSet<&str> = self.behind.iter().map(String::as_str).collect();
        let mut picked: Vec<usize> = if behind.is_empty() {
            Vec::new()
        } else {
            (0..files.len())
                .filter(|at| behind.contains(&*files[*at].path))
                .collect()
        };
        // By path and not by place, since files come and go between turns.
        let turn = |at: usize| {
            let path = &*files[at].path;
            (self.last.as_deref().is_some_and(|last| path <= last), path)
        };
        let mut turns: Vec<usize> = (0..files.len())
            .filter(undecided)
            .filter(|at| !behind.contains(&*files[*at].path))
            .collect();
        if turns.len() > ROUND_FILES {
            turns.select_nth_unstable_by(ROUND_FILES - 1, |a, b| turn(*a).cmp(&turn(*b)));
            turns.truncate(ROUND_FILES);
        }
        let last = turns.iter().max_by(|a, b| turn(**a).cmp(&turn(**b)));
        let last = last.map(|at| files[*at].path.clone());
        let kept: HashSet<&str> = picked.iter().map(|at| &*files[*at].path).collect();
        self.behind.retain(|path| kept.contains(&**path));
        self.last = last;
        picked.extend(turns);
        picked
    }

    /// Take a file's `own` stat. Where the walk's says otherwise the file is held
    /// open, and is looked at on every tick from now on.
    fn saw(&mut self, change: &FileChange, own: Option<Fingerprint>) {
        let (Some(own), Some(walked)) = (own, change.walked) else {
            return;
        };
        if (own.len, own.mtime) == (walked.len, walked.mtime) {
            return;
        }
        self.behind.retain(|path| *path != change.path);
        if self.behind.len() == BEHIND_FILES {
            self.behind.pop_front();
        }
        self.behind.push_back(change.path.clone());
    }
}

impl Fingerprint {
    /// The file's length.
    pub(crate) fn len(self) -> u64 {
        self.len
    }

    /// The later of the modification and change times. A file settles from
    /// this moment.
    pub(crate) fn settles_from(self) -> SystemTime {
        self.mtime.max(self.changed)
    }

    /// Whether the file is stamped later than `now`, which no wait can settle.
    pub(crate) fn ahead_of(self, now: SystemTime) -> bool {
        now < self.settles_from()
    }
}

/// Whether a config at `now` asks for a reload over the one loaded at `loaded`.
/// Missing or empty is a writer between two steps, not a config.
pub(crate) fn config_moved(now: Option<Fingerprint>, loaded: Option<Fingerprint>) -> bool {
    now != loaded && now.is_some_and(|print| print.len > 0)
}

/// A fingerprint taken after a read, plus whether it may be trusted as one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Observed {
    print: Fingerprint,
    /// True when the granule `print.settles_from()` falls in had already closed before the
    /// read began. That, and not merely a modification time in the past, is what makes
    /// an unchanged fingerprint proof of unchanged bytes.
    settled: bool,
}

/// How far in the past a modification time has to sit before it identifies the
/// bytes that were read.
pub(crate) const SETTLE_MARGIN: Duration = Duration::from_secs(2);

/// The fingerprint a read that began at `read_started` leaves behind.
fn observe(
    stats: &mut FrameStats,
    ahead: &mut u64,
    path: &Path,
    read_started: SystemTime,
) -> Option<Observed> {
    stats.probes += 1;
    let print = fingerprint(path)?;
    // The clock after the stat, so a write that raced the read is not counted.
    *ahead += u64::from(print.ahead_of(SystemTime::now()));
    Some(Observed {
        print,
        settled: settled(print.settles_from(), read_started),
    })
}

/// Put the settle wake at `until` or later, when the last of a burst settles.
fn no_earlier(at: &mut Option<SystemTime>, until: SystemTime) {
    *at = Some(at.map_or(until, |at| at.max(until)));
}

/// Whether a file stamped at `stamp`, observed by a read starting at `read_started`,
/// identifies the bytes that read returned.
pub(crate) fn settled(stamp: SystemTime, read_started: SystemTime) -> bool {
    // Subtraction rather than addition on purpose: adding the margin to it
    // needs an overflow arm no filesystem can reach, where a future stamp
    // is an `Err` and reachable.
    read_started
        .duration_since(stamp)
        .is_ok_and(|gap| gap >= SETTLE_MARGIN)
}

/// What a cached artefact was taken under, and therefore what proves it is still
/// true.
#[derive(Clone)]
struct Taken {
    kind: ChangeKind,
    before: Option<gix::ObjectId>,
    /// The right-hand side this artefact was computed from.
    after: Option<Side>,
    /// The working-tree side as it was when the content was read. `None` when
    /// this artefact has no working-tree side, or when it could not be
    /// fingerprinted.
    worktree: Option<Observed>,
    /// LFS objects a side was missing, any of which arriving changes the diff.
    awaiting: Vec<PathBuf>,
}

impl Taken {
    /// The evidence a change carries, plus what a read observed of its
    /// working-tree side.
    fn of(change: &FileChange, worktree: Option<Observed>, awaiting: Vec<PathBuf>) -> Self {
        Self {
            kind: change.kind.clone(),
            before: change.before,
            after: change.after,
            worktree,
            awaiting,
        }
    }

    /// Whether an object a side was missing is there now, counting each `stat`.
    fn arrived(&self, probes: &mut u64) -> bool {
        self.awaiting.iter().any(|object| {
            *probes += 1;
            object.is_file()
        })
    }
}

/// How long after its walk began a frame with nothing counted may count files
/// itself. The rest of a first paint has to fit beside it.
const OPENING_COUNT: Duration = Duration::from_millis(30);

/// The least such a frame counts for, however long its walk took.
const OPENING_LEAST: Duration = Duration::from_millis(4);

/// How long a later paint counts files never counted before.
const COUNT_SHARE: Duration = Duration::from_millis(8);

/// How long one paint asks the worker for counts to be made again. The rest
/// are asked for by the paint an answer wakes, and stand until then.
const ASK_SHARE: Duration = Duration::from_millis(3);

/// How long a count may go on before the pane has to say so. A word shown for
/// less would only blink.
const SHORT_COUNT: Duration = Duration::from_millis(200);

/// The size past which one file may take the worker longer than [`SHORT_COUNT`].
const SHORT_BYTES: u64 = 4 * 1024 * 1024;

/// How the first counts go. Told once, when the first of them is put off, and
/// kept over every walk until all are in, or the header would change its mind.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Going {
    No,
    /// They should end by then.
    Short(Instant),
    Long,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// As its rows, so a file drawn before its diff would move what is under it.
    Body,
    /// As one row, whatever the diff says.
    List,
}

/// What a paint reads itself of files it never read before.
#[derive(Default)]
struct FirstReads {
    /// When it stops, from the first of them on.
    until: Option<Instant>,
    /// The diffs it read, those read again included, and the time they took.
    made: u32,
    spent: Duration,
    /// First diffs it left the worker, after which it counts nothing new: with
    /// a drawn file uncounted there is no total to show.
    handed: u32,
}

/// Whether `left` more first counts end within [`SHORT_COUNT`], when `made` of
/// them took `spent`.
fn ends_soon(left: usize, made: u32, spent: Duration) -> bool {
    let left = u32::try_from(left).unwrap_or(u32::MAX);
    left == 0 || made > 0 && (spent / made).saturating_mul(left) <= SHORT_COUNT
}

/// The walk's own `stat` of `change`, where that can prove `held`. Not where the
/// watcher named the file since, on a platform that lists files late.
fn walk_print(
    dated: bool,
    change: &FileChange,
    named: bool,
    held: Option<Fingerprint>,
) -> Option<Fingerprint> {
    let walked = change.walked?;
    if dated {
        return Some(walked.print());
    }
    walked.confirms(held.filter(|_| !named)?)
}

/// How many sizes the worker found the frame keeps, at most.
const SIZES_KEPT: usize = 4096;

/// Give each unsized side of `picture` the size `sizes` holds for its stamp,
/// and say whether any was given.
fn apply_sizes(sizes: &HashMap<u64, (u32, u32)>, picture: &mut crate::Picture) -> bool {
    let mut given = false;
    for side in [picture.before.as_mut(), picture.after.as_mut()]
        .into_iter()
        .flatten()
    {
        if !side.sized()
            && let Some(&(width, height)) = sizes.get(&side.stamp)
        {
            (side.width, side.height) = (width, height);
            given = true;
        }
    }
    given
}

/// One cache, split by which run a change came from.
#[derive(Debug)]
pub(crate) struct Cache<T> {
    runs: [HashMap<PathKey, T>; 2],
}

impl<T> Default for Cache<T> {
    fn default() -> Self {
        Self {
            runs: [HashMap::new(), HashMap::new()],
        }
    }
}

impl<T> Cache<T> {
    fn of(origin: Origin) -> usize {
        match origin {
            Origin::Unstaged => 0,
            Origin::Staged => 1,
        }
    }

    pub(crate) fn get(&self, change: &FileChange) -> Option<&T> {
        self.runs[Self::of(change.origin)].get(change.key())
    }

    pub(crate) fn get_mut(&mut self, change: &FileChange) -> Option<&mut T> {
        self.runs[Self::of(change.origin)].get_mut(change.key())
    }

    /// Store `value` for this change, keeping the key the map already owns.
    pub(crate) fn put(&mut self, change: &FileChange, value: T) {
        let run = &mut self.runs[Self::of(change.origin)];
        match run.get_mut(change.key()) {
            Some(slot) => *slot = value,
            None => {
                run.insert(Box::from(change.key()), value);
            }
        }
    }

    pub(crate) fn remove(&mut self, change: &FileChange) -> Option<T> {
        self.runs[Self::of(change.origin)].remove(change.key())
    }

    /// Move this change's entry out of `previous` and into this cache, carrying
    /// the key the old map owns rather than allocating a new one.
    fn migrate(&mut self, previous: &mut Self, change: &FileChange, mut then: impl FnMut(&mut T)) {
        let run = Self::of(change.origin);
        if let Some((path, mut value)) = previous.runs[run].remove_entry(change.key()) {
            then(&mut value);
            self.runs[run].insert(path, value);
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.runs.iter().map(HashMap::len).sum()
    }

    pub(crate) fn clear(&mut self) {
        for run in &mut self.runs {
            run.clear();
        }
    }

    /// Reserved per run from the real split, not halved.
    fn reserve(&mut self, unstaged: usize, staged: usize) {
        self.runs[Self::of(Origin::Unstaged)].reserve(unstaged);
        self.runs[Self::of(Origin::Staged)].reserve(staged);
    }
}

/// One path's diff, with everything needed to know it is still true.
struct Cached {
    /// What proves the diff, or `None` when the comparison it was taken under
    /// is gone. Then it is only drawn until the worker answers.
    taken: Option<Taken>,
    diff: FileDiff,
    /// What [`Frame::diff_with`] derived from `diff`. Kept here rather than in
    /// a cache of its own so it is dropped exactly when the diff is.
    derived: Option<Box<dyn Any + Send + Sync>>,
    /// Whether the worker read this since the last walk. Then it stands until
    /// the next one, or an answer inside the settle margin would be asked for
    /// again by the paint it woke.
    answered: bool,
}

impl Cache<Measured> {
    /// What is held for `change`, which is a file not counted yet where nothing is.
    fn get_or_put(&mut self, change: &FileChange) -> &mut Measured {
        self.runs[Self::of(change.origin)]
            .entry(Box::from(change.key()))
            .or_insert_with(Measured::uncounted)
    }
}

/// One path's height, with everything needed to know it is still true.
struct Measured {
    /// What this span was taken under, or `None` when the read that would have
    /// produced it failed.
    taken: Option<Taken>,
    span: FileSpan,
    /// How wide its rows are, or `None` where nothing measured them.
    breadths: Option<Breadths>,
    /// Its picture, for an image. While the worker reads a new one the last
    /// stands, and with none yet the image counts no rows.
    picture: Option<crate::Picture>,
    /// The walk [`Self::picture`] is to be read after, while it is.
    picture_due: Option<u64>,
    /// Whether the watcher named the file, or [`Rounds`] picked it, since a `stat`
    /// of its own last proved this span, so the walk's cannot.
    named: bool,
    /// Whether this tick has asked about this span: proved it, or deliberately
    /// kept it while its file is inside the settle margin.
    answered: bool,
    /// Whether the worker has its first count.
    put_off: bool,
    /// Whether the file is still to be asked about, by a paint with time for it.
    /// The span stands until then.
    due: bool,
}

impl Measured {
    /// A file not counted yet.
    fn uncounted() -> Self {
        Self {
            taken: None,
            span: FileSpan {
                pending: true,
                ..FileSpan::default()
            },
            breadths: None,
            picture: None,
            picture_due: None,
            named: false,
            answered: false,
            put_off: false,
            due: false,
        }
    }
}

mod listing;
#[cfg(windows)]
mod stat;

/// Fingerprint a working-tree file, or `None` when it cannot be.
pub(crate) fn fingerprint(path: &Path) -> Option<Fingerprint> {
    print_at(path, false)
}

/// Whether `path` fingerprints, for timing the call from a test.
#[doc(hidden)]
pub fn fingerprints(path: &Path) -> bool {
    fingerprint(path).is_some()
}

/// [`fingerprint`] of what a symlink points at.
pub(crate) fn followed_print(path: &Path) -> Option<Fingerprint> {
    print_at(path, true)
}

/// The fingerprint of `path`, or of what it links to when `follow`.
fn print_at(path: &Path, follow: bool) -> Option<Fingerprint> {
    #[cfg(windows)]
    match stat::fingerprint(path, follow) {
        Ok(Some(print)) => return Some(print),
        // `std` would only fail the same open again.
        Err(gone) if gone.kind() == std::io::ErrorKind::NotFound => return None,
        _ => {}
    }
    let meta = if follow {
        std::fs::metadata(path)
    } else {
        std::fs::symlink_metadata(path)
    };
    print_of(&meta.ok()?)
}

fn print_of(meta: &std::fs::Metadata) -> Option<Fingerprint> {
    let mtime = meta.modified().ok()?;
    #[cfg(unix)]
    let changed = {
        use std::os::unix::fs::MetadataExt;
        u64::try_from(meta.ctime())
            .ok()
            .zip(u32::try_from(meta.ctime_nsec()).ok())
            .and_then(|(secs, nanos)| {
                SystemTime::UNIX_EPOCH.checked_add(Duration::new(secs, nanos))
            })
            .unwrap_or(mtime)
    };
    // Windows reads its change time through a handle, and comes here only when
    // it cannot open one.
    #[cfg(not(unix))]
    let changed = mtime;
    Some(Fingerprint {
        len: meta.len(),
        mtime,
        changed,
        // Not known here, and only Windows asks.
        linked: cfg!(windows),
    })
}

/// What a change's own evidence says about an artefact taken under it, before a
/// fingerprint is spent.
enum Provenance {
    /// The kind or a side moved: the artefact describes another comparison.
    Moved,
    /// Computed from the index side alone, so nothing on disk could have gone stale.
    NoWorktree,
    /// The working-tree side has to be asked, and this is what the read observed of
    /// it, or `None` when it could not be fingerprinted then.
    Worktree(Option<Observed>),
}

fn provenance(taken: &Taken, current: &FileChange) -> Provenance {
    // A new blob on either side is a new diff even when the file on disk never
    // moved, and a new kind is a different diff outright.
    if !current.is_between(&taken.kind, taken.before, taken.after) {
        return Provenance::Moved;
    }
    // A removal, a conflict and a type change are computed from the left side
    // alone, so they have no working-tree side that could have gone stale.
    if !current.reads_worktree() {
        return Provenance::NoWorktree;
    }
    Provenance::Worktree(taken.worktree)
}

/// Whether a diff taken from a file still describes the working tree.
fn reusable(
    taken: &Taken,
    current: &FileChange,
    fresh: impl FnOnce() -> Option<Fingerprint>,
) -> bool {
    match provenance(taken, current) {
        Provenance::Moved => false,
        Provenance::NoWorktree => true,
        // Unfingerprintable then is not a failure, and it forbids reuse all the same:
        // the alternative is drawing a diff we cannot vouch for.
        Provenance::Worktree(None) => false,
        // Unfingerprintable now forbids it the same way. An unsettled observation is
        // refused before the stat, so that corner costs one syscall rather than two.
        Provenance::Worktree(Some(observed)) => {
            observed.settled && fresh().is_some_and(|fresh| observed.print == fresh)
        }
    }
}

/// Whether nothing says the file moved since `taken`, settled or not.
fn unmoved(
    taken: &Taken,
    current: &FileChange,
    fresh: impl FnOnce() -> Option<Fingerprint>,
) -> bool {
    match provenance(taken, current) {
        Provenance::Moved => false,
        Provenance::NoWorktree => true,
        Provenance::Worktree(seen) => seen.map(|seen| seen.print) == fresh(),
    }
}

/// What a height taken earlier is worth now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// The file still says what it said, so the height stands.
    Keep,
    /// The file moved inside the settle margin, so the height stands until the
    /// moment it settles, which is carried.
    Wait(SystemTime),
    /// The file moved and has settled, or nothing vouches for it: read it again.
    Remeasure,
}

/// A diff is refused the moment its file moves, because drawing bytes nobody can
/// vouch for is wrong; a height is a proportion, and one two seconds stale costs
/// less than reading every file inside a burst.
fn verdict(
    taken: &Taken,
    current: &FileChange,
    now: SystemTime,
    fresh: impl FnOnce() -> Option<Fingerprint>,
) -> Verdict {
    let observed = match provenance(taken, current) {
        Provenance::Moved | Provenance::Worktree(None) => return Verdict::Remeasure,
        Provenance::NoWorktree => return Verdict::Keep,
        Provenance::Worktree(Some(observed)) => observed,
    };
    let Some(fresh) = fresh() else {
        return Verdict::Remeasure;
    };
    // An unchanged print proves the bytes only if the read that took it began after
    // the file's granule closed; taken earlier, it is read again once it settles.
    if observed.print == fresh && observed.settled {
        return Verdict::Keep;
    }
    // A modification time ahead of the clock never settles, so waiting on it would
    // freeze the height for as long as the skew lasts; it is read, as a diff is.
    if fresh.ahead_of(now) {
        return Verdict::Remeasure;
    }
    if settled(fresh.settles_from(), now) {
        Verdict::Remeasure
    } else {
        Verdict::Wait(
            fresh
                .settles_from()
                .checked_add(SETTLE_MARGIN)
                .unwrap_or(now),
        )
    }
}

/// The working-tree diff, advanced one frame at a time.
///
/// Holds the previous frame's diffs and revalidates them, which is the whole of
/// I2a. Created by [`Worktree::frame`](crate::Worktree::frame).
///
/// ```no_run
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let worktree = vigia_core::Worktree::discover(".")?;
/// let mut frame = worktree.frame();
/// frame.advance()?;
/// for i in 0..frame.files().len() {
///     let (change, diff) = frame.diff(i)?;
///     println!("{:?} {} +{} -{}", change.kind, diff.path, diff.added, diff.removed);
/// }
/// println!("{:?}", frame.stats());
/// # Ok(())
/// # }
/// ```
pub struct Frame<'w> {
    worktree: &'w Worktree,
    files: Vec<FileChange>,
    cached: Cache<Cached>,
    /// How tall every changed file is, once something has asked.
    spans: Cache<Measured>,
    /// The attributes files in the changed set, and what they looked like, as of
    /// the last tick.
    attributes: HashMap<PathKey, Option<Fingerprint>>,
    /// The same for `.git/info/attributes`, which the filter reads from disk.
    info_attributes: Option<Fingerprint>,
    /// The worktree's config reload count as of the last tick.
    reloads: u64,
    /// The failure [`Frame::diff`] last contained, held only so it can be handed
    /// back by reference.
    ///
    /// Deliberately not a cache: everything reachable from the caches is read as
    /// evidence, and a failed read is evidence about nothing.
    failure: Option<FileDiff>,
    /// Whether the staged run is drawn beside the unstaged one.
    staged: bool,
    /// Whether the walks pair moved files.
    renames: bool,
    /// Whether a changed SVG is drawn as pictures rather than diffed as text.
    svg: bool,
    /// What measures how wide each row is, once a pane asked for it.
    gauge: Option<Gauge>,
    /// The sizes the worker found for sides the frame path left unsized, by
    /// their stamp.
    sizes: HashMap<u64, (u32, u32)>,
    /// Where in the history this frame is standing.
    standing: Standing,
    /// Paths the reader asked to keep out of the pane, and how many the last walk
    /// kept out. The count is the frame's because the walk that produced it is
    /// gone by the time the header asks.
    hide: Option<Hidden>,
    hidden: usize,
    /// Where [`Self::files`]'s staged run begins, recorded by the walk that built
    /// it rather than recovered by scanning. See [`Frame::staged_at`].
    staged_at: usize,
    stats: FrameStats,
    /// Reads of a file stamped later than the clock when the read finished.
    ahead: u64,
    /// The moment the last height kept waiting inside the settle margin settles,
    /// for a wake at that moment rather than at the next event.
    settles_at: Option<SystemTime>,
    /// Whether the list is known to be wrong, so the pane should walk at once.
    walk_due: bool,
    /// Whether the last walk left the worker files to read.
    unread: bool,
    /// The worker files are diffed on, or `None` to diff every file here.
    rediff: Option<Rediff>,
    /// Which comparison the caches describe, for telling an answer to an older
    /// one.
    epoch: u64,
    /// What the watcher named since the last walk that ended, or `None` while no
    /// watcher reports here.
    named: Option<Named>,
    rounds: Rounds,
    /// Whether the walk's `stat` has the change time.
    dated: bool,
    /// The paint under way, and how long it may still wait for the worker.
    window: u64,
    open: bool,
    wait_left: Duration,
    /// How long the paint under way may still read files again itself.
    share_left: Duration,
    /// When the last walk began.
    walk_began: Instant,
    first: FirstReads,
    /// When this paint stops asking for counts to be made again, from the first
    /// one asked for on.
    ask_until: Option<Instant>,
    /// [`ASK_SHARE`], or another length in a test.
    ask_share: Duration,
    /// What [`FirstReads::until`] is worked out from, in a test.
    count_share: Option<Duration>,
    /// How long a short count is, in a test, where every one is short.
    short_count: Option<Duration>,
    going: Going,
    /// Whether nothing was counted under this comparison yet.
    opening: bool,
    /// Whether the whole diff was counted once under this comparison.
    known: bool,
    /// Whether this paint asked for a count it has not waited for.
    spans_asked: bool,
    /// Whether an image has a picture to be read, and whether the worker is
    /// reading some.
    pictures_due: bool,
    sizing: bool,
}

/// What a whole run changed, as one answer, because the header draws two parts of
/// it and a partial answer to either is not an answer to the run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Churn {
    /// Lines the working-tree side adds, over every changed file.
    pub added: u32,
    /// Lines the index side loses.
    pub removed: u32,
    /// Changed files sniffed as binary. They have no lines to give, so the total
    /// describes fewer files than the count beside it, and a total that does not
    /// say so is one a reader has no way to distrust.
    pub binary: usize,
}

impl<'w> Frame<'w> {
    pub(crate) fn new(worktree: &'w Worktree) -> Self {
        Self {
            worktree,
            files: Vec::new(),
            cached: Cache::default(),
            spans: Cache::default(),
            attributes: HashMap::new(),
            info_attributes: worktree.filter_prints()[1],
            reloads: worktree.reloads(),
            failure: None,
            staged: false,
            renames: true,
            svg: true,
            gauge: None,
            sizes: HashMap::new(),
            standing: Standing::default(),
            hide: None,
            hidden: 0,
            staged_at: 0,
            stats: FrameStats::default(),
            ahead: 0,
            settles_at: None,
            walk_due: false,
            unread: false,
            rediff: None,
            epoch: 0,
            named: None,
            rounds: Rounds::default(),
            dated: cfg!(unix),
            window: 0,
            open: false,
            wait_left: Duration::ZERO,
            share_left: Duration::ZERO,
            walk_began: Instant::now(),
            first: FirstReads::default(),
            ask_until: None,
            ask_share: ASK_SHARE,
            count_share: None,
            short_count: None,
            going: Going::No,
            opening: true,
            known: false,
            spans_asked: false,
            pictures_due: false,
            sizing: false,
        }
    }

    /// Take what the watcher named since it was last asked, before the walk its
    /// tick brings. A frame told nothing stats every changed file itself where the
    /// walk's own `stat` has no change time, and so does the first walk after this
    /// is first called: a write before the watch was armed was never named.
    pub fn watcher_named(&mut self, named: Named) {
        match &mut self.named {
            Some(kept) => kept.merge(named),
            None => self.named = Some(Named::all()),
        }
    }

    /// Nothing names what moves any more.
    pub fn watch_lost(&mut self) {
        self.named = None;
    }

    /// Diff files past [`HANDED_BYTES`] on `worker`, and any file read before once a
    /// paint has spent its `DRAWN_SHARE`. Until its answer lands, [`Frame::diff`] gives the last diff
    /// marked [`Freshness::Stale`], or one with no hunks marked
    /// [`Freshness::Pending`].
    pub fn hand_to(&mut self, worker: Rediff) {
        self.rediff = Some(worker);
    }

    /// The worker files are diffed on.
    #[doc(hidden)]
    pub fn worker(&self) -> Option<&Rediff> {
        self.rediff.as_ref()
    }

    /// Begin a paint: take what the worker has answered, and allow this paint
    /// its wait. Opening one already open only takes the answers, so a paint
    /// opens once: taken again in the middle, a diff would be drawn at a place
    /// chosen without it.
    ///
    /// # Errors
    ///
    /// The worker met a failure that is not one file's, as [`Frame::diff`].
    pub fn open_window(&mut self) -> Result<()> {
        let Some(worker) = &self.rediff else {
            return Ok(());
        };
        if !std::mem::replace(&mut self.open, true) {
            self.window += 1;
            self.wait_left = HANDED_WAIT;
            self.share_left = DRAWN_SHARE;
            self.first = FirstReads::default();
            self.ask_until = None;
        }
        let (answers, sized) = (worker.take(), worker.take_sized());
        if let Some(sized) = sized {
            self.put_pictures(sized);
        }
        // Not closed: nothing has been drawn, so nothing queued is undrawn yet.
        self.land_all(answers).inspect_err(|_| self.open = false)?;
        if let Some(counts) = self.rediff.as_ref().and_then(Rediff::take_counted) {
            self.land_counts(counts)
                .inspect_err(|_| self.open = false)?;
        }
        if (self.sizing || self.pictures_due) && !self.sizes_aside() {
            self.recount_unsized();
        }
        self.land_compared();
        Ok(())
    }

    /// Take the files read for the last walk. One that is not what the walk
    /// listed it as, or left unread by a worker that ended, is due another walk.
    fn land_compared(&mut self) {
        let Some(worker) = &self.rediff else {
            return;
        };
        // Asked first, or the last answer could land between the two.
        let dead = worker.dead();
        let found = worker.take_compared();
        self.stats.compared += found.len() as u64;
        self.walk_due |= found.iter().any(Compared::walk_due);
        self.walk_due |= dead && std::mem::take(&mut self.unread);
        self.worktree.learn_compared(found);
    }

    /// Hold the pictures the worker read. One the paint has read since stands,
    /// and one counted again is still due.
    fn put_pictures(&mut self, sized: Images) {
        self.sizing = false;
        let mut found = Cache::default();
        for (change, picture) in sized.found {
            found.put(&change.clone(), (change, picture));
        }
        for now in &self.files {
            let Some((asked, mut picture)) = found.remove(now) else {
                continue;
            };
            let held = self.spans.get_mut(now);
            let Some(held) = held.filter(|_| now.same_sides(&asked)) else {
                continue;
            };
            if let Some(picture) = picture.as_mut() {
                apply_sizes(&self.sizes, picture);
            }
            if let Some(due) = held.picture_due {
                held.picture = picture;
                held.picture_due = Some(due).filter(|due| *due > sized.walk);
            }
        }
    }

    /// Count again every image a dead worker left unsized, which reads its size.
    fn recount_unsized(&mut self) {
        self.sizing = false;
        self.pictures_due = false;
        for held in self.spans.runs.iter_mut().flat_map(HashMap::values_mut) {
            if held.picture_due.take().is_some() {
                held.taken = None;
                held.answered = false;
            }
        }
    }

    /// Ask the worker for every picture due, once it has read every count, so
    /// the rows they add arrive once and together.
    fn ask_pictures(&mut self) {
        let (Some(worker), Some(gauge)) = (&self.rediff, self.gauge) else {
            return;
        };
        if !self.pictures_due || self.sizing || worker.counting() {
            return;
        }
        let due = |change: &&FileChange| {
            self.spans
                .get(change)
                .is_some_and(|held| held.picture_due.is_some())
        };
        let left: Vec<_> = self.files.iter().filter(due).cloned().collect();
        self.pictures_due = false;
        // Set though the worker may be gone by now, which the next paint asks.
        self.sizing = !left.is_empty();
        if self.sizing {
            worker.size(Images {
                total: left.len(),
                found: Vec::with_capacity(left.len()),
                left,
                svg: self.svg,
                gauge,
                walk: self.stats.walks,
            });
        }
    }

    /// Whether a paint has begun and not ended.
    #[must_use]
    pub fn window_open(&self) -> bool {
        self.open
    }

    /// End a paint: a diff still queued that it did not ask for is forgotten,
    /// and nothing waits for the worker until the next one.
    pub fn close_window(&mut self) {
        self.ask_pictures();
        self.open = false;
        self.wait_left = Duration::ZERO;
        self.spans_asked = false;
        if let Some(worker) = &self.rediff {
            worker.drop_undrawn(self.window);
        }
    }

    /// Drop every diff and height, because what they were taken under is gone.
    fn forget(&mut self) {
        self.epoch += 1;
        // Credited before the clear, so I3's bound stays observable across it.
        self.stats.evicted += self.cached.len() as u64;
        let old = std::mem::take(&mut self.cached);
        self.spans.clear();
        self.opening = true;
        self.known = false;
        self.going = Going::No;
        self.stop_counts();
        self.free(old);
    }

    /// [`Self::forget`], but a diff with something to draw is kept until it is
    /// read again: its lines are of the same comparison.
    fn expire(&mut self) {
        if self.rediff.is_none() {
            return self.forget();
        }
        self.stop_counts();
        self.epoch += 1;
        let had = self.cached.len();
        let spans = &mut self.spans;
        for (cached, spans) in self.cached.runs.iter_mut().zip(&mut spans.runs) {
            cached.retain(|_, held| {
                held.taken = None;
                !held.diff.binary || held.diff.picture.is_some()
            });
            spans.retain(|key, held| {
                held.taken = None;
                held.answered = false;
                held.put_off = false;
                cached.contains_key(key)
            });
        }
        self.stats.evicted += (had - self.cached.len()) as u64;
    }

    /// Free diffs no longer drawn, on the worker where there is one.
    fn free(&self, old: Cache<Cached>) {
        if let Some(worker) = &self.rediff
            && old.len() > 0
        {
            worker.free(Box::new(old.runs));
        }
    }

    /// Whether images are sized by the worker, and not with their count.
    fn sizes_aside(&self) -> bool {
        self.rediff.as_ref().is_some_and(|worker| !worker.dead())
    }

    /// The picture the last count of `change` left.
    fn picture_held(&self, change: &FileChange) -> Option<crate::Picture> {
        self.spans.get(change)?.picture
    }

    /// Whether the file's height was ever read, however old it is now.
    fn counted(&self, change: &FileChange) -> bool {
        self.spans
            .get(change)
            .is_some_and(|held| !held.span.pending)
    }

    /// Whether the file at `index` alone may outlast a short count, where one is
    /// about to be told.
    fn counts_slowly(&mut self, index: usize) -> bool {
        if self.going != Going::No {
            return false;
        }
        self.stats.probes += 1;
        self.worktree.reads_past(&self.files[index], SHORT_BYTES)
    }

    /// Whether the worker already has the file at `index`, whose count is then
    /// answered for.
    fn asked(&mut self, index: usize) -> bool {
        let change = &self.files[index];
        let asked = self
            .rediff
            .as_ref()
            .is_some_and(|worker| worker.keep_queued(change, Want::Span, self.window));
        if asked {
            self.spans.get_or_put(change).answered = true;
        }
        asked
    }

    /// Ask the worker for the file at `index`, or `None` where it is read here.
    fn hand(&mut self, index: usize, want: Want, place: Place) -> Option<Asked> {
        self.rediff.as_ref()?;
        let unread = want == Want::Diff && self.cached.get(&self.files[index]).is_none();
        let first_row = unread && place == Place::List;
        let out_of_time = first_row && self.open && self.first_reads_spent();
        if out_of_time {
            self.wait_left = Duration::ZERO;
        }
        let worker = self.rediff.as_ref()?;
        let change = &self.files[index];
        if unread && !first_row {
            // Even one the list queued: as its heading alone it would move the
            // screen under the reader.
            self.stats.probes += 1;
            if !self.worktree.reads_past(change, HANDED_BYTES) {
                return None;
            }
        }
        // Asked for by an earlier call, so the file is not looked at again.
        if worker.keep_queued(change, want, self.window) {
            return Some(Asked::Held);
        }
        let spent = self.open && self.share_left.is_zero();
        let past = match want {
            // Nothing is opened to decide, for there can be thousands.
            Want::Span if spent && self.counted(change) => change.is_diffable(),
            _ => {
                let rest = match want {
                    Want::Span => false,
                    // An opening paint has longer than its share.
                    Want::Diff if first_row => out_of_time || spent && !self.opening,
                    Want::Diff => spent && !unread,
                };
                self.stats.probes += 1;
                self.worktree
                    .reads_past(change, if rest { 0 } else { HANDED_BYTES })
            }
        };
        if !past {
            return None;
        }
        let asked = worker.ask(Ask {
            change: change.clone(),
            want,
            svg: self.svg,
            gauge: self.gauge,
            walk: self.stats.walks,
            epoch: self.epoch,
            window: if want == Want::Diff { self.window } else { 0 },
            counted: want == Want::Span,
        });
        self.stats.handed += u64::from(asked == Asked::New);
        self.first.handed += u32::from(asked == Asked::New && first_row);
        if asked == Asked::New && want == Want::Span {
            let share = self.ask_share;
            self.ask_until.get_or_insert_with(|| Instant::now() + share);
        }
        (asked != Asked::Dead).then_some(asked)
    }

    /// [`Self::land`] each of `answers`. Their files are found in one pass over
    /// the changed set, since thousands can land on one paint.
    fn land_all(&mut self, answers: Vec<Answer>) -> Result<()> {
        if answers.is_empty() {
            return Ok(());
        }
        let mut places = Cache::default();
        for answer in &answers {
            places.put(&answer.change, None);
        }
        for (at, now) in self.files.iter().enumerate() {
            if let Some(place) = places.get_mut(now) {
                *place = Some(at);
            }
        }
        for answer in answers {
            let at = places.get(&answer.change).copied().flatten();
            self.land(answer, at)?;
        }
        Ok(())
    }

    /// Put `answer` where the frame's own read of the file at `at` would have put
    /// it, or drop it when the file or the comparison has moved since. Whether it
    /// was put.
    fn land(&mut self, answer: Answer, at: Option<usize>) -> Result<bool> {
        let Answer {
            change,
            epoch,
            found,
            prints: [before, after],
            read_started,
            awaiting,
            ..
        } = answer;
        let at = at
            .filter(|at| self.files[*at].same_sides(&change))
            .filter(|_| epoch == self.epoch && before == after)
            .filter(|_| !change.reads_worktree() || self.still(&change, after));
        let Some(index) = at else {
            self.stats.dropped += 1;
            // Whoever waited for this asks again.
            if let Some(held) = self.spans.get_mut(&change) {
                held.answered = false;
            }
            if let (Some(worker), Ok(found)) = (&self.rediff, found) {
                worker.free(Box::new(found));
            }
            return Ok(false);
        };
        if !self.dated {
            self.rounds.saw(&self.files[index], after);
        }
        let taken = self.taken_by(&change, after, read_started, awaiting);
        let (diff, derived, breadths) = match found {
            Ok(Found::Span(outline)) => {
                self.put_count(index, Some(taken), outline);
                return Ok(true);
            }
            Ok(Found::Diff(diff, derived, breadths)) => {
                self.stats.computed += 1;
                self.stats.bytes += diff.bytes;
                self.stats.derived += 1;
                (*diff, Some(derived), breadths)
            }
            Err(e) => {
                let reason = e.of_one_file().ok_or(e)?;
                (
                    FileDiff::without_hunks(change.path.clone(), Some(reason)),
                    None,
                    None,
                )
            }
        };
        self.keep(index, taken, diff, derived, breadths, true);
        Ok(true)
    }

    /// Hold what a read counted of the file at `index`, with what proves it.
    fn put_count(&mut self, index: usize, taken: Option<Taken>, mut outline: Outline) {
        if taken.is_some() {
            self.stats.measured += 1;
            self.stats.measured_bytes += outline.span.bytes;
        }
        let change = &self.files[index];
        if let Some(picture) = outline.picture.as_mut() {
            apply_sizes(&self.sizes, picture);
        }
        self.pictures_due |= outline.unsized_image;
        let held = self.picture_held(change).filter(|_| outline.unsized_image);
        self.spans.put(
            change,
            Measured {
                taken,
                span: outline.span,
                breadths: outline.breadths,
                picture: outline.picture.or(held),
                picture_due: outline.unsized_image.then_some(self.stats.walks),
                named: false,
                answered: true,
                put_off: false,
                due: false,
            },
        );
    }

    /// Take the first counts back from the worker, those made and those not.
    fn stop_counts(&self) -> Option<Counts> {
        self.rediff.as_ref().and_then(Rediff::stop_counts)
    }

    /// Hold the first counts the worker made. One the paint has made since
    /// stands, and one whose file moved since is made again.
    ///
    /// # Errors
    ///
    /// The worker met a failure that is not one file's, as [`Frame::diff`].
    fn land_counts(&mut self, counts: Counts) -> Result<()> {
        let mut failed = None;
        let mut found: Vec<Option<Answer>> = counts.found.into_iter().map(Some).collect();
        let mut places = Cache::default();
        for (place, answer) in found.iter().flatten().enumerate() {
            places.put(&answer.change, place);
        }
        for index in 0..self.files.len() {
            let now = &self.files[index];
            let Some(answer) = places.get(now).and_then(|place| found[*place].take()) else {
                continue;
            };
            let Some(held) = self.spans.get_mut(now).filter(|held| held.span.pending) else {
                continue;
            };
            held.put_off = false;
            let [before, after] = answer.prints;
            let walked = walk_print(self.dated, now, held.named, after);
            let stands = now.same_sides(&answer.change)
                && before == after
                && (!now.reads_worktree()
                    || walked.is_some_and(|print| Some(print) == after)
                    || self.still(&answer.change, after));
            if !stands {
                self.stats.dropped += 1;
                continue;
            }
            if !self.dated {
                self.rounds.saw(&self.files[index], after);
            }
            let (taken, outline) = match answer.found {
                Ok(Found::Span(outline)) => {
                    let started = answer.read_started;
                    let taken = self.taken_by(&answer.change, after, started, Vec::new());
                    (Some(taken), outline)
                }
                Ok(Found::Diff(..)) => continue,
                // Told once the rest are held, or they would wait for good.
                Err(e) if e.of_one_file().is_none() => {
                    failed = Some(e);
                    continue;
                }
                Err(_) => (None, Outline::unreadable()),
            };
            self.put_count(index, taken, outline);
        }
        failed.map_or(Ok(()), Err)
    }

    /// Whether the file on disk still reads as `print`.
    fn still(&mut self, change: &FileChange, print: Option<Fingerprint>) -> bool {
        self.stats.probes += 1;
        fingerprint(&change.disk_path(self.worktree.workdir())) == print
    }

    /// What proves a read the worker made, and the wake to make it again where
    /// its file has not settled.
    fn taken_by(
        &mut self,
        change: &FileChange,
        after: Option<Fingerprint>,
        read_started: SystemTime,
        awaiting: Vec<PathBuf>,
    ) -> Taken {
        let seen = after.map(|print| Observed {
            print,
            settled: settled(print.settles_from(), read_started),
        });
        self.settle_later(seen);
        Taken::of(change, seen, awaiting)
    }

    /// Have a file read before it settled read again once it has, as the frame's
    /// own reads are. A stamp ahead of the clock never does.
    fn settle_later(&mut self, seen: Option<Observed>) {
        if let Some(print) = seen.filter(|seen| !seen.settled).map(|seen| seen.print) {
            if print.ahead_of(SystemTime::now()) {
                self.ahead += 1;
            } else if let Some(until) = print.settles_from().checked_add(SETTLE_MARGIN) {
                no_earlier(&mut self.settles_at, until);
            }
        }
    }

    /// Hold `diff` and the height taken from it, in place of what was held for
    /// the file at `index`. `answered` is [`Cached::answered`].
    fn keep(
        &mut self,
        index: usize,
        taken: Taken,
        mut diff: FileDiff,
        derived: Option<Box<dyn Any + Send + Sync>>,
        breadths: Option<Breadths>,
        answered: bool,
    ) {
        let change = &self.files[index];
        if let Some(picture) = diff.picture.as_mut() {
            apply_sizes(&self.sizes, picture);
        }
        // An image drawn before its size was counted waits with the rest.
        let aside = self.gauge.is_some()
            && diff.picture.is_some()
            && self.sizes_aside()
            && self.picture_held(change).is_none();
        self.pictures_due |= aside;
        // The height goes with the diff it was taken from: this read proved both,
        // and a walk that asked the file again would spend a second stat on every
        // drawn file every tick.
        self.spans.put(
            change,
            Measured {
                // A failed read is evidence about nothing.
                taken: diff.unreadable.is_none().then(|| taken.clone()),
                span: FileSpan::from(&diff),
                breadths,
                picture: diff.picture.filter(|_| !aside),
                picture_due: aside.then_some(self.stats.walks),
                named: false,
                answered: true,
                put_off: false,
                due: false,
            },
        );
        let old = self.cached.remove(change);
        self.cached.put(
            change,
            Cached {
                taken: Some(taken),
                diff,
                answered,
                derived,
            },
        );
        if let (Some(worker), Some(old)) = (&self.rediff, old)
            && old.diff.bytes > HANDED_BYTES
        {
            worker.free(Box::new((old.diff, old.derived)));
        }
    }

    /// The diff of a file the worker has been asked for: its answer when that
    /// lands within this paint's wait, and otherwise what there is to draw.
    fn handed(&mut self, index: usize, asked: Asked) -> Result<(&FileChange, &FileDiff)> {
        let key = &self.files[index];
        // The same print inside the settle margin is read again to be sure, not
        // because anything says it moved.
        let mut current = self
            .cached
            .get(key)
            .and_then(|held| held.taken.as_ref())
            .is_some_and(|taken| {
                unmoved(taken, key, || {
                    self.stats.probes += 1;
                    fingerprint(&key.disk_path(self.worktree.workdir()))
                })
            });
        if asked == Asked::New
            && !current
            && let Some(worker) = &self.rediff
            && let Some(answer) = worker.wait_diff(key, &mut self.wait_left)
        {
            current = self.land(answer, Some(index))?;
        }
        let change = &self.files[index];
        let Some(held) = self.cached.get_mut(change) else {
            let mut pending = FileDiff::without_hunks(change.path.clone(), None);
            pending.freshness = Freshness::Pending;
            // Its count is still to be asked for.
            self.spans.get_or_put(change);
            return Ok((change, self.failure.insert(pending)));
        };
        held.diff.freshness = if current {
            Freshness::Current
        } else {
            Freshness::Stale
        };
        Ok((change, &held.diff))
    }

    /// Wait for the counts this paint asked for, within what is left of its
    /// wait, and say whether any landed.
    fn await_spans(&mut self) -> Result<bool> {
        if !std::mem::take(&mut self.spans_asked) || self.wait_left.is_zero() {
            return Ok(false);
        }
        let Some(worker) = &self.rediff else {
            return Ok(false);
        };
        let answers = worker.wait_spans(&mut self.wait_left);
        let any = !answers.is_empty();
        self.land_all(answers)?;
        Ok(any)
    }

    /// Re-read which files changed, keeping every diff still known to be valid.
    ///
    /// # Errors
    ///
    /// The status walk fails.
    pub fn advance(&mut self) -> Result<()> {
        // Every wait is decided again by the walk that follows it, and disarmed
        // before the walk rather than after: the loop folds a spent deadline to a
        // zero wait and advances on it, so a walk that failed and left the deadline
        // armed would be walked again on the next zero wait, flat out, for as long
        // as it kept failing. A clock that cannot do its work stops, and the next
        // event brings the walk back.
        self.settles_at = None;
        self.land_compared();
        self.walk_due = false;
        self.walk_began = Instant::now();

        // Before the walks, which read the config too. No settle check here: a new
        // repository's config is young for seconds. Missed: a same-length rewrite
        // inside one mtime granule.
        let [config, info_attributes] = self.worktree.filter_prints();
        self.worktree.follow_config(config);

        let options = ChangeOptions {
            hide: self.hide.as_ref(),
            track_renames: self.renames,
        };
        let mut files = Vec::with_capacity(self.files.len());
        // Bound rather than consumed in place: what a walk hid is only knowable
        // once it has been drained.
        // The clean filter is rebuilt by the walk's first read rather than kept for
        // the life of the process, so a walk and the draw after it share one.
        self.worktree.invalidate_filter();
        self.worktree.renew_pair_budget();
        let paired_before = self.worktree.pair_bytes();
        let pairs_before = self.worktree.pairs_scored();
        let reads_before = self.worktree.side_reads();
        self.worktree.compare_aside(self.sizes_aside());
        let walked = self.worktree.walk_at(&self.standing, options);
        let walked = walked.and_then(|mut walk| {
            for change in &mut walk {
                files.push(change?);
            }
            Ok(walk)
        });
        // No other walk hands its unread files to the worker.
        self.worktree.compare_aside(false);
        let walk = walked?;
        let (unread, compared_settle) = self.worktree.take_met();
        if let Some(until) = compared_settle {
            no_earlier(&mut self.settles_at, until);
        }
        // An LFS file the walk could not decide yet is asked again when it can be.
        if let Some(until) = self.worktree.lfs_wait() {
            no_earlier(&mut self.settles_at, until);
        }
        let mut hidden = walk.hidden();
        // Unstaged first, then staged, and the order is the product.
        let staged_at = files.len();
        // The staged run is the index against `HEAD`, which is only definable where
        // the pane's own comparison has the index in it. Beside a commit's own diff
        // it would draw a live run against a historical one and count both on one
        // header. Spec §11.1.
        if self.staged && self.is_live() {
            let mut walk = self.worktree.walk_of(Origin::Staged, options)?;
            for change in &mut walk {
                files.push(change?);
            }
            hidden += walk.hidden();
        }
        // A side the budget could not weigh, or a pair the record had no room
        // for, is weighed by the next frame, with no event to bring it.
        if self.worktree.sides_left() || self.worktree.room_coming() {
            let now = SystemTime::now();
            no_earlier(&mut self.settles_at, now);
        }

        self.stats.paired_bytes += self.worktree.pair_bytes() - paired_before;
        self.stats.pairs_scored += self.worktree.pairs_scored() - pairs_before;
        self.stats.side_reads += self.worktree.side_reads() - reads_before;
        self.stats.walks += 1;

        // Nothing above this line mutated the frame's picture of the worktree, which
        // is what makes a failed walk leave the previous frame intact.

        // And what was computed under the old rules goes with it.
        let taken_at = SystemTime::now();
        let attributes: HashMap<PathKey, Option<Fingerprint>> = files
            .iter()
            .filter(|change| change.rewrites_attributes())
            .map(|change| {
                let path = change.disk_path(self.worktree.workdir());
                self.stats.probes += 1;
                (Box::from(change.key()), fingerprint(&path))
            })
            .collect();
        // Only the files that have a fingerprint have to prove it.
        let provable = attributes
            .values()
            .copied()
            .flatten()
            .all(|print| settled(print.settles_from(), taken_at));
        let reloads = self.worktree.reloads();
        let sources_moved = info_attributes != self.info_attributes || reloads != self.reloads;
        self.info_attributes = info_attributes;
        self.reloads = reloads;
        if !provable || attributes != self.attributes || sources_moved {
            self.expire();
        }
        self.attributes = attributes;

        // Both caches are migrated, and neither is dropped. Clearing a span here rests
        // on its being derived from content with no freshness check of its own.
        let mut previous = std::mem::take(&mut self.cached);
        self.cached.reserve(staged_at, files.len() - staged_at);
        let mut previous_spans = std::mem::take(&mut self.spans);
        self.spans.reserve(staged_at, files.len() - staged_at);
        let dated = self.dated;
        let watched = self.named.is_some();
        let named = self.named.as_mut().map_or_else(Named::all, std::mem::take);
        let all_asked = files.len() <= ROUND_FILES || named == Named::all();
        if !dated && !all_asked && self.worktree.trusts_listings() {
            listing::fill(&mut files, self.worktree.workdir());
        }
        for change in &files {
            // `Cache::migrate` moves the key the old map owns rather than cloning
            // it. With two maps that is up to 2N needless `String` allocations a
            // tick, which on the hundred-file gate is two hundred.
            self.cached
                .migrate(&mut previous, change, |held| held.answered = false);
            self.spans.migrate(&mut previous_spans, change, |measured| {
                // Carried, and not yet asked. What it described was true of the
                // previous tick, and `fill_span` is where it is asked again.
                measured.answered = false;
                measured.put_off = false;
                measured.due = false;
                measured.named |= !dated && named.holds(&change.path);
            });
        }
        if watched && !dated {
            for at in self.rounds.pick(&files) {
                if let Some(measured) = self.spans.get_mut(&files[at]) {
                    measured.named = true;
                }
            }
        }
        // Whatever is left is a path that stopped being changed.
        self.stats.evicted += previous.len() as u64;
        self.free(previous);
        if let Some(worker) = &self.rediff {
            worker.drop_counts();
        }
        let counted = self.stop_counts();

        self.staged_at = staged_at;
        self.files = files;
        self.hidden = hidden;
        self.first.until = None;
        self.ask_until = None;
        // Kept, or a tree written faster than it is counted has no total ever.
        if let Some(counted) = counted {
            // The next paint counts a file that failed again, and says so.
            let _ = self.land_counts(counted);
        }
        self.unread = !unread.is_empty();
        if let Some(worker) = &self.rediff {
            worker.compare(unread, self.stats.walks);
        }
        self.land_compared();
        Ok(())
    }

    /// Where the staged run begins in [`Frame::files`].
    pub fn staged_at(&self) -> usize {
        self.staged_at
    }

    /// Where this frame is standing.
    pub fn standing(&self) -> &Standing {
        &self.standing
    }

    /// Whether the working tree is one of the two ends this frame diffs.
    ///
    /// Asked by everything that describes the tree as it is now: the notes, the
    /// staged run, follow, and the watch's own time series. Off the frame rather
    /// than off whatever asked for it, because the frame is what the rows came
    /// from and a request can be one walk ahead of them.
    pub const fn is_live(&self) -> bool {
        self.standing.reading().is_live()
    }

    /// Stand somewhere else, from the next [`Frame::advance`] on.
    ///
    /// Both caches go, for [`Frame::show_staged`]'s reason one step further out:
    /// a position names a different pair of endpoints, so every diff and every
    /// height under the old one describes a comparison this frame is no longer
    /// making.
    pub fn stand(&mut self, standing: Standing) {
        if self.standing == standing {
            return;
        }
        self.standing = standing;
        self.forget();
        self.settles_at = None;
    }

    /// Keep every path this pattern matches out of the walk, from the next
    /// [`Frame::advance`] on.
    pub fn hide(&mut self, hide: Option<Hidden>) {
        self.hide = hide;
    }

    /// How many changed files the last walk kept out of [`Frame::files`].
    pub fn hidden(&self) -> usize {
        self.hidden
    }

    /// Draw the staged run, or stop drawing it.
    pub fn show_staged(&mut self, staged: bool) {
        if self.staged == staged {
            return;
        }
        self.staged = staged;
        self.expire();
        self.settles_at = None;
    }

    /// Pair moved files, or list each as removed and added. A test seam.
    #[doc(hidden)]
    pub fn track_renames(&mut self, renames: bool) {
        self.renames = renames;
    }

    /// Give an unsized picture side the size a builder found for it, by its
    /// stamp. What was derived from its diff goes, so its rows are laid out
    /// again.
    pub fn learn_size(&mut self, stamp: u64, width: u32, height: u32) {
        // Kept bounded: an old version's stamp is never asked for again.
        if self.sizes.len() >= SIZES_KEPT {
            self.sizes.clear();
        }
        self.sizes.insert(stamp, (width, height));
        for cached in self.cached.runs.iter_mut().flat_map(HashMap::values_mut) {
            if let Some(picture) = cached.diff.picture.as_mut()
                && apply_sizes(&self.sizes, picture)
            {
                cached.derived = None;
            }
        }
        for held in self.spans.runs.iter_mut().flat_map(HashMap::values_mut) {
            if let Some(picture) = held.picture.as_mut() {
                apply_sizes(&self.sizes, picture);
            }
        }
    }

    /// [`Frame::advance`] for a caller with no worker: the walk reads up to a
    /// larger budget than a frame's and scores what it reads, and a pair past
    /// that shows as removed and added.
    ///
    /// # Errors
    ///
    /// The status walk fails.
    pub fn advance_whole(&mut self) -> Result<()> {
        self.worktree.whole(|| self.advance())
    }

    /// The pairs of a removal and an addition the last walk could not afford to
    /// score as a rename, for the picture worker: once per walk, without those
    /// scored since.
    pub fn take_unscored(&self) -> Vec<crate::Candidate> {
        self.worktree.take_unscored()
    }

    /// The same pairs, left for [`Frame::take_unscored`]. A test seam.
    #[doc(hidden)]
    pub fn unscored_pairs(&self) -> Vec<crate::Candidate> {
        self.worktree.unscored_pairs()
    }

    /// The pairs past those listed that the record has room for, cheapest
    /// first, once per walk, empty or not: `None` until the next walk.
    pub fn take_rest(&self) -> Option<crate::Rest> {
        self.worktree.take_rest()
    }

    /// Whether the sides a walk cannot afford to size go to whoever takes
    /// [`Frame::take_rest`], from the next walk on, in place of settle walks.
    pub fn hand_sides(&self, on: bool) {
        self.worktree.hand_sides(on);
    }

    /// File the sizes the worker read for the sides a walk handed on; whether
    /// any was new, and so whether a walk would show more.
    pub fn learn_sides(&mut self, found: crate::SideSizes) -> bool {
        self.worktree.learn_sides(found)
    }

    /// Whether this frame had more pairs for the worker than it handed on,
    /// which only a walk with no worker, or a full record, leaves.
    pub fn pairs_unlisted(&self) -> bool {
        self.worktree.pairs_unlisted()
    }

    /// How many times the rename record dropped scores. A test seam.
    #[doc(hidden)]
    pub fn pair_epoch(&self) -> u64 {
        self.worktree.pair_epoch()
    }

    /// The most rename scores the record holds, and so the most pairs the
    /// worker holds at once.
    pub fn pairs_kept(&self) -> usize {
        self.worktree.pairs_kept()
    }

    /// File a rename score the worker found, by its pair. The next advance
    /// pairs by it.
    pub fn learn_pair(&mut self, key: crate::PairKey, score: u64) {
        self.worktree.learn_pair(key, score);
    }

    /// Take the walk's `stat` as Windows gives it, with no change time. A test
    /// seam.
    #[doc(hidden)]
    pub fn undate_walk(&mut self) {
        self.dated = false;
    }

    /// Draw a changed SVG as pictures, or diff it as text, as a pane that can
    /// draw no picture needs.
    pub fn draw_svg(&mut self, svg: bool) {
        if self.svg == svg {
            return;
        }
        self.svg = svg;
        self.expire();
        self.settles_at = None;
    }

    /// Measure how wide each row is with every count from now on, for
    /// [`Self::breadths`], and read an image's size with its count, for
    /// [`Self::picture`]. A file counted before and not diffed is counted again,
    /// so a pane asks before its first.
    pub fn measure_rows(&mut self, gauge: Gauge) {
        if self.gauge.replace(gauge).is_some() {
            return;
        }
        self.stop_counts();
        for (spans, cached) in self.spans.runs.iter_mut().zip(&self.cached.runs) {
            for (key, held) in spans {
                if let Some(cached) = cached.get(key) {
                    held.breadths = Some(Breadths::of(&cached.diff, gauge));
                } else {
                    held.taken = None;
                    held.answered = false;
                    held.put_off = false;
                }
            }
        }
    }

    /// How wide the rows of the file at `index` are, as of the last count of it:
    /// `None` for one not counted, or with no lines to measure.
    pub fn breadths(&mut self, index: usize) -> Option<&mut Breadths> {
        let change = self.files.get(index)?;
        self.spans.get_mut(change)?.breadths.as_mut()
    }

    /// The picture of the changed image at `index` as its count has it: none
    /// until the worker has read every one due, though it is drawn. Reads
    /// nothing.
    #[must_use]
    pub fn picture(&self, index: usize) -> Option<&crate::Picture> {
        let change = self.files.get(index)?;
        self.spans.get(change)?.picture.as_ref()
    }

    /// The largest line number any file's diff draws, as of the last count.
    #[must_use]
    pub fn largest_number(&self) -> u32 {
        self.files
            .iter()
            .filter_map(|change| self.spans.get(change)?.breadths.as_ref())
            .map(Breadths::largest)
            .max()
            .unwrap_or(0)
    }

    /// The worktree this frame walks.
    #[doc(hidden)]
    pub fn worktree(&self) -> &'w Worktree {
        self.worktree
    }

    /// The changed files, in the order status reported them.
    pub fn files(&self) -> &[FileChange] {
        &self.files
    }

    /// Counters for what this frame path has done.
    pub fn stats(&self) -> FrameStats {
        self.stats
    }

    /// Reads so far of a file stamped later than the clock, which no wait can
    /// prove settled, so it is read again on every frame that asks for it.
    #[doc(hidden)]
    pub fn ahead(&self) -> u64 {
        self.ahead
    }

    /// Diffs currently held between frames.
    #[doc(hidden)]
    pub fn tracked(&self) -> usize {
        self.cached.len()
    }

    /// Heights currently held between frames.
    #[doc(hidden)]
    pub fn tracked_spans(&self) -> usize {
        self.spans.len()
    }

    /// How long until the last height kept waiting inside the settle margin
    /// settles, or a rename side left unweighed can be weighed, or `None` when
    /// none is waiting. No filesystem event marks a write
    /// ending, so a wake at that moment has nothing to be armed from but this.
    /// Decided by each tick's walk, so a diff taken between two ticks can leave it
    /// one wake early, and a wake that finds nothing waiting costs a walk and no read.
    pub fn settles_in(&self, now: SystemTime) -> Option<Duration> {
        if self.walk_due {
            return Some(Duration::ZERO);
        }
        self.settles_at
            .map(|at| at.duration_since(now).unwrap_or(Duration::ZERO))
    }

    /// Re-read the changed set once the last height kept waiting has settled, so
    /// the walk asks it again and reads it once; nothing while the wait still runs
    /// or none is armed. The loop asks before every paint without knowing which
    /// of its clocks fired, so the decision lives here rather than at the call.
    ///
    /// # Errors
    ///
    /// The status walk fails, as [`Frame::advance`]'s does.
    pub fn advance_if_settled(&mut self, now: SystemTime) -> Result<()> {
        if self.settles_in(now) == Some(Duration::ZERO) {
            self.advance()?;
        }
        Ok(())
    }

    /// Whether the count under way should end before a reader could read that it
    /// runs. One that goes on for longer wakes the pane.
    #[must_use]
    pub fn count_short(&self) -> bool {
        matches!(self.going, Going::Short(until) if Instant::now() < until)
    }

    /// Whether the whole diff was counted before, under this comparison.
    #[must_use]
    pub fn count_known(&self) -> bool {
        self.known
    }

    /// Have every count be a short one for `time`. A test seam.
    #[doc(hidden)]
    pub fn count_briefly(&mut self, time: Duration) {
        self.short_count = Some(time);
    }

    /// Whether the file at `index` is counted.
    #[must_use]
    pub fn count_held(&self, index: usize) -> bool {
        self.counted(&self.files[index])
    }

    /// Have each paint count files never counted before for `share`, whatever
    /// its walk took. A test seam.
    #[doc(hidden)]
    pub fn count_for(&mut self, share: Duration) {
        self.count_share = Some(share);
    }

    /// Have each paint ask the worker for counts to be made again for `share`,
    /// and always for one. A test seam.
    #[doc(hidden)]
    pub fn ask_for(&mut self, share: Duration) {
        self.ask_share = share;
    }

    fn counts_spent(&mut self) -> bool {
        self.first.handed > 0 || self.first_reads_spent()
    }

    /// Whether the time this paint has for files never read before is spent.
    fn first_reads_spent(&mut self) -> bool {
        let now = Instant::now();
        let until =
            *self
                .first
                .until
                .get_or_insert_with(|| match (self.count_share, self.opening) {
                    (Some(share), _) => now + share,
                    (None, true) => (self.walk_began + OPENING_COUNT).max(now + OPENING_LEAST),
                    (None, false) => now + COUNT_SHARE,
                });
        now >= until
    }

    /// Whether this paint has asked the worker for counts to be made again for as
    /// long as it may. Never before the first, whose answer wakes the next paint.
    fn asks_spent(&self) -> bool {
        self.open && self.ask_until.is_some_and(|until| Instant::now() >= until)
    }

    /// How many rows the whole diff is, counting every changed file, or those
    /// counted so far while [`Self::churn`] has no total.
    ///
    /// # Errors
    ///
    /// A file's span cannot be measured, which is a read of either side.
    pub fn height(&mut self, rows_of: impl Fn(&FileChange, &FileSpan) -> usize) -> Result<usize> {
        // One clock for the walk, so two files written in the same instant fall on
        // the same side of the margin.
        let now = SystemTime::now();
        self.fill_spans(now)?;
        let mut total = 0usize;
        for index in 0..self.files.len() {
            let change = &self.files[index];
            total += rows_of(change, &self.span_of(change).span);
        }
        Ok(total)
    }

    /// What the whole run changed, or `None` while any changed file is unmeasured.
    ///
    /// The `None` guards against a sum over the files that happen to be cached,
    /// which is a total for part of the run wearing the whole run's clothes and
    /// cannot be told from the real one by looking. Filling every span below is
    /// what keeps it from firing: a file inside the settle margin is deferred and
    /// keeps the span that was last true of it, so the total holds rather than
    /// blanks. The guard is what stops a later change to the fill from turning
    /// that into a partial answer nothing would report.
    ///
    /// It fills the spans itself rather than reading what [`Self::height`] left,
    /// because the run's total is a fact about the run and the height walk answers
    /// to the pane: a reader pinned to one file needs no whole-worktree height and
    /// does not stop having a diff. Filling is idempotent and a span already
    /// answered short-circuits, so on the ordinary path this costs the lookups it
    /// would have cost anyway.
    ///
    /// # Errors
    ///
    /// A measure fails in a way that is not one file's, which [`Self::height`]
    /// propagates for the same reason.
    pub fn churn(&mut self) -> Result<Option<Churn>> {
        // One clock for the walk, for [`Frame::height`]'s reason.
        let now = SystemTime::now();
        self.fill_spans(now)?;
        let mut total = Churn::default();
        for index in 0..self.files.len() {
            let change = &self.files[index];
            // A total short one file is not this run's total.
            let Some(measured) = self
                .spans
                .get(change)
                .filter(|held| held.answered && !held.span.pending)
            else {
                return Ok(None);
            };
            total.added = total.added.saturating_add(measured.span.added);
            total.removed = total.removed.saturating_add(measured.span.removed);
            total.binary += usize::from(measured.span.binary);
        }
        self.known = true;
        self.going = Going::No;
        Ok(Some(total))
    }

    /// How many rows one file occupies, from its span.
    ///
    /// # Errors
    ///
    /// The file's span cannot be measured, which is a read of either side.
    pub fn rows_of(
        &mut self,
        index: usize,
        rows_of: impl Fn(&FileChange, &FileSpan) -> usize,
    ) -> Result<usize> {
        self.fill_span(index, SystemTime::now())?;
        let change = &self.files[index];
        Ok(rows_of(change, &self.span_of(change).span))
    }

    /// The span this change's row is drawn from, which [`Self::fill_span`] has
    /// just guaranteed exists.
    fn span_of(&self, change: &FileChange) -> &Measured {
        self.spans
            .get(change)
            .expect("fill_span guarantees this, and both callers fill first")
    }

    /// Answer for every file's height this tick.
    ///
    /// # Errors
    ///
    /// As [`Self::fill_span`].
    fn fill_spans(&mut self, now: SystemTime) -> Result<()> {
        // Its worker may have ended with counts in hand.
        let aside = self.sizes_aside();
        let mut left = Vec::new();
        let (mut first, mut made, mut pending, mut slow) = (None, self.first.made, false, false);
        // Whether the counts to be made again are asked for over many paints.
        let mut spread = false;
        for index in 0..self.files.len() {
            let asks_spent = aside && self.asks_spent();
            if let Some(held) = self.spans.get_mut(&self.files[index]) {
                // Between paints a due file waits for the next one.
                if held.answered && !(held.due && self.open) {
                    continue;
                }
                if !held.span.pending {
                    spread |= held.due || asks_spent;
                    (held.answered, held.due) = (asks_spent, asks_spent);
                    if asks_spent {
                        continue;
                    }
                }
            }
            let held = self.spans.get(&self.files[index]);
            if aside && held.is_none_or(|held| held.span.pending) {
                if held.is_some_and(|held| held.put_off) {
                    pending = true;
                    continue;
                }
                // The worker may have a drawn file already, for its diff.
                if held.is_some() && self.asked(index) {
                    pending = true;
                    slow |= self.counts_slowly(index);
                    continue;
                }
                if self.counts_spent() {
                    left.push(self.files[index].clone());
                    continue;
                }
                first.get_or_insert_with(Instant::now);
                made += 1;
            }
            self.fill_span(index, now)?;
            // One too large to read here, which the worker has as well.
            if !self.counted(&self.files[index]) {
                pending = true;
                slow |= self.counts_slowly(index);
            }
        }
        if self.going == Going::No && (pending || !left.is_empty()) {
            let spent = first.map_or(Duration::ZERO, |first| first.elapsed()) + self.first.spent;
            let ahead = left.len() + self.first.handed as usize;
            let soon = !slow && ends_soon(ahead, made, spent);
            let short = soon.then_some(SHORT_COUNT);
            let short = self.short_count.or(short);
            self.going = short.map_or(Going::Long, |time| Going::Short(Instant::now() + time));
        }
        if !left.is_empty() {
            self.put_off(left);
        }
        self.opening = false;
        // An answer waited for wakes nothing, and a file still due needs the wake.
        self.spans_asked &= !spread;
        if self.await_spans()? {
            for index in 0..self.files.len() {
                let held = self.spans.get(&self.files[index]);
                if !held.is_some_and(|held| held.put_off) {
                    self.fill_span(index, now)?;
                }
            }
        }
        self.ask_pictures();
        Ok(())
    }

    /// Give the first counts of `left` to the worker.
    fn put_off(&mut self, mut left: Vec<FileChange>) {
        for change in &left {
            self.spans.get_or_put(change).put_off = true;
        }
        self.stats.handed += left.len() as u64;
        // Read from the last, and the first are nearest the top of the pane.
        left.reverse();
        let Some(worker) = &self.rediff else { return };
        worker.count(Counts {
            total: left.len(),
            found: Vec::with_capacity(left.len()),
            left,
            svg: self.svg,
            gauge: self.gauge,
            walk: self.stats.walks,
            epoch: self.epoch,
            tell_at: match self.going {
                Going::Short(until) => Some(until),
                Going::No | Going::Long => None,
            },
        });
    }

    /// Answer for the height of the file at `index` this tick: kept, kept while its
    /// file settles, or read again.
    ///
    /// # Errors
    ///
    /// The measure fails in a way that is not one file's, which [`Frame::diff`]
    /// propagates for the same reason.
    fn fill_span(&mut self, index: usize, now: SystemTime) -> Result<()> {
        let change = &self.files[index];
        if self
            .spans
            .get(change)
            .is_some_and(|measured| measured.answered)
        {
            return Ok(());
        }
        let path = change.disk_path(self.worktree.workdir());
        let mut probed = false;
        let mut own = None;
        let mut fresh = || {
            probed = true;
            own = fingerprint(&path);
            own
        };

        // (1) A span carried from an earlier tick, or put beside the diff this tick
        // took. It was true of the file when it was taken, and `advance` migrated it
        // without asking whether the file moved, so this is where it is asked: the
        // walk's stat, or one more where that cannot say, and no read while the file
        // is still being written. A diff in hand is never asked here: every fresh
        // diff puts its span beside it, so a span is at least as fresh as any diff
        // for the same path.
        let what = if let Some(measured) = self.spans.get_mut(change)
            && let Some(taken) = measured.taken.as_ref()
        {
            // An arriving object fills only an image side, whose span is `binary`
            // either way; `diff` reads the picture again.
            let held = taken.worktree.map(|seen| seen.print);
            let walked = walk_print(self.dated, change, measured.named, held);
            let what = match walked.map(|print| verdict(taken, change, now, || Some(print))) {
                Some(what) if what != Verdict::Remeasure => what,
                // Asked again before a read, since the walk's length and times are
                // cut to 32 bits and a file outside them never matches.
                _ => verdict(taken, change, now, &mut fresh),
            };
            if what != Verdict::Remeasure {
                measured.answered = true;
            }
            // Only then: one kept waiting may differ in its change time alone,
            // which the walk cannot see.
            if what == Verdict::Keep {
                measured.named = false;
            }
            what
        } else {
            Verdict::Remeasure
        };
        // Counted from whether the closure ran, so `probes` stays a count of
        // syscalls taken rather than of call sites reached.
        self.stats.probes += u64::from(probed);
        if !self.dated {
            self.rounds.saw(change, own);
        }
        match what {
            Verdict::Remeasure => {}
            Verdict::Keep => return Ok(()),
            Verdict::Wait(until) => {
                self.stats.deferred += 1;
                // The last print to settle, so one wake serves the whole burst: on
                // it every waiting file has settled and is read once. The first
                // would fire once per settle instant, and a sweep whose prints
                // spread over a hundred milliseconds would be a cascade of walks.
                no_earlier(&mut self.settles_at, until);
                return Ok(());
            }
        }

        // (2) A read, on the worker for a large file or a paint whose share is
        // spent. The height it had stands until the answer lands, as one inside
        // the settle margin does.
        if let Some(asked) = self.hand(index, Want::Span, Place::Body) {
            self.spans_asked |= asked == Asked::New;
            self.spans.get_or_put(&self.files[index]).answered = true;
            return Ok(());
        }
        let change = &self.files[index];
        let aside = self.sizes_aside();
        // A first count is not a re-read, and does not take the share from one.
        let known = self.counted(change);
        let began = Instant::now();
        let read_started = SystemTime::now();
        // The read reports what it spent deciding *how* to read, and it is
        // folded into the same counter as the fingerprints. Added before the
        // `match`, so a failed read still reports the probe it took.
        let mut probes = 0;
        let measured =
            self.worktree
                .measure_counted(change, self.svg, self.gauge, aside, &mut probes);
        self.stats.probes += probes;
        if known {
            self.share_left = self.share_left.saturating_sub(began.elapsed());
        }
        let (outline, taken) = match measured {
            Ok(outline) => {
                let worktree = if change.reads_worktree() {
                    observe(&mut self.stats, &mut self.ahead, &path, read_started)
                } else {
                    None
                };
                if !self.dated {
                    self.rounds.saw(change, worktree.map(|seen| seen.print));
                }
                (outline, Some(Taken::of(change, worktree, Vec::new())))
            }
            // A failed read describes nothing, so it is recorded with no evidence at
            // all and [`Measured::taken`] carries why that matters. The flag keeps
            // this walk's height and the screen agreeing, because a row that draws
            // a note is two rows rather than one.
            //
            // The same split [`Frame::diff`] makes, because this walk reaches files
            // it does not: a file above the viewport is measured and never diffed,
            // so swallowing a whole-comparison failure here would put rows in the
            // total that nothing can draw when the reader scrolls to them.
            Err(e) if e.of_one_file().is_none() => return Err(e),
            Err(_) => (Outline::unreadable(), None),
        };
        self.put_count(index, taken, outline);
        Ok(())
    }

    /// Where both sides of the changed image at `index` can be read from, for a
    /// reader on another thread. See [`Worktree::image_sources`].
    ///
    /// # Panics
    ///
    /// If `index` is out of range.
    pub fn image_sources(&self, index: usize) -> crate::Sources {
        self.worktree.image_sources(&self.files[index])
    }

    /// The diff of the file at `index` as the last read of it left it, or
    /// `None` for one not read yet. Reads nothing and stats nothing, so it can
    /// lag a write.
    #[doc(hidden)]
    pub fn cached_diff(&self, index: usize) -> Option<(&FileChange, &FileDiff)> {
        let change = self.files.get(index)?;
        self.cached.get(change).map(|cached| (change, &cached.diff))
    }

    /// The change at `index` and its diff, computed now or reused from an
    /// earlier frame.
    /// # Panics
    ///
    /// If `index` is out of range, the same way indexing a slice does. Holding an
    /// index across [`Frame::advance`] is how: the list shrinks under it.
    ///
    /// # Errors
    ///
    /// The comparison fails in a way that is not one file's: [`Error::of_one_file`]
    /// decides which, and a failure that names a single path becomes that file's
    /// note instead.
    ///
    /// [`Error::of_one_file`]: crate::Error::of_one_file
    pub fn diff(&mut self, index: usize) -> Result<(&FileChange, &FileDiff)> {
        self.diff_at(index, Place::Body)
    }

    fn diff_at(&mut self, index: usize, place: Place) -> Result<(&FileChange, &FileDiff)> {
        let change = &self.files[index];
        let path = change.disk_path(self.worktree.workdir());

        // Lazily, for the reason [`reusable`] gives: a `stat` this answer will
        // not read is a syscall bought for nothing, and `probes` should count
        // the ones actually taken.
        let (mut probed, mut awaited, mut own) = (false, 0, None);
        let reuse = match self.cached.get(change) {
            None => false,
            Some(cached) => cached.taken.as_ref().is_some_and(|taken| {
                let fresh = || {
                    probed = true;
                    own = fingerprint(&path);
                    own
                };
                if cached.answered {
                    unmoved(taken, change, fresh)
                } else {
                    cached.diff.unreadable.is_none()
                        && reusable(taken, change, fresh)
                        && !taken.arrived(&mut awaited)
                }
            }),
        };
        self.stats.probes += u64::from(probed) + awaited;
        if !self.dated {
            self.rounds.saw(change, own);
        }

        if reuse {
            self.stats.reused += 1;
            let change = &self.files[index];
            // Proved unchanged, and the height taken from this diff is proved with it.
            if let Some(measured) = self.spans.get_mut(change) {
                measured.answered = true;
            }
            let held = self
                .cached
                .get_mut(change)
                .expect("`reuse` is only true where the lookup above found one");
            held.diff.freshness = Freshness::Current;
            return Ok((change, &held.diff));
        }

        if let Some(asked) = self.hand(index, Want::Diff, place) {
            return self.handed(index, asked);
        }
        // One clock with the counts, which the paint may make after this.
        if self.open && !self.opening && self.cached.get(&self.files[index]).is_none() {
            self.first_reads_spent();
        }
        let change = &self.files[index];

        // Timed from before the read starts, so the window a write would have
        // to land in to be missed is over-stated rather than under-stated.
        let began = Instant::now();
        let read_started = SystemTime::now();
        // Counted before the `?`, so a failed read still reports the probe it
        // took. See `Worktree::diff_counted`.
        let mut probes = 0;
        let computed = self.worktree.diff_counted(change, self.svg, &mut probes);
        self.stats.probes += probes;
        let took = began.elapsed();
        self.share_left = self.share_left.saturating_sub(took);
        self.first.made += 1;
        self.first.spent += took;
        let diff = match computed {
            Ok(diff) => diff,
            // One path's own failure costs that path a note and nothing else: held
            // as an error it would end the whole comparison, and a frame the shell
            // keeps because the next one failed is a pane that looks quiet and is
            // lying. A failure that is not one path's still ends it, because
            // nothing is left to vouch for the rest of the comparison.
            Err(e) => {
                let reason = e.of_one_file().ok_or(e)?;
                // What both caches hold described a read that is no longer the
                // answer. The height is the note's from here on.
                self.cached.remove(change);
                self.put_count(index, None, Outline::unreadable());
                let change = &self.files[index];
                let failure = self
                    .failure
                    .insert(FileDiff::without_hunks(change.path.clone(), Some(reason)));
                return Ok((&self.files[index], failure));
            }
        };
        let worktree = if change.reads_worktree() {
            observe(&mut self.stats, &mut self.ahead, &path, read_started)
        } else {
            None
        };
        if !self.dated {
            self.rounds.saw(change, worktree.map(|seen| seen.print));
        }

        self.stats.computed += 1;
        self.stats.bytes += diff.bytes;
        let taken = Taken::of(change, worktree, self.worktree.take_lfs_missing());
        let breadths = self.gauge.map(|gauge| Breadths::of(&diff, gauge));
        self.keep(index, taken, diff, None, breadths, false);
        let change = &self.files[index];
        let diff = &self.cached.get(change).expect("just inserted").diff;
        Ok((change, diff))
    }

    /// [`Self::diff`], plus a value `derive` computes from the diff, paid once per
    /// diff: the frame keeps it beside the diff and hands it back while the diff
    /// is reused. One value per diff: a second derivation of the same type is
    /// served the first's value, and one of another type replaces it.
    ///
    /// # Panics
    ///
    /// As [`Self::diff`].
    ///
    /// # Errors
    ///
    /// As [`Self::diff`].
    pub fn diff_with<T: Any + Clone + Send + Sync>(
        &mut self,
        index: usize,
        derive: impl FnOnce(&FileDiff) -> T,
    ) -> Result<(&FileChange, &FileDiff, T)> {
        self.diff(index)?;
        self.derived(index, derive)
    }

    /// [`Self::diff_with`], for a caller that draws one row of a file whatever its
    /// diff says. A paint out of time leaves a file never read to the worker, and
    /// its diff is [`Freshness::Pending`] until the answer lands.
    ///
    /// # Panics
    ///
    /// As [`Self::diff`].
    ///
    /// # Errors
    ///
    /// As [`Self::diff`].
    pub fn row_diff_with<T: Any + Clone + Send + Sync>(
        &mut self,
        index: usize,
        derive: impl FnOnce(&FileDiff) -> T,
    ) -> Result<(&FileChange, &FileDiff, T)> {
        self.diff_at(index, Place::List)?;
        self.derived(index, derive)
    }

    fn derived<T: Any + Clone + Send + Sync>(
        &mut self,
        index: usize,
        derive: impl FnOnce(&FileDiff) -> T,
    ) -> Result<(&FileChange, &FileDiff, T)> {
        let change = &self.files[index];
        // A failed read is not cached, so its hunkless diff derives on every
        // call, uncounted: the counter says once per diff, and nothing keeps this.
        let (diff, slot) = match self.cached.get_mut(change) {
            Some(Cached { diff, derived, .. }) => (&*diff, Some(derived)),
            None => (
                self.failure
                    .as_ref()
                    .expect("`diff` leaves a failure wherever it caches nothing"),
                None,
            ),
        };
        if let Some(value) = slot
            .as_deref()
            .and_then(|kept| kept.as_ref())
            .and_then(|kept| kept.downcast_ref::<T>())
        {
            return Ok((change, diff, value.clone()));
        }
        let value = derive(diff);
        if let Some(slot) = slot {
            *slot = Some(Box::new(value.clone()));
            self.stats.derived += 1;
        }
        Ok((change, diff, value))
    }
}

#[cfg(test)]
mod tests {
    //! The reuse rule, tested as the pure function it is.

    use std::time::Duration;

    use super::*;

    fn blob(byte: u8) -> Option<gix::ObjectId> {
        Some(gix::ObjectId::from_bytes_or_panic(&[byte; 20]))
    }

    fn print(len: u64, mtime: SystemTime) -> Fingerprint {
        Fingerprint {
            len,
            mtime,
            changed: mtime,
            linked: false,
        }
    }

    fn epoch(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    /// Every file gets its turn, sixteen a tick, and one the walk gives no `stat`
    /// for takes none.
    #[test]
    fn rounds_reach_all() {
        for count in [0, 1, 16, 17, 200] {
            let files = walked_files(count);
            let mut rounds = Rounds::default();
            for lap in 0..3 {
                let mut seen = HashSet::new();
                for _ in 0..count.div_ceil(ROUND_FILES) {
                    let picked = rounds.pick(&files);
                    assert_eq!(picked.len(), count.min(ROUND_FILES), "{count} files");
                    seen.extend(picked);
                }
                assert_eq!(seen.len(), count, "lap {lap} of {count} files");
            }
        }
        // Files that come, go or are staged between turns skip none and repeat
        // none, in whatever order the walk gives them.
        let named = |files: &[FileChange], rounds: &mut Rounds| {
            let picked = rounds.pick(files);
            let mut paths: Vec<_> = picked.iter().map(|at| files[*at].path.clone()).collect();
            paths.sort_unstable();
            paths
        };
        let paths = |from: usize, to: usize| -> Vec<String> {
            (from..to).map(|at| format!("f{at:03}")).collect()
        };
        let mut files = walked_files(200);
        let mut rounds = Rounds::default();
        assert_eq!(named(&files, &mut rounds), paths(0, 16));
        files.drain(..10);
        assert_eq!(named(&files, &mut rounds), paths(16, 32), "files left");
        files.retain(|change| change.path != "f031");
        files.extend(walked_files(10));
        assert_eq!(named(&files, &mut rounds), paths(32, 48), "the last left");
        let mut staged = files.iter().find(|change| change.path == "f047").cloned();
        staged.as_mut().expect("the last turn").walked = None;
        files.retain(|change| change.path != "f047");
        files.extend(staged);
        assert_eq!(named(&files, &mut rounds), paths(48, 64), "one was staged");
        files.reverse();
        assert_eq!(named(&files, &mut rounds), paths(64, 80), "another order");

        let mut files = walked_files(40);
        for change in &mut files[..30] {
            change.walked = None;
        }
        let mut picked = Rounds::default().pick(&files);
        picked.sort_unstable();
        assert_eq!(picked, (30..40).collect::<Vec<_>>());
    }

    /// A file the listing was behind on is looked at on every tick, on top of the
    /// sixteen, until it leaves the diff or newer ones take its place.
    #[test]
    fn behind_every_tick() {
        let mut files = walked_files(200);
        let mut rounds = Rounds::default();
        let own = Some(print(2, epoch(1)));
        rounds.saw(&files[150], own);
        for _ in 0..20 {
            let picked = rounds.pick(&files);
            assert_eq!(picked.iter().filter(|at| **at == 150).count(), 1);
            assert_eq!(picked.len(), ROUND_FILES + 1);
        }
        let walked = files[150].walked.take();
        rounds.pick(&files);
        files[150].walked = walked;
        assert_eq!(rounds.pick(&files).len(), ROUND_FILES + 1, "unlisted once");
        files.remove(150);
        rounds.pick(&files);
        assert!(rounds.behind.is_empty(), "a file out of the diff is kept");

        // Past the bound, the one seen behind longest ago goes.
        for change in &walked_files(BEHIND_FILES + 1) {
            rounds.saw(change, own);
            rounds.saw(&files[0], own);
        }
        assert_eq!(rounds.behind.len(), BEHIND_FILES);
        assert!(rounds.behind.contains(&files[0].path), "a live one went");
        assert!(!rounds.behind.contains(&files[1].path), "the oldest stayed");
        assert!(rounds.behind.contains(&files[2].path), "a later one went");
        rounds.behind.clear();
        rounds.saw(&files[0], Some(print(1, epoch(1))));
        assert!(rounds.behind.is_empty(), "one that agrees was taken");
    }

    fn walked_files(count: usize) -> Vec<FileChange> {
        (0..count)
            .map(|at| FileChange {
                path: format!("f{at:03}"),
                walked: Some(WalkStat::new(1, epoch(1), epoch(1))),
                ..change(ChangeKind::Modified, blob(1))
            })
            .collect()
    }

    /// Without a change time the walk keeps a print only while nothing moved.
    #[test]
    fn undated_walk_confirms() {
        let held = print(5, epoch(10));
        let walked = |len, mtime| WalkStat::new(len, mtime, epoch(1));
        assert_eq!(walked(5, epoch(10)).confirms(held), Some(held));
        assert_eq!(walked(6, epoch(10)).confirms(held), None, "another length");
        assert_eq!(walked(5, epoch(11)).confirms(held), None, "another time");
        let linked = Fingerprint {
            linked: true,
            ..held
        };
        assert_eq!(walked(5, epoch(10)).confirms(linked), None, "a second name");
    }

    pub(super) fn change(kind: ChangeKind, index_blob: Option<gix::ObjectId>) -> FileChange {
        let after = crate::worktree::reads_side(&kind);
        FileChange {
            path: "src/lib.rs".to_owned(),
            kind,
            origin: Origin::Unstaged,
            before: index_blob,
            after,
            // These unit tests are over [`reusable`], which does not consult it:
            // the field decides how a file is *read*, and nothing here reads one.
            maybe_symlink: false,
            regular: true,
            mode_changed: false,
            walked: None,
            raw: None,
            raw_from: None,
        }
    }

    /// The same path as a staged change: two object ids and no file at all.
    fn staged_change(before: Option<gix::ObjectId>, after: Option<gix::ObjectId>) -> FileChange {
        FileChange {
            path: "src/lib.rs".to_owned(),
            kind: ChangeKind::Modified,
            origin: Origin::Staged,
            before,
            after: after.map(Side::Blob),
            maybe_symlink: true,
            regular: true,
            mode_changed: false,
            walked: None,
            raw: None,
            raw_from: None,
        }
    }

    /// The evidence an artefact was taken under.
    fn taken(
        kind: ChangeKind,
        index_blob: Option<gix::ObjectId>,
        worktree: Option<Observed>,
    ) -> Taken {
        let after = crate::worktree::reads_side(&kind);
        Taken {
            kind,
            before: index_blob,
            after,
            worktree,
            awaiting: Vec::new(),
        }
    }

    /// [`taken`] for a staged artefact, whose right-hand side is a blob.
    fn taken_staged(before: Option<gix::ObjectId>, after: Option<gix::ObjectId>) -> Taken {
        Taken {
            kind: ChangeKind::Modified,
            before,
            after: after.map(Side::Blob),
            worktree: None,
            awaiting: Vec::new(),
        }
    }

    /// A fingerprint already proved to identify its bytes: the reusable case.
    fn trusted(len: u64, mtime: SystemTime) -> Option<Observed> {
        Some(Observed {
            print: print(len, mtime),
            settled: true,
        })
    }

    /// A staged artefact is proved by two object ids and nothing else, which is the arm
    /// added.
    #[test]
    fn a_staged_artefact_with_both_ids_unchanged_is_reusable_without_a_fingerprint() {
        assert!(reusable(
            &taken_staged(blob(1), blob(2)),
            &staged_change(blob(1), blob(2)),
            || panic!("a staged artefact must not reach for a fingerprint"),
        ));
    }

    /// And either id moving is a different diff.
    #[test]
    fn a_staged_artefact_is_refused_when_either_side_moved() {
        assert!(
            !reusable(
                &taken_staged(blob(1), blob(2)),
                &staged_change(blob(9), blob(2)),
                || None,
            ),
            "HEAD moved under the index"
        );
        assert!(
            !reusable(
                &taken_staged(blob(1), blob(2)),
                &staged_change(blob(1), blob(9)),
                || None,
            ),
            "something else was staged"
        );
    }

    /// The rule that cannot be raced, so it is checked arithmetically instead.
    #[test]
    fn a_read_inside_the_granule_it_was_stamped_in_is_never_settled() {
        // NTFS observed at 1ms, Windows' default timer at 15.625ms, ext4 at a
        // jiffy, HFS+ and ext3 at 1s, FAT and exFAT at 2s.
        for granule in [
            Duration::from_nanos(100),
            Duration::from_micros(1),
            Duration::from_millis(1),
            Duration::from_micros(15_625),
            Duration::from_millis(4),
            Duration::from_secs(1),
            Duration::from_secs(2),
        ] {
            let stamped = epoch(1_000_000);
            // Anywhere in `[stamped, stamped + granule)` is a time the very next
            // write could still be stamped with.
            for offset in [Duration::ZERO, granule / 2, granule - granule / 100] {
                let read_started = stamped + offset;
                assert!(
                    !settled(stamped, read_started),
                    "a read {offset:?} into a {granule:?} granule was trusted, so a \
                     same-length write later in that granule would be reused"
                );
            }
        }
    }

    #[test]
    fn a_read_a_full_margin_after_the_stamp_is_settled() {
        let stamped = epoch(1_000_000);
        assert!(
            settled(stamped, stamped + SETTLE_MARGIN),
            "the margin itself has to be enough, or nothing is ever reusable"
        );
        assert!(settled(
            stamped,
            stamped + SETTLE_MARGIN + Duration::from_mins(1)
        ));
    }

    /// Strictness matters in both directions: a hair short is not settled.
    #[test]
    fn a_read_just_short_of_the_margin_is_not_settled() {
        let stamped = epoch(1_000_000);
        let just_short = stamped + SETTLE_MARGIN - Duration::from_micros(1);
        assert!(
            just_short < stamped + SETTLE_MARGIN,
            "the clock cannot represent the gap this test needs"
        );
        assert!(!settled(stamped, just_short));
    }

    /// A network share with a fast clock, or an archive unpacked with bad
    /// timestamps, leaves a modification time ahead of ours. It cannot be proved
    /// settled, and the safe answer is to re-diff for as long as that is true.
    #[test]
    fn a_modification_time_in_the_future_is_never_settled() {
        let read_started = epoch(1_000_000);
        assert!(!settled(
            read_started + Duration::from_hours(1),
            read_started
        ));

        // A year ahead, which is what a wrong clock or a bad archive actually
        // produces, rather than a synthetic edge.
        assert!(!settled(
            read_started + Duration::from_secs(365 * 24 * 3600),
            read_started
        ));
    }

    #[test]
    fn an_unchanged_file_is_reusable() {
        let entry = taken(ChangeKind::Modified, blob(1), trusted(40, epoch(10)));
        let now = change(ChangeKind::Modified, blob(1));
        assert!(reusable(&entry, &now, || Some(print(40, epoch(10)))));
    }

    #[test]
    fn a_new_index_blob_invalidates_without_the_file_moving() {
        // Staging some other change rewrites the index, and the index is the
        // left-hand side of this diff. The bytes on disk are untouched.
        let entry = taken(ChangeKind::Modified, blob(1), trusted(40, epoch(10)));
        let now = change(ChangeKind::Modified, blob(2));
        assert!(!reusable(&entry, &now, || Some(print(40, epoch(10)))));
    }

    #[test]
    fn a_new_kind_invalidates() {
        let entry = taken(ChangeKind::Modified, blob(1), trusted(40, epoch(10)));
        let now = change(
            ChangeKind::Renamed {
                from: "src/old.rs".to_owned(),
            },
            blob(1),
        );
        assert!(!reusable(&entry, &now, || Some(print(40, epoch(10)))));
    }

    #[test]
    fn a_changed_length_invalidates() {
        let entry = taken(ChangeKind::Modified, blob(1), trusted(40, epoch(10)));
        let now = change(ChangeKind::Modified, blob(1));
        assert!(!reusable(&entry, &now, || Some(print(41, epoch(10)))));
    }

    #[test]
    fn a_changed_mtime_invalidates() {
        let entry = taken(ChangeKind::Modified, blob(1), trusted(40, epoch(10)));
        let now = change(ChangeKind::Modified, blob(1));
        assert!(!reusable(&entry, &now, || Some(print(40, epoch(11)))));
    }

    /// The racily-clean case, which is why `settled` exists.
    #[test]
    fn an_unsettled_fingerprint_is_never_reusable() {
        let entry = taken(
            ChangeKind::Modified,
            blob(1),
            Some(Observed {
                print: print(40, epoch(10)),
                settled: false,
            }),
        );
        let now = change(ChangeKind::Modified, blob(1));
        assert!(!reusable(&entry, &now, || Some(print(40, epoch(10)))));
    }

    #[test]
    fn a_file_that_cannot_be_fingerprinted_now_is_not_reusable() {
        let entry = taken(ChangeKind::Modified, blob(1), trusted(40, epoch(10)));
        let now = change(ChangeKind::Modified, blob(1));
        assert!(!reusable(&entry, &now, || None));
    }

    #[test]
    fn a_file_that_could_not_be_fingerprinted_then_is_not_reusable() {
        let entry = taken(ChangeKind::Modified, blob(1), None);
        let now = change(ChangeKind::Modified, blob(1));
        assert!(!reusable(&entry, &now, || Some(print(40, epoch(10)))));
    }

    /// A removal is computed from the index side alone, so there is no
    /// working-tree fingerprint to check and its absence is not suspicious.
    #[test]
    fn a_removal_is_reusable_with_no_fingerprint_at_all() {
        let entry = taken(ChangeKind::Removed, blob(1), None);
        let now = change(ChangeKind::Removed, blob(1));
        assert!(reusable(&entry, &now, || None));
    }

    #[test]
    fn a_conflict_is_reusable_with_no_fingerprint_at_all() {
        let entry = taken(ChangeKind::Conflict, blob(1), None);
        let now = change(ChangeKind::Conflict, blob(1));
        assert!(reusable(&entry, &now, || None));
    }

    /// A fingerprint taken inside the granule it was stamped in: bytes it cannot
    /// vouch for.
    fn untrusted(len: u64, mtime: SystemTime) -> Option<Observed> {
        Some(Observed {
            print: print(len, mtime),
            settled: false,
        })
    }

    #[test]
    fn a_height_whose_file_did_not_move_is_kept() {
        let entry = taken(ChangeKind::Modified, blob(1), trusted(40, epoch(10)));
        let now = change(ChangeKind::Modified, blob(1));
        assert_eq!(
            verdict(&entry, &now, epoch(100), || Some(print(40, epoch(10)))),
            Verdict::Keep
        );
    }

    #[test]
    fn a_height_whose_file_moved_inside_the_margin_waits_until_the_margin_ends() {
        let entry = taken(ChangeKind::Modified, blob(1), trusted(40, epoch(10)));
        let now = change(ChangeKind::Modified, blob(1));
        // Written one second ago, so the margin closes one second from now.
        assert_eq!(
            verdict(&entry, &now, epoch(100), || Some(print(41, epoch(99)))),
            Verdict::Wait(epoch(101))
        );
    }

    #[test]
    fn restored_mtime_waits() {
        let entry = taken(ChangeKind::Modified, blob(1), trusted(40, epoch(10)));
        let now = change(ChangeKind::Modified, blob(1));
        // Written one second ago with its old mtime put back: the change time
        // is the stamp, so the margin closes one second from now.
        let restored = Fingerprint {
            changed: epoch(99),
            ..print(40, epoch(10))
        };
        assert_eq!(
            verdict(&entry, &now, epoch(100), || Some(restored)),
            Verdict::Wait(epoch(101))
        );
    }

    #[test]
    fn a_modification_time_in_the_future_is_read_again_rather_than_waited_on() {
        let entry = taken(ChangeKind::Modified, blob(1), trusted(40, epoch(10)));
        let now = change(ChangeKind::Modified, blob(1));
        assert_eq!(
            verdict(&entry, &now, epoch(100), || Some(print(41, epoch(200)))),
            Verdict::Remeasure
        );
    }

    #[test]
    fn a_height_whose_file_moved_and_settled_is_read_again() {
        let entry = taken(ChangeKind::Modified, blob(1), trusted(40, epoch(10)));
        let now = change(ChangeKind::Modified, blob(1));
        assert_eq!(
            verdict(&entry, &now, epoch(100), || Some(print(41, epoch(90)))),
            Verdict::Remeasure
        );
    }

    #[test]
    fn a_height_taken_inside_the_granule_is_read_again_once_the_file_settles() {
        let entry = taken(ChangeKind::Modified, blob(1), untrusted(40, epoch(10)));
        let now = change(ChangeKind::Modified, blob(1));
        assert_eq!(
            verdict(&entry, &now, epoch(11), || Some(print(40, epoch(10)))),
            Verdict::Wait(epoch(12))
        );
        assert_eq!(
            verdict(&entry, &now, epoch(100), || Some(print(40, epoch(10)))),
            Verdict::Remeasure
        );
    }

    #[test]
    fn a_height_is_read_again_when_an_index_side_moved_and_no_stat_is_spent() {
        let entry = taken(ChangeKind::Modified, blob(1), trusted(40, epoch(10)));
        let now = change(ChangeKind::Modified, blob(2));
        assert_eq!(
            verdict(&entry, &now, epoch(100), || panic!(
                "a stat the ids already answered"
            )),
            Verdict::Remeasure
        );
    }

    #[test]
    fn a_removals_height_is_kept_with_no_fingerprint_at_all() {
        let entry = taken(ChangeKind::Removed, blob(1), None);
        let now = change(ChangeKind::Removed, blob(1));
        assert_eq!(verdict(&entry, &now, epoch(100), || None), Verdict::Keep);
    }

    #[test]
    fn a_height_nothing_can_fingerprint_is_read_again() {
        let now = change(ChangeKind::Modified, blob(1));
        let entry = taken(ChangeKind::Modified, blob(1), trusted(40, epoch(10)));
        assert_eq!(
            verdict(&entry, &now, epoch(100), || None),
            Verdict::Remeasure
        );
        let entry = taken(ChangeKind::Modified, blob(1), None);
        assert_eq!(
            verdict(&entry, &now, epoch(100), || Some(print(40, epoch(10)))),
            Verdict::Remeasure
        );
    }
}

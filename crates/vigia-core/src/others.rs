//! The repository's other worktrees, watched for writes off the frame path.

use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::ops::{Deref, DerefMut};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use notify::Watcher as _;

use crate::drift::Drift;
use crate::filewatch::listener;
use crate::frame::{Fingerprint, fingerprint};
use crate::git::{self, excludes_of};
use crate::pulse::{PULSE_CELLS, PULSE_STEP, Pulse, ROW_CELLS};
use crate::session::{
    Directories, Lineage, Place, Registration, Registry, Servers, Subagent, Subagents, Whereabouts,
};
use crate::watch::{ENDS_WITH_FOLDER, IndexWatch, leaves, roots_of, within};
use crate::worktree::Worktree;

/// Watch units every other worktree may take together, off Linux: a `FSEvents`
/// root or a directory handle each. Measured ceiling is 196 roots under
/// launchd's default limit; each handle holds a 64 KiB buffer on Windows.
const UNITS_ELSEWHERE: u64 = 64;

/// The share of `max_user_watches` the other worktrees may take on Linux.
const INOTIFY_SHARE: u64 = 10;

/// `max_user_watches` when it cannot be read.
const INOTIFY_DEFAULT: u64 = 8192;
/// What a watch on another worktree sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc(hidden)]
pub enum Coverage {
    /// Every write in the tree the pane would list.
    Files,
    /// Commits and staging only: its index, `HEAD` and `logs/HEAD`.
    Commits,
    /// Nothing: past the budget even for commits.
    Unwatched,
}

/// What a worktree's `HEAD` names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Head {
    /// A branch, by its short name.
    Branch(String),
    /// A commit, with no branch.
    Detached,
    /// `HEAD` could not be read.
    Unknown,
}

/// Whether a worktree's tree is there to be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// There, and readable.
    Open,
    /// The folder is gone.
    Missing,
    /// The folder, or the `gitdir` file naming it, cannot be read.
    Unreadable,
}

/// One other worktree of the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Other {
    /// Its working tree, or its git dir when the `gitdir` file naming the tree
    /// cannot be read.
    pub workdir: PathBuf,
    /// What its watch sees. Only an open worktree is watched.
    #[doc(hidden)]
    pub coverage: Coverage,
    /// What its `HEAD` names.
    pub head: Head,
    /// Whether its tree can be read.
    pub reach: Reach,
    /// The lock's reason, empty when it gives none; `None` when not locked.
    pub locked: Option<String>,
    /// `workdir`, canonical, which its activity is kept under.
    key: PathBuf,
    /// Its git dir, whose index and `HEAD` say it may have changed.
    git_dir: PathBuf,
}

impl Other {
    /// `workdir`, canonical, with one spelling whether or not it is there.
    #[must_use]
    pub fn key(&self) -> &Path {
        &self.key
    }
}

/// How recently one worktree was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activity {
    /// Each cell's height, oldest first.
    pub cells: [u8; ROW_CELLS],
    /// The last write counted.
    pub last: Option<Instant>,
}

/// The most commits [`Tally::ahead`] counts. One more means more than this.
pub const AHEAD_CAP: u32 = 99;

/// `count`, up to one past [`AHEAD_CAP`].
pub(crate) fn capped(count: u32) -> u32 {
    count.min(AHEAD_CAP + 1)
}

/// Another worktree's changes as a pane started in it would count them, and
/// how far its `HEAD` is ahead of the pane's own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    /// Unstaged lines added, over every changed file.
    pub added: u32,
    /// Unstaged lines removed.
    pub removed: u32,
    /// Commits on its `HEAD` and not on the pane's own, up to one past
    /// [`AHEAD_CAP`]. Zero with no common ancestor.
    pub ahead: u32,
    /// Files with an unstaged change, lines or not.
    pub files: u32,
}

/// What was counted of another worktree's branch against its upstream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tracked {
    /// The branch it was counted on, `None` when detached. A checkout moves the
    /// name on screen first, and a count from before it is not that branch's.
    pub branch: Option<String>,
    /// `None` with nothing to count against.
    pub drift: Option<Drift>,
}

/// The most files [`Files::rows`] holds.
pub const FILE_ROWS: usize = 5;

/// The changed files of the worktree under the menu's cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Files {
    /// The worktree, by [`Other::key`].
    pub key: PathBuf,
    /// Up to [`FILE_ROWS`] files, the most recently written first, then by path.
    pub rows: Vec<FileRow>,
    /// Changed files past those.
    pub more: usize,
}

/// One changed file of [`Files`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRow {
    /// Repository-relative, with `/` separators.
    pub path: String,
    /// What happened to it.
    pub kind: crate::ChangeKind,
    /// Lines added and removed, or `None` where the pane draws a note instead.
    pub churn: Option<(u32, u32)>,
}

/// A worktree's own pulse, shared with its watch.
type Row = Arc<Mutex<Pulse<ROW_CELLS>>>;

/// A git dir as the listing watcher names it: `None` for the main worktree's,
/// which is the common dir, or a folder's name in `worktrees`.
type GitName = Option<std::ffi::OsString>;

/// The git dirs the listing watcher saw an index or `HEAD` written in, kept
/// only while the rows are shown.
#[derive(Default)]
struct Touched {
    showing: AtomicBool,
    names: Mutex<Vec<GitName>>,
}

/// One agent session registered against a worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    /// The session's id.
    pub id: String,
    /// Its title, once it has one.
    pub title: Option<String>,
    /// When it registered.
    pub written: SystemTime,
    /// When the reader last prompted it, or when it registered where that is not
    /// recorded.
    pub active: SystemTime,
}

/// A running agent session that works in no worktree of the pane's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Away {
    /// The session.
    pub agent: Agent,
    /// The worktree it works in.
    pub workdir: PathBuf,
    /// Whether its notes server can answer a note sent from here.
    pub answers: bool,
}

/// Says whether a session listens on a socket.
type Live = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// The repository's other worktrees and the pulse of what is written in them.
pub struct Others {
    shared: Arc<Mutex<Shared>>,
    requests: Sender<Asked>,
    /// The pane's own worktree, in the spelling [`Other::key`] uses.
    own: PathBuf,
    heard: Arc<Heard>,
    touched: Arc<Touched>,
}

/// How many of the listing watcher's events [`Heard`] keeps.
const HEARD_CAP: usize = 32;

/// How many times one re-arm may read `worktrees`.
const PASSES: usize = 3;

/// The listing watcher's last events and failed watches, for a test that fails
/// to say what the watcher saw. Its own lock: a frame never reads it.
#[derive(Default)]
struct Heard(Mutex<VecDeque<(Instant, Result<notify::Event, String>)>>);

impl Heard {
    fn record(&self, res: &notify::Result<notify::Event>) {
        let line = match res {
            // Every git read opens a file here, and would push the rest out.
            Ok(event) if event.kind.is_access() => return,
            Ok(event) => Ok(event.clone()),
            Err(error) => Err(error.to_string()),
        };
        self.push(line);
    }

    fn push(&self, line: Result<notify::Event, String>) {
        let mut events = lock(&self.0);
        if events.len() == HEARD_CAP {
            events.pop_front();
        }
        events.push_back((Instant::now(), line));
    }
}

/// The watch on the listing. The arming thread owns it, so it is never changed
/// under the lock a frame takes.
struct Listing {
    /// The watch on the common dir, and on `worktrees` and its folders once they exist.
    list: Option<notify::RecommendedWatcher>,
    /// `worktrees` and its folders, which `list` watches.
    listed: Vec<PathBuf>,
    /// The folders holding the worktrees, which `list` watches. Kept apart from
    /// `listed` because a relist replaces that without an arm.
    held: Vec<PathBuf>,
    /// The arming thread's own requests.
    requests: Sender<Asked>,
    heard: Arc<Heard>,
}

impl Listing {
    /// Watch `wanted` without recursion, unwatch what of `old` is not in it, in
    /// one batch, and return what is watched.
    fn rewatch(&mut self, old: Vec<PathBuf>, mut wanted: Vec<PathBuf>) -> Vec<PathBuf> {
        let Some(list) = self.list.as_mut() else {
            return Vec::new();
        };
        let ops = watch_changes(&old, &wanted);
        let failed = change_paths(list, ops);
        for path in &failed {
            self.heard
                .push(Err(format!("watch failed {}", path.display())));
        }
        // A folder that went before it was watched again can keep its old
        // watch, which no later change would name.
        let left = old.into_iter().filter(|path| failed.contains(path));
        change_paths(list, left.map(notify::PathOp::unwatch).collect());
        // A watch is down while it is changed, and FSEvents drops every event
        // while it restarts: a worktree made then is found by a refresh.
        let _ = self.requests.send(Asked::Refresh);
        wanted.retain(|path| !failed.contains(path));
        wanted
    }
}

struct Shared {
    /// Every spelling of each listed worktree's folder. The folders holding
    /// them are watched, so a folder going or coming back is seen; a watch on
    /// the folder itself does not see it go on Windows.
    beside: Arc<Mutex<Vec<PathBuf>>>,
    others: Vec<Other>,
    pulse: Pulse,
    /// Each listed worktree's own pulse, by canonical tree.
    rows: HashMap<PathBuf, Row>,
    watches: Vec<notify::RecommendedWatcher>,
    /// Whether a listed folder went, and its watch with it. One made again at
    /// the same path lists the same and takes a new watch.
    over: Arc<AtomicBool>,
    arms: u64,
    refreshes: u64,
    /// Times the arming thread has woken.
    passes: u64,
    /// Re-reads of the listing done for [`Others::reread`].
    rereads: u64,
    /// Whether the rows are drawn, so a change to one wakes the pane.
    showing: bool,
    /// Whether the sessions are wanted with the rows hidden.
    sessions: bool,
    /// Watch units the last arm left, which the registry watches may take.
    left: u64,
    /// The watch on each worktree's session registry, while the rows are shown.
    registry: Option<RegistryWatch>,
    /// Each worktree's sessions by canonical tree, the pane's own included, as
    /// read while the rows were last shown.
    agents: HashMap<PathBuf, Vec<Agent>>,
    /// The agents sessions started, by the worktree they work in, as read with the
    /// sessions.
    subagents: HashMap<PathBuf, Vec<Subagent>>,
    /// How many times the sessions have been read.
    agent_reads: u64,
    /// The running sessions outside the pane's own worktree, as last read.
    away: Vec<Away>,
    /// What [`Others::offer_away`] was given.
    live: Option<Live>,
    /// The sessions the pane asks after, from the next read on.
    sought: HashSet<String>,
    /// The sessions the last read answered for: those sought before it began,
    /// and those it found running. Only the second when it failed.
    checked: HashSet<String>,
    /// Those of them registered nowhere.
    ended: HashSet<String>,
    /// Those that went on as another session, which is there, and which one.
    went_on: HashMap<String, String>,
    /// Those of `ended` seen on record as finished, or gone with their session. The
    /// record going away changes neither, nor does the session coming back.
    finished: HashSet<String>,
    /// The sessions outside the pane's own worktree that are registered and do
    /// not answer, and the agents they started, as last asked.
    silent: HashSet<String>,
    /// When the registrations could not be read, until they can be.
    failed: Option<Instant>,
    /// Each other worktree's tally by canonical tree, as counted while the rows
    /// were last shown.
    tallies: HashMap<PathBuf, Tally>,
    /// Worktrees whose tally's commits are of an earlier `HEAD`, or failed.
    uncounted: HashSet<PathBuf>,
    /// Each other worktree's branch against its upstream, by canonical tree, as
    /// counted while the rows were last shown. No entry is not yet counted.
    drifts: HashMap<PathBuf, Tracked>,
    /// How many times a tally was counted, or its commits or a drift's marks
    /// changed.
    tally_reads: u64,
    /// Drifts counted, those that changed no marks included.
    drift_counts: u64,
    /// Worktrees to count again, each when its write's 700 ms step is over.
    stale: HashMap<PathBuf, Instant>,
    /// Raised when every worktree is to be counted again: the rows shown, or
    /// what is hidden changed.
    recounts: u64,
    /// Paths the pane keeps out, kept out of the counts too.
    hide: Option<crate::Hidden>,
    /// The worktree under the menu's cursor, whose files are listed.
    focus: Option<PathBuf>,
    /// The files of the worktree under the cursor, as last listed.
    files: Option<Files>,
    /// The arming thread's requests, for a watch that marks a worktree stale.
    requests: Sender<Asked>,
    /// Called once, by the next count of every worktree, as it runs.
    #[cfg(test)]
    midway: Option<Box<dyn FnOnce() + Send>>,
    /// While set, a read of the sessions that failed is not made again.
    #[cfg(test)]
    retries_held: bool,
}

impl Shared {
    /// Hold `counted`, each with the commits it had until they are counted again.
    fn hold(&mut self, counted: Vec<(PathBuf, Tally)>) {
        for (key, mut tally) in counted {
            tally.ahead = self.tallies.get(&key).map_or(0, |last| last.ahead);
            self.tallies.insert(key, tally);
        }
    }

    /// Hold the commits counted, and say whether any changed. A worktree
    /// `counted` lacks has a count that failed.
    fn hold_ahead(&mut self, counted: &HashMap<PathBuf, u32>) -> bool {
        let mut moved = false;
        for (key, tally) in &mut self.tallies {
            let ahead = counted.get(key).copied();
            let failed = ahead.is_none();
            moved |= failed != self.uncounted.contains(key);
            if failed {
                self.uncounted.insert(key.clone());
            } else {
                self.uncounted.remove(key);
            }
            let ahead = ahead.unwrap_or(0);
            moved |= std::mem::replace(&mut tally.ahead, ahead) != ahead;
        }
        let Self {
            uncounted, tallies, ..
        } = self;
        uncounted.retain(|key| tallies.contains_key(key));
        self.tally_reads += u64::from(moved);
        moved
    }
}

impl Drop for Others {
    fn drop(&mut self) {
        let _ = self.requests.send(Asked::Stop);
    }
}

impl Others {
    /// Watch the other worktrees of the repository `workdir` belongs to. `session`
    /// says whether an agent session is registered in a worktree, which puts it
    /// first in the budget. `wake` is called from a watch thread whenever what
    /// [`Others::cells`] or [`Others::any`] would return has changed.
    ///
    /// Nothing is armed on the caller's thread: an arming thread lists and
    /// counts, and the pulse is flat until it is done.
    #[must_use]
    #[doc(hidden)]
    pub fn start(
        workdir: &Path,
        common_dir: &Path,
        state: Option<PathBuf>,
        session: impl Fn(&Path) -> bool + Send + 'static,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let nowhere = Directories::new(|_| None);
        Self::start_reading(workdir, common_dir, state, nowhere, session, wake)
    }

    /// [`Others::start`], with each session shown where its process is by
    /// `directories`, read on the arming thread with the sessions.
    #[must_use]
    pub fn start_reading(
        workdir: &Path,
        common_dir: &Path,
        state: Option<PathBuf>,
        directories: Directories,
        session: impl Fn(&Path) -> bool + Send + 'static,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let beside = Arc::new(Mutex::new(Vec::new()));
        let touched = Arc::new(Touched::default());
        let over = Arc::new(AtomicBool::new(false));
        let (requests, asked) = mpsc::channel::<Asked>();
        let shared = Arc::new(Mutex::new(Shared {
            beside: Arc::clone(&beside),
            others: Vec::new(),
            pulse: Pulse::new(Instant::now()),
            rows: HashMap::new(),
            watches: Vec::new(),
            arms: 0,
            refreshes: 0,
            passes: 0,
            rereads: 0,
            over: Arc::clone(&over),
            showing: false,
            sessions: false,
            left: 0,
            registry: None,
            agents: HashMap::new(),
            subagents: HashMap::new(),
            agent_reads: 0,
            away: Vec::new(),
            live: None,
            sought: HashSet::new(),
            checked: HashSet::new(),
            ended: HashSet::new(),
            went_on: HashMap::new(),
            finished: HashSet::new(),
            silent: HashSet::new(),
            failed: None,
            tallies: HashMap::new(),
            uncounted: HashSet::new(),
            drifts: HashMap::new(),
            tally_reads: 0,
            drift_counts: 0,
            stale: HashMap::new(),
            recounts: 0,
            hide: None,
            focus: None,
            files: None,
            requests: requests.clone(),
            #[cfg(test)]
            midway: None,
            #[cfg(test)]
            retries_held: false,
        }));
        let heard = Arc::new(Heard::default());
        let mut listing = Listing {
            list: list_watch(
                common_dir,
                own_name(workdir, common_dir),
                beside,
                Arc::clone(&touched),
                requests.clone(),
                Arc::clone(&heard),
                over,
            ),
            listed: Vec::new(),
            held: Vec::new(),
            requests: requests.clone(),
            heard: Arc::clone(&heard),
        };
        let armer = {
            let shared = Arc::clone(&shared);
            let workdir = workdir.to_path_buf();
            let folder = common_dir.join("worktrees");
            let requests = requests.clone();
            let touched = Arc::clone(&touched);
            move || {
                let mut counting = Counting::new(&workdir, Arc::clone(&touched));
                // When the listing is read again with nothing heard: every few
                // seconds while the rows are shown, and once after the pane's own
                // index or `HEAD` moves. A listing event can be missed.
                let (mut every, mut soon): (Option<Instant>, Option<Instant>) = (None, None);
                // When the sessions are read again after a read that failed, and
                // how many times more.
                let (mut retry, mut retries): (Option<Instant>, u8) = (None, RETRIES);
                loop {
                    let due = {
                        let mut shared = lock(&shared);
                        shared.passes += 1;
                        if shared.showing {
                            every.get_or_insert_with(|| Instant::now() + REREAD);
                        } else {
                            every = None;
                        }
                        [shared.stale.values().min().copied(), every, soon, retry]
                            .into_iter()
                            .flatten()
                            .min()
                    };
                    let first = match due {
                        None => match asked.recv() {
                            Ok(first) => Some(first),
                            Err(_) => break,
                        },
                        Some(due) => {
                            match asked.recv_timeout(due.saturating_duration_since(Instant::now()))
                            {
                                Ok(first) => Some(first),
                                Err(RecvTimeoutError::Timeout) => None,
                                Err(RecvTimeoutError::Disconnected) => break,
                            }
                        }
                    };
                    // Requests that piled up while arming are one more. A read of
                    // the sessions, or a count, rides beside the highest, so an
                    // arm cannot swallow it.
                    let batch: Vec<Asked> = first.into_iter().chain(asked.try_iter()).collect();
                    if batch.contains(&Asked::Stop) {
                        // Dropped outside the lock, for `arm`'s reason.
                        let mut held = lock(&shared);
                        let gone = (std::mem::take(&mut held.watches), held.registry.take());
                        drop(held);
                        drop(gone);
                        break;
                    }
                    let now = Instant::now();
                    if batch.contains(&Asked::Soon) {
                        soon.get_or_insert(now + PULSE_STEP);
                    }
                    // The rows' own timed read takes the sessions with it: a
                    // process changing directory writes nothing to watch.
                    let timed = every.is_some_and(|at| at <= now);
                    let mut reread = false;
                    for at in [&mut every, &mut soon] {
                        if at.is_some_and(|at| at <= now) {
                            *at = None;
                            reread = true;
                        }
                    }
                    let asked_reread = batch.contains(&Asked::Reread);
                    let retried = retry.take_if(|at| *at <= now).is_some();
                    let agents = batch.contains(&Asked::Agents) || retried;
                    let wanted = batch
                        .into_iter()
                        .filter_map(|asked| match asked {
                            Asked::Agents | Asked::Tally | Asked::Soon => None,
                            Asked::Reread => Some(Asked::Refresh),
                            asked => Some(asked),
                        })
                        .chain(reread.then_some(Asked::Refresh))
                        .max();
                    if wanted == Some(Asked::Relist) {
                        watch_listing(&mut listing, &folder);
                    }
                    let armed = match wanted {
                        None => false,
                        Some(asked)
                            if asked != Asked::Arm && refresh(&workdir, &shared, &*wake) =>
                        {
                            false
                        }
                        Some(_) => {
                            watch_listing(&mut listing, &folder);
                            arm(&workdir, &session, &shared, &mut listing, &requests, &wake);
                            true
                        }
                    };
                    if agents || armed || timed {
                        let read = read_agents(
                            &workdir,
                            state.as_deref(),
                            &directories,
                            &shared,
                            &requests,
                            agents || armed,
                            &*wake,
                        );
                        if read {
                            (retry, retries) = (None, RETRIES);
                        } else {
                            retries -= u8::from(retried);
                            if retries > 0 {
                                retry.get_or_insert_with(|| Instant::now() + PULSE_STEP);
                            }
                            #[cfg(test)]
                            if lock(&shared).retries_held {
                                retry = None;
                            }
                        }
                    }
                    // An index or `HEAD` event can be lost, above all to a
                    // folder watched again, so these look without one.
                    let look = timed || wanted == Some(Asked::Relist);
                    counting.count(&workdir, &shared, armed, look, &*wake);
                    if asked_reread {
                        lock(&shared).rereads += 1;
                        wake();
                    }
                }
            }
        };
        let _ = std::thread::Builder::new()
            .name("vigia-others".to_owned())
            .spawn(armer);
        let _ = requests.send(Asked::Arm);
        Self {
            shared,
            requests,
            own: canonical(workdir),
            heard,
            touched,
        }
    }

    /// The pane's own worktree, spelled as [`Other::key`] spells the others.
    #[must_use]
    pub fn own_key(&self) -> &Path {
        &self.own
    }

    /// The other worktrees, as last listed.
    #[must_use]
    pub fn list(&self) -> Vec<Other> {
        lock(&self.shared).others.clone()
    }

    /// Whether the repository has another worktree that can be read.
    #[must_use]
    pub fn any(&self) -> bool {
        lock(&self.shared)
            .others
            .iter()
            .any(|other| other.reach == Reach::Open)
    }

    /// The pulse's cells at `now`, oldest first, and whether it is hot.
    #[must_use]
    pub fn cells(&self, now: Instant) -> ([u8; PULSE_CELLS], bool) {
        let shared = lock(&self.shared);
        (shared.pulse.cells(now), shared.pulse.hot(now))
    }

    /// When the pulse, or a row while they are shown, next changes with nothing
    /// written.
    #[must_use]
    pub fn due(&self, now: Instant) -> Option<Instant> {
        let shared = lock(&self.shared);
        let header = shared.pulse.due(now);
        if !shared.showing {
            return header;
        }
        shared
            .rows
            .values()
            .filter_map(|row| lock(row).due(now))
            .chain(header)
            .min()
    }

    /// Say whether each worktree's row is drawn. While it is, a change to a row,
    /// a head or a lock wakes the pane, and [`Others::due`] counts the rows.
    pub fn show(&self, showing: bool) {
        let mut shared = lock(&self.shared);
        let was = std::mem::replace(&mut shared.showing, showing);
        if showing && !was {
            shared.recounts += 1;
        }
        drop(shared);
        self.touched.showing.store(showing, Ordering::Relaxed);
        if was != showing {
            let _ = self.requests.send(Asked::Agents);
        }
    }

    /// Read and watch the sessions with the rows hidden, as while they are
    /// shown. Returns whether they were wanted already.
    pub fn want_sessions(&self, wanted: bool) -> bool {
        let was = std::mem::replace(&mut lock(&self.shared).sessions, wanted);
        if was != wanted {
            let _ = self.requests.send(Asked::Agents);
        }
        was
    }

    /// The sessions registered against the worktree keyed `key`, as read while
    /// the rows were last shown.
    #[must_use]
    pub fn agents(&self, key: &Path) -> Vec<Agent> {
        lock(&self.shared)
            .agents
            .get(key)
            .cloned()
            .unwrap_or_default()
    }

    /// The agents that sessions started in the worktree keyed `key`, oldest first,
    /// as read with the sessions: those running, and the one that finished there
    /// last.
    #[must_use]
    pub fn subagents(&self, key: &Path) -> Vec<Subagent> {
        let shared = lock(&self.shared);
        shared.subagents.get(key).cloned().unwrap_or_default()
    }

    /// Read the sessions outside the pane's own worktree too, anywhere on the
    /// machine, while sessions are wanted. `live` says whether one listens on a
    /// socket, and is called from the watching thread.
    pub fn offer_away(&self, live: impl Fn(&str) -> bool + Send + Sync + 'static) {
        lock(&self.shared).live = Some(Arc::new(live));
        let _ = self.requests.send(Asked::Agents);
    }

    /// The running sessions [`Others::offer_away`] asked for, as last read,
    /// oldest first.
    #[must_use]
    pub fn away(&self) -> Vec<Away> {
        lock(&self.shared).away.clone()
    }

    /// How many times the sessions have been read, so a reader can tell new
    /// ones from those it has.
    #[must_use]
    pub fn agent_reads(&self) -> u64 {
        lock(&self.shared).agent_reads
    }

    /// Ask whether each of `sessions` has ended, in place of those asked after
    /// before. One not asked after yet costs a read, as does a call made a while
    /// after the registrations could not be read. False while a read that is to
    /// answer for one of them has not landed.
    pub fn seek(&self, sessions: HashSet<String>) -> bool {
        self.seek_at(sessions, Instant::now())
    }

    fn seek_at(&self, sessions: HashSet<String>, now: Instant) -> bool {
        let mut shared = lock(&self.shared);
        let unchecked = |id: &&String| !shared.checked.contains(*id);
        let gained = sessions
            .iter()
            .filter(unchecked)
            .any(|id| !shared.sought.contains(id));
        let met = !sessions.iter().any(|id| unchecked(&id)) || (!gained && shared.failed.is_some());
        // Nothing else reads them once the retries are used up.
        let waited = |at: &mut Instant| now.saturating_duration_since(*at) >= REREAD;
        let again = shared.failed.take_if(waited).is_some();
        if again {
            shared.failed = Some(now);
        }
        shared.sought = sessions;
        // With them unwanted, wanting them is what reads them.
        let ask = (gained || again) && (shared.sessions || shared.showing);
        drop(shared);
        if ask {
            let _ = self.requests.send(Asked::Agents);
        }
        met
    }

    /// Read the sessions once more.
    pub fn read_again(&self) {
        let _ = self.requests.send(Asked::Agents);
    }

    /// The sessions asked after, or found running, that are registered nowhere as of
    /// the last read. Only a read that began after one was known names it, and one
    /// that failed takes back only those it found running.
    #[must_use]
    pub fn ended(&self) -> HashSet<String> {
        lock(&self.shared).ended.clone()
    }

    /// The session that `id` went on as, by the last read: after a `/clear`, or as
    /// an agent back at work beside the session that started it.
    #[must_use]
    pub fn went_on(&self, id: &str) -> Option<String> {
        lock(&self.shared).went_on.get(id).cloned()
    }

    /// The sessions outside the pane's own worktree that are registered and did
    /// not answer [`Others::offer_away`]'s `live`, and the running agents they
    /// started, which stop with them.
    #[must_use]
    pub fn silent(&self) -> HashSet<String> {
        lock(&self.shared).silent.clone()
    }

    /// The tally of the other worktree keyed `key`, as counted while the rows
    /// were last shown.
    #[must_use]
    pub fn tally(&self, key: &Path) -> Option<Tally> {
        lock(&self.shared).tallies.get(key).copied()
    }

    /// Whether [`Tally::ahead`] of the worktree keyed `key` can be read with the
    /// rest of its tally: not while its lines are of a `HEAD` whose commits are
    /// still to be counted, nor after a count that failed.
    #[must_use]
    pub fn commits_counted(&self, key: &Path) -> bool {
        let shared = lock(&self.shared);
        shared.tallies.contains_key(key) && !shared.uncounted.contains(key)
    }

    /// The branch of the other worktree keyed `key` against its upstream, as
    /// counted while the rows were last shown. `None` when it is still to come, or
    /// failed.
    #[must_use]
    pub fn drift_of(&self, key: &Path) -> Option<Tracked> {
        lock(&self.shared).drifts.get(key).cloned()
    }

    /// Keep the paths `hide` matches out of the counts, as the pane keeps them
    /// out of its own.
    pub fn hide(&self, hide: Option<crate::Hidden>) {
        let mut shared = lock(&self.shared);
        shared.hide = hide;
        shared.recounts += 1;
        drop(shared);
        let _ = self.requests.send(Asked::Tally);
    }

    /// List the changed files of the worktree keyed `key`, the one under the
    /// menu's cursor, and of no other.
    pub fn focus(&self, key: Option<&Path>) {
        let mut shared = lock(&self.shared);
        if shared.focus.as_deref() == key {
            return;
        }
        shared.focus = key.map(Path::to_path_buf);
        shared.files = None;
        // Due now, not at the end of a step.
        if let Some(key) = key {
            shared.stale.insert(key.to_path_buf(), Instant::now());
        }
        drop(shared);
        let _ = self.requests.send(Asked::Tally);
    }

    /// The files of the worktree under the cursor, as last listed while the
    /// rows were shown.
    #[must_use]
    pub fn files(&self) -> Option<Files> {
        lock(&self.shared).files.clone()
    }

    /// How many times a tally was counted or a drift's marks changed, so a reader
    /// can tell new ones from those it has.
    #[must_use]
    pub fn tally_reads(&self) -> u64 {
        lock(&self.shared).tally_reads
    }

    /// Drifts counted, those that changed no marks included.
    #[doc(hidden)]
    #[must_use]
    pub fn drift_counts(&self) -> u64 {
        lock(&self.shared).drift_counts
    }

    /// Watch units the registry watch takes.
    #[doc(hidden)]
    #[must_use]
    pub fn registry_units(&self) -> u64 {
        lock(&self.shared)
            .registry
            .as_ref()
            .map_or(0, |watch| watch.units)
    }

    /// How recently `other` was written. Flat for one not watched.
    #[must_use]
    pub fn activity(&self, other: &Other, now: Instant) -> Activity {
        let row = lock(&self.shared).rows.get(&other.key).map(Arc::clone);
        let row = row.as_deref().map(lock);
        Activity {
            cells: row.as_ref().map_or([0; ROW_CELLS], |row| row.cells(now)),
            last: row.as_ref().and_then(|row| row.last_write()),
        }
    }

    /// How many times, in this process, a watch was changed while a lock was
    /// held.
    #[doc(hidden)]
    #[must_use]
    pub fn watched_under_lock() -> u64 {
        UNDER_LOCK.load(Ordering::Relaxed)
    }

    /// The listing watcher's last events and failed watches, oldest first,
    /// each with how long ago it was. Diagnostic only: outside the crate's
    /// semver promise.
    #[doc(hidden)]
    #[must_use]
    pub fn heard(&self) -> Vec<String> {
        let now = Instant::now();
        lock(&self.heard.0)
            .iter()
            .map(|(at, heard)| {
                let ago = now.duration_since(*at).as_secs_f64() * 1000.0;
                match heard {
                    Ok(event) => format!("{ago:>8.1}ms ago {:?} {:?}", event.kind, event.paths),
                    Err(error) => format!("{ago:>8.1}ms ago {error}"),
                }
            })
            .collect()
    }

    /// How many times the worktrees have been listed and armed.
    #[doc(hidden)]
    #[must_use]
    pub fn arms(&self) -> u64 {
        lock(&self.shared).arms
    }

    /// How many times the listing has been read again without arming.
    #[doc(hidden)]
    #[must_use]
    pub fn refreshes(&self) -> u64 {
        lock(&self.shared).refreshes
    }

    /// How many times the arming thread has woken.
    #[doc(hidden)]
    #[must_use]
    pub fn passes(&self) -> u64 {
        lock(&self.shared).passes
    }

    /// Read the listing again, on the arming thread. [`Others::rereads`] counts
    /// each one done.
    pub fn reread(&self) {
        let _ = self.requests.send(Asked::Reread);
    }

    /// How many re-reads [`Others::reread`] asked for are done.
    #[must_use]
    pub fn rereads(&self) -> u64 {
        lock(&self.shared).rereads
    }
}

/// What the arming thread is asked for. An arm lists everything again, so it
/// outranks a refresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Asked {
    /// Something listed may have changed. Arms when the worktrees, or whether
    /// one can be read, did.
    Refresh,
    /// A folder of `worktrees` may have come or gone: watch them again, then
    /// refresh. A new one's `gitdir` can arrive after the folder.
    Relist,
    /// The first listing.
    Arm,
    /// Read every worktree's sessions again, and watch their registries while
    /// the rows are shown. Never the highest: it rides beside it.
    Agents,
    /// A worktree may need counting again. Rides beside, as `Agents` does.
    Tally,
    /// The `Others` was dropped: let every watch go and end.
    Stop,
    /// Read the listing again now, and count it in [`Others::rereads`].
    Reread,
    /// The pane's own index or `HEAD` was written: read the listing again once
    /// that write's step is over.
    Soon,
}

thread_local! {
    /// How many of this module's locks the thread holds.
    static HOLDING: Cell<usize> = const { Cell::new(0) };
}

/// Watches changed while one of this module's locks was held, which a frame
/// asking for the pulse would wait behind.
static UNDER_LOCK: AtomicU64 = AtomicU64::new(0);

/// A lock this module holds, counted so a watch changed under it is seen.
struct Held<'a, T>(MutexGuard<'a, T>);

impl<T> Drop for Held<'_, T> {
    fn drop(&mut self) {
        HOLDING.with(|held| held.set(held.get() - 1));
    }
}

impl<T> Deref for Held<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> DerefMut for Held<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

fn lock<T>(mutex: &Mutex<T>) -> Held<'_, T> {
    let guard = mutex.lock().unwrap_or_else(PoisonError::into_inner);
    HOLDING.with(|held| held.set(held.get() + 1));
    Held(guard)
}

/// Apply one path, `None` when it failed.
fn watch_one(watcher: &mut impl notify::Watcher, op: notify::PathOp) -> Option<()> {
    change_paths(watcher, vec![op]).is_empty().then_some(())
}

/// What turns watches on `old` into watches on `wanted`.
///
/// A path in both is watched again and never unwatched: inotify drops the events
/// still queued for a watch that is removed. Watching it again keeps its watch,
/// or replaces it when the folder was deleted and made again.
fn watch_changes(old: &[PathBuf], wanted: &[PathBuf]) -> Vec<notify::PathOp> {
    let kept: HashSet<&PathBuf> = wanted.iter().collect();
    old.iter()
        .filter(|path| !kept.contains(path))
        .map(notify::PathOp::unwatch)
        .chain(wanted.iter().map(notify::PathOp::watch_non_recursive))
        .collect()
}

/// Apply `ops` to `watcher` in one batch, going on past a path that fails, and
/// return the paths that failed. Never under a lock: `FSEvents` restarts its
/// stream for every batch, which takes milliseconds.
fn change_paths(watcher: &mut impl notify::Watcher, mut ops: Vec<notify::PathOp>) -> Vec<PathBuf> {
    if HOLDING.with(Cell::get) > 0 {
        UNDER_LOCK.fetch_add(1, Ordering::Relaxed);
    }
    let watched = |op: &notify::PathOp| match op {
        notify::PathOp::Watch(path, _) => Some(path.clone()),
        _ => None,
    };
    let mut failed = Vec::new();
    while !ops.is_empty() {
        let wanted: Vec<PathBuf> = ops.iter().filter_map(watched).collect();
        let Err(error) = watcher.update_paths(ops) else {
            break;
        };
        // No path to blame: the watcher did not start again, so none of it holds.
        let Some(origin) = error.origin else {
            failed.extend(wanted);
            break;
        };
        // An unwatch that failed leaves nothing to undo.
        failed.extend(watched(&origin));
        ops = error.remaining;
    }
    failed
}

/// Watch `<common>/worktrees` for a worktree added or removed, `<common>` for
/// that folder being made, and the folders holding the worktrees in `beside`
/// for one going or coming back. Windows reports a change inside a worktree's
/// git dir as a change to that folder too, so no event arms by itself: a
/// refresh arms only when the listing changed.
fn list_watch(
    common_dir: &Path,
    own: GitName,
    beside: Arc<Mutex<Vec<PathBuf>>>,
    touched: Arc<Touched>,
    requests: Sender<Asked>,
    heard: Arc<Heard>,
    over: Arc<AtomicBool>,
) -> Option<notify::RecommendedWatcher> {
    // Every spelling: FSEvents reports `/private/var` for a watch armed on `/var`.
    let commons = roots_of(common_dir);
    let folders: Vec<PathBuf> = commons
        .iter()
        .map(|common| common.join("worktrees"))
        .collect();
    let mut backend = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        heard.record(&res);
        let Some(event) = written(res) else {
            return;
        };
        let went = ENDS_WITH_FOLDER && leaves(&event.kind);
        let names: Vec<GitName> = event
            .paths
            .iter()
            .filter_map(|path| staged(&commons, &folders, path))
            .collect();
        if names.contains(&own) {
            let _ = requests.send(Asked::Soon);
        }
        if !names.is_empty() && touched.showing.load(Ordering::Relaxed) {
            lock(&touched.names).extend(names);
            let _ = requests.send(Asked::Tally);
        }
        if event
            .paths
            .iter()
            .any(|path| folders.iter().any(|folder| lists(folder, path)))
        {
            over.fetch_or(went, Ordering::Relaxed);
            let _ = requests.send(Asked::Relist);
        } else if (event.paths.iter()).any(|path| lock(&beside).contains(path)) {
            over.fetch_or(went, Ordering::Relaxed);
            let _ = requests.send(Asked::Refresh);
        } else if (event.paths.iter()).any(|path| refreshes(&commons, &folders, path)) {
            let _ = requests.send(Asked::Refresh);
        }
    })
    .ok()?;
    watch_one(
        &mut backend,
        notify::PathOp::watch_non_recursive(common_dir),
    )?;
    Some(backend)
}

/// Whether a change at `path` can add or remove a worktree: `worktrees`, one of
/// its folders, or the `gitdir` git writes into one.
fn lists(folder: &Path, path: &Path) -> bool {
    path.strip_prefix(folder).is_ok_and(|rest| {
        let mut parts = rest.components();
        match (parts.next(), parts.next(), parts.next()) {
            (_, None, _) => true,
            (Some(_), Some(name), None) => name.as_os_str() == "gitdir",
            _ => false,
        }
    })
}

/// The git dir whose index or `HEAD` `path` is: the main worktree's in the
/// common dir, or a linked one's in a folder of `worktrees`.
fn staged(commons: &[PathBuf], folders: &[PathBuf], path: &Path) -> Option<GitName> {
    let named = |name: &std::ffi::OsStr| name == "index" || name == "HEAD";
    if within(commons, path).is_some_and(|rest| named(rest.as_os_str())) {
        return Some(None);
    }
    let rest = within(folders, path)?;
    let mut parts = rest.components();
    match (parts.next(), parts.next(), parts.next()) {
        (Some(folder), Some(name), None) if named(name.as_os_str()) => {
            Some(Some(folder.as_os_str().to_os_string()))
        }
        _ => None,
    }
}

/// Whether `path` is a worktree's `HEAD` or lock: the main one's `HEAD` in the
/// common dir, or a linked one's `HEAD` or `locked` in a folder of `worktrees`.
fn refreshes(commons: &[PathBuf], folders: &[PathBuf], path: &Path) -> bool {
    if within(commons, path) == Some(Path::new("HEAD")) {
        return true;
    }
    within(folders, path).is_some_and(|rest| {
        let mut parts = rest.components();
        matches!(
            (parts.next(), parts.next().map(|name| name.as_os_str()), parts.next()),
            (Some(_), Some(name), None) if name == "HEAD" || name == "locked"
        )
    })
}

/// Watch `worktrees` and each of its folders, again on every arm: inotify drops a
/// watch with its folder, and git deletes an empty `worktrees`.
fn watch_listing(listing: &mut Listing, folder: &Path) {
    watch_found(listing, || listing_folders(folder));
}

/// `worktrees` and the folders in it, or nothing while it is not there.
fn listing_folders(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if folder.is_dir() {
        found.push(folder.to_path_buf());
        if let Ok(entries) = std::fs::read_dir(folder) {
            found.extend(
                entries
                    .flatten()
                    .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                    .map(|entry| entry.path()),
            );
        }
    }
    found.sort();
    found
}

/// Watch what `read` finds, and read again for a folder made before the watches
/// stood. At most [`PASSES`] reads, and what the last one found is watched.
fn watch_found(listing: &mut Listing, mut read: impl FnMut() -> Vec<PathBuf>) {
    let mut found = read();
    for pass in 1..=PASSES {
        let old = std::mem::take(&mut listing.listed);
        listing.listed = listing.rewatch(old, found.clone());
        if pass == PASSES {
            break;
        }
        let now = read();
        if now == found {
            break;
        }
        found = now;
    }
}

/// What the arming thread keeps to count the tallies while the rows are shown.
/// Built on that thread, which every [`Worktree`] here stays on.
struct Counting {
    /// Git dirs the listing watcher saw an index or `HEAD` written in.
    touched: Arc<Touched>,
    /// The pane's own repository, which commits are counted against.
    own: Option<gix::Repository>,
    own_key: PathBuf,
    own_git: PathBuf,
    hash: gix::hash::Kind,
    /// [`Shared::recounts`] at the last count of every worktree.
    recounts: u64,
    /// The common dir, canonical, which is the main worktree's git dir.
    common: PathBuf,
    /// Each worktree opened for counting, by key, while the rows are shown.
    trees: HashMap<PathBuf, Worktree>,
    /// Each worktree's index and `HEAD` as last seen, by key, so a rewrite
    /// that changed neither counts nothing.
    prints: HashMap<PathBuf, (IndexWatch, Option<gix::ObjectId>)>,
    /// What the last count of commits measured against.
    base: Base,
    /// The commits each `HEAD` has past `base`, `None` where the count failed.
    /// Emptied when `base` moves. Kept while the rows are hidden, as `sides` is.
    aheads: HashMap<gix::ObjectId, Option<u32>>,
    /// The `HEAD` each worktree's commits were last counted at, by key.
    counted_at: HashMap<PathBuf, Option<gix::ObjectId>>,
    /// What each worktree's drift was last counted from, by key. Kept while the
    /// rows are hidden, so opening them again counts only what moved.
    sides: HashMap<PathBuf, Sides>,
    /// Whether the last pass ran out of time with drifts left to count.
    unfinished: bool,
}

/// What every worktree's commits are counted against.
#[derive(Default, PartialEq, Eq)]
struct Base {
    /// The pane's own `HEAD`.
    head: Option<gix::ObjectId>,
    /// The `shallow` file: deepening a clone moves no commit.
    shallow: Option<Fingerprint>,
}

/// What a drift is counted from.
#[derive(PartialEq, Eq)]
struct Sides {
    branch: Option<String>,
    /// The upstream's commit and `HEAD`, or `None` with nothing to count.
    ends: Option<(gix::ObjectId, gix::ObjectId)>,
    /// The `shallow` file: deepening a clone moves neither commit.
    shallow: Option<Fingerprint>,
}

impl Counting {
    fn new(workdir: &Path, touched: Arc<Touched>) -> Self {
        let own = git::open(workdir).ok();
        let own_git = own
            .as_ref()
            .map_or_else(|| workdir.join(".git"), |repo| repo.git_dir().to_path_buf());
        let common = own
            .as_ref()
            .map_or_else(PathBuf::new, |repo| canonical(repo.common_dir()));
        Self {
            touched,
            own,
            own_key: canonical(workdir),
            own_git,
            hash: git::object_hash_at(workdir),
            recounts: 0,
            common,
            trees: HashMap::new(),
            prints: HashMap::new(),
            base: Base::default(),
            aheads: HashMap::new(),
            counted_at: HashMap::new(),
            sides: HashMap::new(),
            unfinished: false,
        }
    }

    /// While the rows are shown, count what moved: the changed lines first, then
    /// the commits and the drifts, since those can walk the whole history.
    fn count(
        &mut self,
        workdir: &Path,
        shared: &Mutex<Shared>,
        armed: bool,
        look: bool,
        wake: &(dyn Fn() + Send + Sync),
    ) {
        if let Some(trees) = self.count_tallies(workdir, shared, armed, look, wake) {
            let ahead = self.count_ahead(&trees);
            let moved = lock(shared).hold_ahead(&ahead);
            if moved {
                wake();
            }
            self.count_drifts(&trees, shared, look, wake);
        }
    }

    /// Count the drift of each of `trees` whose branch, `HEAD` or upstream moved.
    /// Past one step the rest wait for the next pass, behind what was asked for
    /// meanwhile.
    fn count_drifts(
        &mut self,
        trees: &[Tree],
        shared: &Mutex<Shared>,
        look: bool,
        wake: &(dyn Fn() + Send + Sync),
    ) {
        let began = Instant::now();
        let listed = |key: &PathBuf| trees.iter().any(|tree| &tree.key == key);
        self.sides.retain(|key, _| listed(key));
        self.unfinished = false;
        let shallow = self.base.shallow;
        let mut counted = Vec::new();
        for tree in trees {
            let sides = self.sides_of(tree, shallow);
            let last = lock(shared).drifts.get(&tree.key).cloned();
            // A count that failed left no entry. It is taken again on a timed look
            // and not before, or a slow one would keep the rest waiting.
            let failed = last.is_none();
            if !(failed && look) && self.sides.get(&tree.key) == Some(&sides) {
                continue;
            }
            if began.elapsed() > PULSE_STEP {
                self.unfinished = true;
                break;
            }
            // Opened for one count, or the packs a long history maps stay in memory.
            let drift = sides
                .ends
                .and_then(|_| Worktree::discover(&tree.workdir).ok())
                .and_then(|opened| opened.drift(last.and_then(|last| last.drift).as_ref()));
            let now = tracked(&sides, drift);
            self.sides.insert(tree.key.clone(), sides);
            counted.push((tree.key.clone(), now));
        }
        let mut shared = lock(shared);
        shared.drifts.retain(|key, _| listed(key));
        shared.drift_counts += counted.len() as u64;
        let mut moved = false;
        for (key, now) in counted {
            moved |= redraws(shared.drifts.get(&key), now.as_ref());
            match now {
                Some(now) => shared.drifts.insert(key, now),
                None => shared.drifts.remove(&key),
            };
        }
        shared.tally_reads += u64::from(moved);
        if self.unfinished {
            let _ = shared.requests.send(Asked::Tally);
        }
        drop(shared);
        if moved {
            wake();
        }
    }

    /// What `tree`'s drift would be counted from now.
    fn sides_of(&mut self, tree: &Tree, shallow: Option<Fingerprint>) -> Sides {
        let opened = self.open(tree);
        let upstream = opened.and_then(Worktree::upstream_id);
        Sides {
            branch: opened.and_then(Worktree::branch),
            ends: upstream.zip(opened.and_then(Worktree::head_id)),
            shallow,
        }
    }

    /// Count every other worktree when the rows open or
    /// the worktrees are armed again, and otherwise those written whose step is
    /// over. A worktree whose index or `HEAD` was rewritten is written only
    /// when either changed. With `look` every worktree's is looked at, whether
    /// or not an event named it. Hands back the worktrees when their commits or
    /// a drift may have moved too, and `None` with the rows hidden.
    fn count_tallies(
        &mut self,
        workdir: &Path,
        shared: &Mutex<Shared>,
        armed: bool,
        look: bool,
        wake: &(dyn Fn() + Send + Sync),
    ) -> Option<Vec<Tree>> {
        let touched = std::mem::take(&mut *lock(&self.touched.names));
        let (trees, recounts, hide, focus, opening) = {
            let mut held = lock(shared);
            if !held.showing {
                held.stale.clear();
                drop(held);
                self.trees.clear();
                self.prints.clear();
                self.unfinished = false;
                return None;
            }
            let trees: Vec<Tree> = held
                .others
                .iter()
                .filter(|other| other.reach == Reach::Open)
                .map(|other| Tree {
                    key: other.key.clone(),
                    workdir: other.workdir.clone(),
                    git_dir: other.git_dir.clone(),
                })
                .collect();
            let opening = armed || held.recounts != self.recounts;
            if opening {
                // Cleared here and not after the count: what comes due while it
                // runs was not in it.
                held.stale.clear();
            }
            (
                trees,
                held.recounts,
                held.hide.clone(),
                held.focus.clone(),
                opening,
            )
        };
        // The pane's own is watched for its `HEAD` only: the header counts its
        // changes.
        let own = Tree {
            key: self.own_key.clone(),
            workdir: workdir.to_path_buf(),
            git_dir: self.own_git.clone(),
        };
        let now = Instant::now();
        // Read on every pass: git can write the index before it moves the ref,
        // and FSEvents can fold the write after into that one event.
        let base_moved = self.read_base();
        if opening {
            self.recounts = recounts;
            // Opened afresh: a worktree removed and added again at the same
            // folder can have another git dir.
            self.trees.clear();
            self.prints.clear();
            for tree in trees.iter().chain([&own]) {
                self.moved(tree, true);
            }
            #[cfg(test)]
            {
                let midway = lock(shared).midway.take();
                midway.into_iter().for_each(|midway| midway());
            }
            let (counted, files) = self.count_all(&trees, hide.as_ref(), focus.as_deref());
            let late = self.late(&trees);
            let mut shared = lock(shared);
            if shared.focus == focus {
                shared.files = files;
            }
            // One that failed is tried again each time the rows open.
            self.aheads.retain(|_, ahead| ahead.is_some());
            let there: HashSet<&PathBuf> = counted.iter().map(|(key, _)| key).collect();
            shared.tallies.retain(|key, _| there.contains(key));
            shared.hold(counted);
            shared.uncounted.extend(late);
            shared.tally_reads += 1;
            drop(shared);
            wake();
            return Some(trees);
        }
        let any = look || !touched.is_empty();
        for tree in trees.iter().chain([&own]).filter(|_| any) {
            let named = touched.contains(&self.git_name(&tree.git_dir));
            if (named || look) && self.moved(tree, named) {
                stale(&mut lock(shared), &tree.key, now);
            }
        }
        let due: Vec<&Tree> = {
            let mut shared = lock(shared);
            let due: Vec<PathBuf> = shared
                .stale
                .iter()
                .filter(|(_, at)| **at <= now)
                .map(|(key, _)| key.clone())
                .collect();
            for key in &due {
                shared.stale.remove(key);
            }
            trees
                .iter()
                .filter(|tree| due.contains(&tree.key))
                .collect()
        };
        if due.is_empty() {
            return (any || base_moved || self.unfinished).then_some(trees);
        }
        let (counted, files) = self.count_all(due, hide.as_ref(), focus.as_deref());
        let late = self.late(&trees);
        let mut shared = lock(shared);
        shared.hold(counted);
        shared.uncounted.extend(late);
        // Unless the cursor moved on while they were listed.
        if let Some(files) = files.filter(|files| shared.focus.as_ref() == Some(&files.key)) {
            shared.files = Some(files);
        }
        shared.tally_reads += 1;
        drop(shared);
        wake();
        Some(trees)
    }

    /// The tallies of `trees`, and the files of the one keyed `focus`.
    fn count_all<'t>(
        &mut self,
        trees: impl IntoIterator<Item = &'t Tree>,
        hide: Option<&crate::Hidden>,
        focus: Option<&Path>,
    ) -> (Vec<(PathBuf, Tally)>, Option<Files>) {
        let mut files = None;
        let mut counted = Vec::new();
        for tree in trees {
            let listing = focus == Some(tree.key.as_path());
            if let Some((tally, listed)) = self.tally(tree, hide, listing) {
                counted.push((tree.key.clone(), tally));
                files = files.or(listed);
            }
        }
        (counted, files)
    }

    /// Whether the worktree's index or `HEAD` changed since it was last seen. An
    /// index that cannot be read counts as a change only when an event `named`
    /// it: a worktree can have none, and would count at every look.
    fn moved(&mut self, tree: &Tree, named: bool) -> bool {
        let head = self.open(tree).and_then(Worktree::head_id);
        let hash = self.hash;
        let (index, seen) = self
            .prints
            .entry(tree.key.clone())
            .or_insert_with(|| (IndexWatch::at(tree.git_dir.join("index"), hash), None));
        let was = index.read();
        let rewritten = index.moved() && (named || was || index.read());
        let moved = rewritten || *seen != head;
        *seen = head;
        moved
    }

    /// How the listing watcher names `git_dir`: `None` for the common dir.
    fn git_name(&self, git_dir: &Path) -> GitName {
        (canonical(git_dir) != self.common).then(|| git_dir.file_name().map(ToOwned::to_owned))?
    }

    /// The worktree, opened once while the rows are shown.
    fn open(&mut self, tree: &Tree) -> Option<&Worktree> {
        if !self.trees.contains_key(&tree.key) {
            let opened = Worktree::discover(&tree.workdir).ok()?;
            // Discovery goes on upward from a folder that is no worktree yet, or
            // no longer one, and finds the one around it.
            if !git::same_dir(opened.workdir(), &tree.workdir) {
                return None;
            }
            self.trees.insert(tree.key.clone(), opened);
        }
        self.trees.get(&tree.key)
    }

    /// The worktree's unstaged lines, as its own pane measures them. Its commits
    /// are left at zero, for [`Counting::count_ahead`].
    /// With `list`, also its files, as [`Files`] holds them.
    fn tally(
        &mut self,
        tree: &Tree,
        hide: Option<&crate::Hidden>,
        list: bool,
    ) -> Option<(Tally, Option<Files>)> {
        let opened = self.open(tree)?;
        let mut tally = Tally::default();
        let mut rows = Vec::new();
        let mut broken = false;
        let options = crate::ChangeOptions {
            hide,
            ..crate::ChangeOptions::default()
        };
        for change in opened.changes_with(options).ok()?.flatten() {
            tally.files = tally.files.saturating_add(1);
            let measured = opened.measure(&change);
            if list {
                let churn = measured
                    .as_ref()
                    .ok()
                    .filter(|span| !span.noted(&change.kind))
                    .map(|span| (span.added, span.removed));
                let written = std::fs::symlink_metadata(change.disk_path(&tree.workdir))
                    .and_then(|meta| meta.modified())
                    .ok();
                rows.push((
                    written,
                    FileRow {
                        churn,
                        path: change.path,
                        kind: change.kind,
                    },
                ));
            }
            match measured {
                Ok(span) => {
                    tally.added = tally.added.saturating_add(span.added);
                    tally.removed = tally.removed.saturating_add(span.removed);
                }
                Err(_) => {
                    broken = true;
                    if !list {
                        break;
                    }
                }
            }
        }
        if broken {
            // A total short one file is not the worktree's total: blank, as the
            // header's.
            (tally.added, tally.removed) = (0, 0);
        }
        let files = list.then(|| {
            // The newest first; a file gone has no time and goes last.
            rows.sort_by(|(a, row_a), (b, row_b)| {
                b.cmp(a).then_with(|| row_a.path.cmp(&row_b.path))
            });
            let more = rows.len().saturating_sub(FILE_ROWS);
            rows.truncate(FILE_ROWS);
            Files {
                key: tree.key.clone(),
                rows: rows.into_iter().map(|(_, row)| row).collect(),
                more,
            }
        });
        Some((tally, files))
    }

    /// Read what commits are counted against again, and say whether it moved.
    fn read_base(&mut self) -> bool {
        let base = Base {
            head: self.own.as_ref().and_then(|repo| git::head(repo).ok()),
            shallow: fingerprint(&self.common.join("shallow")),
        };
        let moved = base != self.base;
        if moved {
            self.aheads.clear();
        }
        self.base = base;
        moved
    }

    /// The worktrees whose `HEAD` moved since their commits were counted.
    fn late(&mut self, trees: &[Tree]) -> Vec<PathBuf> {
        let moved = |tree: &&Tree| {
            let head = self.open(tree).and_then(Worktree::head_id);
            self.counted_at.get(&tree.key) != Some(&head)
        };
        let late: Vec<&Tree> = trees.iter().filter(moved).collect();
        late.into_iter().map(|tree| tree.key.clone()).collect()
    }

    /// Count each worktree's commits past the pane's own `HEAD`, once for each
    /// `HEAD` not counted yet, since a count can walk the whole history. One
    /// that failed is left out.
    fn count_ahead(&mut self, trees: &[Tree]) -> HashMap<PathBuf, u32> {
        self.counted_at = trees
            .iter()
            .map(|tree| {
                let head = self.open(tree).and_then(Worktree::head_id);
                (tree.key.clone(), head)
            })
            .collect();
        let wanted: HashSet<gix::ObjectId> = self.counted_at.values().copied().flatten().collect();
        self.aheads.retain(|id, _| wanted.contains(id));
        let due: Vec<gix::ObjectId> = wanted
            .into_iter()
            .filter(|id| !self.aheads.contains_key(id))
            .collect();
        // Opened for one pass, or the packs a long history maps stay in memory.
        if !due.is_empty()
            && let Some(own) = self.base.head
            && let Ok(repo) = git::open(&self.own_git)
        {
            let counts = git::ahead_behind_each(&repo, &due, own).unwrap_or_default();
            let mut counts = counts.into_iter();
            for id in &due {
                let count = counts.next().and_then(Result::ok);
                // With no common ancestor it would be the whole history.
                let ahead = count.map(|(ahead, _)| match ahead {
                    0 => 0,
                    _ if git::merge_base(&repo, own, *id).is_none() => 0,
                    _ => capped(ahead),
                });
                self.aheads.insert(*id, ahead);
            }
        }
        let ahead = |head: Option<gix::ObjectId>| match head.filter(|_| self.base.head.is_some()) {
            Some(id) => self.aheads.get(&id).copied().flatten(),
            // With no commit on one side there is nothing to count.
            None => Some(0),
        };
        let counted = self.counted_at.iter();
        counted
            .filter_map(|(key, head)| Some((key.clone(), ahead(*head)?)))
            .collect()
    }
}

/// What a count from `sides` came to, or `None` when it failed. It reads `HEAD`
/// again, so after a checkout in between it is another branch's: no answer.
fn tracked(sides: &Sides, drift: Option<Drift>) -> Option<Tracked> {
    let drift = drift.filter(|drift| drift.is_on(sides.branch.as_deref()));
    let done = sides.ends.is_none() || drift.is_some();
    done.then(|| Tracked {
        branch: sides.branch.clone(),
        drift,
    })
}

/// Whether a row that has `was` draws or folds otherwise with `now`. The branch
/// counts too, since a row drops what was counted on another one.
fn redraws(was: Option<&Tracked>, now: Option<&Tracked>) -> bool {
    let shown = |it: &Tracked| {
        let marks = it.drift.as_ref().and_then(Drift::drawn);
        (it.branch.clone(), marks.map(|(_, a, b)| (a, b)))
    };
    was.map(shown) != now.map(shown)
}

/// A worktree [`Counting`] reads: its key, its folder and its git dir.
struct Tree {
    key: PathBuf,
    workdir: PathBuf,
    git_dir: PathBuf,
}

/// One worktree the listing found, not the pane's own.
struct Found {
    workdir: PathBuf,
    key: PathBuf,
    git_dir: PathBuf,
    head: Head,
    reach: Reach,
    locked: Option<String>,
}

/// List the other worktrees, decide each one's coverage, and arm.
fn arm(
    workdir: &Path,
    session: &impl Fn(&Path) -> bool,
    shared: &Arc<Mutex<Shared>>,
    listing: &mut Listing,
    requests: &Sender<Asked>,
    wake: &Arc<dyn Fn() + Send + Sync>,
) {
    // Dropped first and outside the lock: a watcher's drop waits for its event
    // thread, which can be waiting on the lock in `pulse`. On Linux the old watches
    // would also count against the budget twice.
    let old = std::mem::take(&mut lock(shared).watches);
    drop(old);
    lock(shared).over.store(false, Ordering::Relaxed);
    let mut found = others_of(workdir);
    // Sessions first, then the most recently written.
    found.sort_by_cached_key(|found| {
        (
            std::cmp::Reverse(session(&found.workdir)),
            std::cmp::Reverse(written_at(&found.git_dir)),
        )
    });
    // The folders holding the worktrees, each watched without recursion, take
    // one unit apiece before any worktree is watched.
    let mut beside = Vec::new();
    let mut holders = Vec::new();
    for found in &found {
        if let (Some(holder), Some(name)) = (found.workdir.parent(), found.workdir.file_name()) {
            for spelling in roots_of(holder) {
                beside.push(spelling.join(name));
                if !holders.contains(&spelling) {
                    holders.push(spelling);
                }
            }
        }
    }
    let mut left = budget().saturating_sub(holders.len() as u64);
    // Before any worktree is watched, or one made again in between would go
    // unheard.
    let told = Arc::clone(&lock(shared).beside);
    *lock(&told) = beside;
    let holders = holders
        .into_iter()
        .filter(|holder| holder.is_dir())
        .collect();
    let old = std::mem::take(&mut listing.held);
    listing.held = listing.rewatch(old, holders);
    // Every worktree of one repository shares its object format.
    let hash = git::object_hash_at(workdir);
    let mut rows = std::mem::take(&mut lock(shared).rows);
    let mut kept = HashMap::new();
    let mut watches = Vec::new();
    let mut others = Vec::new();
    let mut unready = false;
    for found in found {
        let row = rows
            .remove(&found.key)
            .unwrap_or_else(|| Arc::new(Mutex::new(Pulse::new(Instant::now()))));
        let mut coverage = Coverage::Unwatched;
        if found.reach != Reach::Open {
            // Listed, not watched: only what makes its folder a worktree is heard.
            if let Some(watch) = whole_watch(&found.workdir, requests) {
                watches.push(watch);
                unready = true;
            }
        } else if let Some(units) = files_units(&found.workdir, left)
            && let Some(watch) = files_watch(&found.workdir, &found.key, &row, shared, wake)
        {
            left -= units;
            watches.push(watch);
            coverage = Coverage::Files;
        } else if left >= COMMITS_UNITS
            && let Some(watch) = commits_watch(&found.git_dir, &found.key, &row, hash, shared, wake)
        {
            left -= COMMITS_UNITS;
            watches.push(watch);
            coverage = Coverage::Commits;
        }
        kept.insert(found.key.clone(), row);
        others.push(Other {
            workdir: found.workdir,
            coverage,
            head: found.head,
            reach: found.reach,
            locked: found.locked,
            key: found.key,
            git_dir: found.git_dir,
        });
    }
    others.sort_by(|a, b| a.key.cmp(&b.key));
    {
        let mut shared = lock(shared);
        shared.rows = kept;
        shared.watches = watches;
        shared.others = others;
        shared.left = left;
        shared.arms += 1;
    }
    if unready {
        // Written between the listing and its watch.
        let _ = requests.send(Asked::Refresh);
    }
    wake();
}

/// While the rows are shown or the sessions wanted, watch each worktree's
/// session registry, the pane's own first, and the places, and read every
/// worktree's sessions; otherwise drop the watch. A registry folder not made yet is seen through the shared
/// folder above it, so a change there is filtered to this repository's keys.
/// Past the units the last arm left, a registry is read but not watched. A
/// timed read, which nobody `asked` for, wakes the pane only for a change. False
/// when the registrations could not be read.
fn read_agents(
    workdir: &Path,
    state: Option<&Path>,
    directories: &Directories,
    shared: &Mutex<Shared>,
    requests: &Sender<Asked>,
    asked: bool,
    wake: &(dyn Fn() + Send + Sync),
) -> bool {
    let (reading, wanted, left, trees, sought) = {
        let shared = lock(shared);
        let trees: Vec<(PathBuf, PathBuf)> =
            std::iter::once((canonical(workdir), workdir.to_path_buf()))
                .chain(
                    shared
                        .others
                        .iter()
                        .filter(|other| other.reach == Reach::Open)
                        .map(|other| (other.key.clone(), other.workdir.clone())),
                )
                .collect();
        let reading = shared.showing || shared.sessions;
        let sought = shared.sought.clone();
        (reading, shared.sessions, shared.left, trees, sought)
    };
    let registries: Vec<(PathBuf, Registry)> = match state.filter(|_| reading) {
        Some(root) => trees
            .into_iter()
            .filter_map(|(key, tree)| Some((key, Registry::open(root, &tree).ok()?)))
            .collect(),
        None => Vec::new(),
    };
    // The places come second: a session moving between worktrees is told by
    // its place, not by its registry.
    let mut dirs: Vec<PathBuf> = registries
        .iter()
        .map(|(_, registry)| registry.dir().to_path_buf())
        .collect();
    if let Some(root) = state.filter(|_| !dirs.is_empty()) {
        dirs.insert(1, Whereabouts::open(root).dir().to_path_buf());
        dirs.insert(2, Subagents::open(root).dir().to_path_buf());
    }
    let targets = registry_targets(&dirs, left);
    let kept = lock(shared).registry.as_ref().is_some_and(|watch| {
        watch.dirs == dirs && watch.targets == targets && !watch.lost.load(Ordering::Relaxed)
    });
    if !kept {
        // Dropped outside the lock, as in `arm`.
        let old = lock(shared).registry.take();
        drop(old);
        let registry = registry_watch(
            dirs.clone(),
            targets.clone(),
            registry_above(&dirs, &targets, left),
            requests,
        );
        lock(shared).registry = registry;
        // A registry made while this armed is watched by the next read, and
        // that read sees what was written into it meanwhile.
        if registry_targets(&dirs, left) != targets {
            let _ = requests.send(Asked::Agents);
        }
    }
    // Kept while hidden, so the menu opens on the last read rather than none.
    if !reading {
        return true;
    }
    let placed = state.map_or_else(Vec::new, |root| Registry::placed_now(root, directories));
    let agents: HashMap<PathBuf, Vec<Agent>> = registries
        .iter()
        .map(|(key, registry)| (key.clone(), agents_of(registry, &placed)))
        .collect();
    let started = state.map_or_else(Vec::new, |root| {
        Subagents::open(root).reading(directories.clone()).shown()
    });
    let subagents: HashMap<PathBuf, Vec<Subagent>> = registries
        .iter()
        .map(|(key, registry)| {
            let here = started.iter().filter(|it| registry.covers(&it.place));
            (key.clone(), here.cloned().collect())
        })
        .collect();
    let live = lock(shared).live.clone().filter(|_| wanted);
    // Asked with no lock held: a frame takes it.
    let away = live
        .zip(state)
        .zip(registries.first())
        .map(|((live, root), (_, own))| away_of(root, own, &placed, &live));
    let (away, silent) = away.unzip();
    // None where nobody was asked, so an answer from before does not stand.
    let mut silent: HashSet<String> = silent.unwrap_or_default();
    let theirs = started
        .iter()
        .filter(|it| it.runs() && silent.contains(&it.session));
    let theirs: Vec<String> = theirs.map(|it| it.id.clone()).collect();
    silent.extend(theirs);
    let listed = agents.values().flatten();
    let running: HashSet<String> = listed
        .chain(away.iter().flatten().map(|away| &away.agent))
        .map(|agent| &agent.id)
        .chain(started.iter().filter(|it| it.runs()).map(|it| &it.id))
        .filter(|id| !silent.contains(*id))
        .cloned()
        .collect();
    // After the lists, so one that registers between the two is not missed.
    let registered = state.map(Registry::present).transpose();
    let mut shared = lock(shared);
    let read = registered.is_ok();
    let mut went_on = HashMap::new();
    let mut finished = HashSet::new();
    let mut ended: HashSet<String> = match registered {
        Ok(registered) => {
            let registered = registered.unwrap_or_default();
            // One found running before is known too, asked after or not.
            let known = sought.iter().chain(&running).chain(&shared.checked);
            let gone = known.filter(|id| !registered.contains(*id));
            let gone: HashSet<String> = gone.cloned().collect();
            let heirs = gone
                .iter()
                .filter_map(|id| Some((id.clone(), heir(state?, id)?)));
            let runs = |heir: &String| registered.contains(heir) && !silent.contains(heir);
            // One that finished stays ended once its record is tidied away.
            let done = state.map(Subagents::open);
            let is_done = |id: &&String| {
                let on_record = done.as_ref().is_some_and(|it| it.get(id).is_some());
                on_record || shared.finished.contains(*id)
            };
            let ran = |id: &str| shared.subagents.values().flatten().any(|it| it.id == id);
            let alone = heirs
                .clone()
                .filter(|(id, heir)| ran(id) && !registered.contains(heir));
            finished.extend(alone.map(|(id, _)| id));
            finished.extend(gone.iter().filter(is_done).cloned());
            went_on.extend(heirs.filter(|(id, heir)| !finished.contains(id) && runs(heir)));
            gone
        }
        Err(_) => {
            finished = shared.finished.difference(&running).cloned().collect();
            shared.ended.difference(&running).cloned().collect()
        }
    };
    ended.retain(|id| !went_on.contains_key(id));
    // What cannot be read cannot be asked, so one that was silent stays so until it
    // answers.
    if !read && wanted {
        let answers = |id: &String| away.iter().flatten().any(|it| it.agent.id == *id);
        silent.extend(shared.silent.iter().filter(|id| !answers(id)).cloned());
    }
    // A box waits for the read it asked for, changed or not.
    let changed = asked
        || shared.ended != ended
        || shared.went_on != went_on
        || shared.silent != silent
        || shared.agents != agents
        || shared.subagents != subagents
        || away.as_ref().is_some_and(|it| *it != shared.away);
    shared.agents = agents;
    shared.subagents = subagents;
    if let Some(away) = away {
        shared.away = away;
    }
    shared.silent = silent;
    shared.ended = ended;
    shared.went_on = went_on;
    shared.finished = finished;
    shared.checked = running;
    if read {
        shared.checked.extend(sought);
    }
    shared.failed = (!read).then(Instant::now);
    shared.agent_reads += 1;
    drop(shared);
    if changed {
        wake();
    }
    read
}

/// A watch on the session registries, and what it was armed for.
struct RegistryWatch {
    _watcher: notify::RecommendedWatcher,
    /// The registries it covers.
    dirs: Vec<PathBuf>,
    /// The folders it watches: each registry, or the nearest folder above one.
    /// One that failed to arm is left out, so the next read arms it again.
    targets: Vec<PathBuf>,
    /// Watch units it takes.
    units: u64,
    /// Whether a folder it watches went, so one made again there is not heard.
    lost: Arc<AtomicBool>,
}

/// The folders that watch `dirs` without recursion, in order, within `room`
/// units: each one that exists, or else the nearest folder above it, once.
fn registry_targets(dirs: &[PathBuf], room: u64) -> Vec<PathBuf> {
    let mut targets: Vec<PathBuf> = Vec::new();
    for dir in dirs {
        if let Some(target) = dir.ancestors().find(|folder| folder.is_dir())
            && !targets.iter().any(|known| known == target)
        {
            targets.push(target.to_path_buf());
        }
    }
    targets.truncate(usize::try_from(room).unwrap_or(usize::MAX));
    targets
}

/// The folders above `targets`, which hear one go when its own watch does not,
/// within `room` units.
fn registry_above(dirs: &[PathBuf], targets: &[PathBuf], room: u64) -> Vec<PathBuf> {
    let mut above: Vec<PathBuf> = Vec::new();
    if ENDS_WITH_FOLDER {
        for parent in dirs
            .iter()
            .filter(|dir| targets.contains(dir))
            .filter_map(|dir| dir.parent())
        {
            if !targets.iter().chain(&above).any(|known| known == parent) {
                above.push(parent.to_path_buf());
            }
        }
    }
    let left = room.saturating_sub(targets.len() as u64);
    above.truncate(usize::try_from(left).unwrap_or(usize::MAX));
    above
}

/// Watch `targets` for a change in one of `dirs`, and `above` for one of them going.
fn registry_watch(
    dirs: Vec<PathBuf>,
    targets: Vec<PathBuf>,
    above: Vec<PathBuf>,
    requests: &Sender<Asked>,
) -> Option<RegistryWatch> {
    if targets.is_empty() {
        return None;
    }
    // Every spelling: FSEvents reports `/private/var` for a watch armed on `/var`.
    let spellings: Vec<PathBuf> = dirs.iter().flat_map(|dir| roots_of(dir)).collect();
    let folders = above.iter().chain(&targets);
    let watched: Vec<PathBuf> = folders.flat_map(|folder| roots_of(folder)).collect();
    let requests = requests.clone();
    let lost = Arc::new(AtomicBool::new(false));
    // A file in a registry, or a folder on the way to one. Another
    // repository's registry appearing beside them is neither, nor is a watched
    // folder, which Windows names from above for each write in it.
    let known = watched.clone();
    let ours = move |path: &Path| {
        !known.iter().any(|it| it == path)
            && spellings
                .iter()
                .any(|dir| dir.starts_with(path) || path.parent() == Some(dir.as_path()))
    };
    let asks = move || {
        let _ = requests.send(Asked::Agents);
    };
    let heard = listener(ours, watched, Arc::clone(&lost), asks);
    let mut watcher = notify::recommended_watcher(heard).ok()?;
    // One batch: FSEvents restarts its stream once for it, not once a path.
    let ops = above
        .iter()
        .chain(&targets)
        .map(notify::PathOp::watch_non_recursive)
        .collect();
    let failed = change_paths(&mut watcher, ops);
    let mut targets = targets;
    targets.retain(|target| !failed.contains(target));
    let held = above.iter().filter(|it| !failed.contains(it)).count();
    let units = (targets.len() + held) as u64;
    Some(RegistryWatch {
        _watcher: watcher,
        dirs,
        targets,
        units,
        lost,
    })
}

/// The sessions in `registry`'s worktree, of those `placed`, each with its
/// title.
fn agents_of(registry: &Registry, placed: &[(Place, Registration)]) -> Vec<Agent> {
    registry
        .list_among(placed)
        .unwrap_or_default()
        .into_iter()
        .map(|registration| agent_of(registry, registration))
        .collect()
}

fn agent_of(registry: &Registry, registration: Registration) -> Agent {
    Agent {
        title: registry.placed_title(&registration.session),
        active: registry
            .placed_prompt(&registration.session)
            .unwrap_or(registration.written),
        id: registration.session,
        written: registration.written,
    }
}

/// The session `id`, which is not registered, went on as. Not for an agent on
/// record, which has finished.
fn heir(state: &Path, id: &str) -> Option<String> {
    let now = Lineage::open(state).now(id);
    (now != id && Subagents::open(state).get(id).is_none()).then_some(now)
}

/// The sessions `placed` outside the worktree of `own` that are `live`, oldest
/// first, and the ids of those that are not. One socket is one session: a
/// `/clear` leaves its old id registered beside the new one, and the last to
/// register has it. The old one is in neither while the socket is live, nor is
/// one whose folder is gone.
fn away_of(
    root: &Path,
    own: &Registry,
    placed: &[(Place, Registration)],
    live: &Live,
) -> (Vec<Away>, HashSet<String>) {
    let here = own.list_among(placed).unwrap_or_default();
    let servers = Servers::open(root);
    let mut elsewhere: Vec<&(Place, Registration)> = placed
        .iter()
        .filter(|(_, one)| here.iter().all(|own| own.session != one.session))
        .collect();
    elsewhere.sort_by(|(_, a), (_, b)| (a.written, &a.session).cmp(&(b.written, &b.session)));
    let (mut found, mut silent) = (Vec::new(), HashSet::new());
    for (place, one) in elsewhere {
        let later = |other: &Registration| {
            other.socket == one.socket
                && (other.written, &other.session) > (one.written, &one.session)
        };
        if !live(&one.socket) {
            silent.insert(one.session.clone());
            continue;
        }
        let replaced = here.iter().any(later) || placed.iter().any(|(_, other)| later(other));
        if !replaced && place.workdir.is_dir() {
            found.push(Away {
                agent: agent_of(own, one.clone()),
                workdir: place.workdir.clone(),
                answers: servers.answers(&one.socket),
            });
        }
    }
    (found, silent)
}

/// Bring each listed worktree's head and lock up to date. False when the set of
/// worktrees, or whether one can be read, changed, or a folder of one went,
/// which takes an arm. A head or a lock wakes the pane only while the rows are
/// shown.
fn refresh(workdir: &Path, shared: &Mutex<Shared>, wake: &(dyn Fn() + Send + Sync)) -> bool {
    let found = others_of(workdir);
    let mut shared = lock(shared);
    shared.refreshes += 1;
    let same = !shared.over.load(Ordering::Relaxed)
        && found.len() == shared.others.len()
        && found.iter().all(|found| {
            shared
                .others
                .iter()
                .any(|other| other.key == found.key && other.reach == found.reach)
        });
    if !same {
        return false;
    }
    let mut changed = false;
    for found in found {
        if let Some(other) = shared
            .others
            .iter_mut()
            .find(|other| other.key == found.key)
        {
            changed |= other.head != found.head || other.locked != found.locked;
            other.head = found.head;
            other.locked = found.locked;
        }
    }
    let showing = shared.showing;
    drop(shared);
    if changed && showing {
        wake();
    }
    true
}

/// How many times in a row a read of the sessions that failed is made again.
const RETRIES: u8 = 3;

/// How often the listing is read again while the rows are shown.
const REREAD: Duration = Duration::from_secs(3);

/// How the listing watcher names `workdir`'s git dir, read from its `.git`: a
/// folder, or a file naming the common dir, is the main worktree's.
fn own_name(workdir: &Path, common_dir: &Path) -> GitName {
    let named = std::fs::read_to_string(workdir.join(".git")).ok()?;
    let git_dir = workdir.join(named.trim().strip_prefix("gitdir:")?.trim());
    (canonical(&git_dir) != canonical(common_dir))
        .then(|| git_dir.file_name().map(ToOwned::to_owned))?
}

/// The watch units a commits-only watch takes: its git dir and its `logs`.
const COMMITS_UNITS: u64 = 2;

/// Every worktree of `workdir`'s repository but its own.
fn others_of(workdir: &Path) -> Vec<Found> {
    let own = canonical(workdir);
    let mut found: Vec<Found> = git::worktrees_of(workdir)
        .into_iter()
        .filter(|checkout| !checkout.own)
        .map(|mut checkout| {
            let (workdir, reach) = match checkout.tree.take() {
                Some(tree) => {
                    let reach = match reach_of(&tree) {
                        Reach::Open if !whole(&tree, &checkout) => Reach::Unreadable,
                        reach => reach,
                    };
                    (tree, reach)
                }
                None => (checkout.git_dir.clone(), Reach::Unreadable),
            };
            Found {
                key: canonical(&workdir),
                workdir,
                git_dir: checkout.git_dir,
                head: checkout.head,
                reach,
                locked: checkout.locked,
            }
        })
        .filter(|found| found.key != own)
        .collect();
    found.sort_by(|a, b| a.key.cmp(&b.key));
    found.dedup_by(|a, b| a.key == b.key);
    found
}

/// Whether the tree at `tree` is there to be read.
fn reach_of(tree: &Path) -> Reach {
    match std::fs::read_dir(tree) {
        Ok(_) => Reach::Open,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Reach::Missing
        }
        Err(_) => Reach::Unreadable,
    }
}

/// Whether git has written every file that makes the folder at `tree` a worktree.
/// `git worktree add` writes them one after another, and the listing names the
/// worktree from the first.
fn whole(tree: &Path, checkout: &git::Checkout) -> bool {
    let written = |file: PathBuf| std::fs::metadata(file).is_ok_and(|meta| meta.len() > 0);
    let git_dir = &checkout.git_dir;
    !checkout.linked
        || [
            tree.join(".git"),
            git_dir.join("commondir"),
            git_dir.join("HEAD"),
        ]
        .into_iter()
        .all(written)
}

/// `path` resolved, or for a folder that is gone its parent resolved and its
/// name joined, so a worktree's key keeps one spelling, as [`Other::key`]
/// spells it: Windows resolves to a
/// `\\?\` path, which sorts apart from git's `C:/` one.
pub fn canonical(path: &Path) -> PathBuf {
    path.canonicalize()
        .ok()
        .or_else(|| {
            let name = path.file_name()?;
            Some(path.parent()?.canonicalize().ok()?.join(name))
        })
        .unwrap_or_else(|| path.to_path_buf())
}

/// The newest of the worktree's index, `HEAD` and `logs/HEAD`.
fn written_at(git_dir: &Path) -> SystemTime {
    ["index", "HEAD", "logs/HEAD"]
        .iter()
        .filter_map(|name| std::fs::metadata(git_dir.join(name)).ok()?.modified().ok())
        .max()
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// The watch units left for every other worktree together.
fn budget() -> u64 {
    if cfg!(target_os = "linux") {
        let most = std::fs::read_to_string("/proc/sys/fs/inotify/max_user_watches")
            .ok()
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(INOTIFY_DEFAULT);
        most / INOTIFY_SHARE
    } else {
        UNITS_ELSEWHERE
    }
}

/// The units a whole-tree watch on `tree` takes, or `None` once past `room`.
fn files_units(tree: &Path, room: u64) -> Option<u64> {
    if !cfg!(target_os = "linux") {
        return (room >= 1).then_some(1);
    }
    // inotify takes one watch for every folder, ignored ones included.
    let mut folders = 0u64;
    let mut pending = vec![tree.to_path_buf()];
    while let Some(folder) = pending.pop() {
        folders += 1;
        if folders > room {
            return None;
        }
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                pending.push(entry.path());
            }
        }
    }
    Some(folders)
}

/// A recursive watch on `tree` that counts a write the pane would list into
/// `row`.
fn files_watch(
    tree: &Path,
    key: &Path,
    row: &Row,
    shared: &Arc<Mutex<Shared>>,
    wake: &Arc<dyn Fn() + Send + Sync>,
) -> Option<notify::RecommendedWatcher> {
    let repo = git::open(tree).ok()?;
    let excludes = excludes_of(&repo).ok()?;
    let mut judge = Judge {
        roots: roots_of(tree),
        repo,
        excludes,
        nested: HashMap::new(),
        ignored: HashMap::new(),
    };
    let key = key.to_path_buf();
    let row = Arc::clone(row);
    let shared = Arc::clone(shared);
    let wake = Arc::clone(wake);
    // Links are not followed, as git does not follow them and the count above does
    // not: inotify would otherwise take a watch for every folder behind one.
    let handler = move |res: notify::Result<notify::Event>| {
        let Some(event) = written(res) else {
            return;
        };
        // A step this worktree already counted takes no judging: a build writes
        // thousands of paths.
        if lock(&row).counted(Instant::now()) {
            return;
        }
        if event.paths.iter().any(|path| judge.listed(path)) {
            pulse(&key, &row, &shared, &*wake);
        }
    };
    let config = notify::Config::default().with_follow_symlinks(false);
    let mut backend = notify::RecommendedWatcher::new(handler, config).ok()?;
    watch_one(&mut backend, notify::PathOp::watch_recursive(tree))?;
    Some(backend)
}

/// A watch on a folder that git has not made a worktree yet, which lists again
/// for what is written in it.
fn whole_watch(tree: &Path, requests: &Sender<Asked>) -> Option<notify::RecommendedWatcher> {
    if !tree.is_dir() {
        return None;
    }
    let requests = requests.clone();
    let mut backend = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if written(res).is_some() {
            let _ = requests.send(Asked::Refresh);
        }
    })
    .ok()?;
    watch_one(&mut backend, notify::PathOp::watch_non_recursive(tree))?;
    Some(backend)
}

/// Non-recursive watches on `git_dir` and its `logs`, for commits and staging.
fn commits_watch(
    git_dir: &Path,
    key: &Path,
    row: &Row,
    hash: gix::hash::Kind,
    shared: &Arc<Mutex<Shared>>,
    wake: &Arc<dyn Fn() + Send + Sync>,
) -> Option<notify::RecommendedWatcher> {
    let key = key.to_path_buf();
    let row = Arc::clone(row);
    let shared = Arc::clone(shared);
    let wake = Arc::clone(wake);
    let mut index = IndexWatch::at(git_dir.join("index"), hash);
    // Seeded, so the first stat refresh after arming is not a write.
    index.moved();
    let mut backend = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Some(event) = written(res) else {
            return;
        };
        if committed(&event.paths, &mut index) {
            pulse(&key, &row, &shared, &*wake);
        }
    })
    .ok()?;
    watch_one(&mut backend, notify::PathOp::watch_non_recursive(git_dir))?;
    let logs = git_dir.join("logs");
    if logs.is_dir() {
        let _ = watch_one(&mut backend, notify::PathOp::watch_non_recursive(&logs));
    }
    Some(backend)
}

/// Whether a change at `paths` moved `HEAD` or what the index says. A tool that
/// runs `git status` rewrites the index with nothing staged.
fn committed(paths: &[PathBuf], index: &mut IndexWatch) -> bool {
    let named = |wanted: &str| {
        paths
            .iter()
            .any(|path| path.file_name().is_some_and(|name| name == wanted))
    };
    named("HEAD") || (named("index") && index.moved())
}

/// The event, unless it is an error or a read. Arming reads the git dirs, so on
/// inotify a read counted as a change re-arms the list watch without end.
fn written(res: notify::Result<notify::Event>) -> Option<notify::Event> {
    res.ok()
        .filter(|event| !matches!(event.kind, notify::EventKind::Access(_)))
}

/// Count a write into `row`, waking the pane when the header's pulse changed,
/// or the row did while the rows are shown.
fn pulse(
    key: &Path,
    row: &Mutex<Pulse<ROW_CELLS>>,
    shared: &Mutex<Shared>,
    wake: &(dyn Fn() + Send + Sync),
) {
    let now = Instant::now();
    let moved = lock(row).hit(now);
    let mut shared = lock(shared);
    let changed = shared.pulse.hit(now) || (moved && shared.showing);
    if shared.showing {
        stale(&mut shared, key, now);
    }
    drop(shared);
    if changed {
        wake();
    }
}

/// Count `key` again once the 700 ms step a write at `now` fell in is over, so
/// the step's later writes, which the pulse does not judge, are counted too.
fn stale(shared: &mut Shared, key: &Path, now: Instant) {
    if !shared.stale.contains_key(key) {
        shared.stale.insert(key.to_path_buf(), now + PULSE_STEP);
        let _ = shared.requests.send(Asked::Tally);
    }
}

/// Decides, on the watch thread, whether a written path is one the pane lists.
struct Judge {
    /// Every spelling of the tree, the canonical one last.
    roots: Vec<PathBuf>,
    repo: gix::Repository,
    excludes: gix::worktree::Stack,
    /// Folders known to be, or not to be, the top of a nested repository.
    nested: HashMap<PathBuf, bool>,
    /// Folders known to be, or not to be, excluded.
    ignored: HashMap<PathBuf, bool>,
}

/// Folders each of [`Judge`]'s caches remembers before it starts again.
const FOLDERS_KEPT: usize = 4096;

impl Judge {
    fn listed(&mut self, path: &Path) -> bool {
        let Some(rela) = within(&self.roots, path) else {
            return false;
        };
        if rela.as_os_str().is_empty()
            || rela
                .components()
                .any(|part| part == Component::Normal(".git".as_ref()))
        {
            return false;
        }
        // Before the nested check: a build writes deep under one ignored folder.
        if self.under_ignored(rela) || self.in_nested(rela) {
            return false;
        }
        use gix::index::entry::Mode;
        // Not `is_dir`, which follows a link: a link to a folder is a file to git.
        // A path already gone may have been either, and `target/` matches only a folder.
        let modes: &[Mode] = match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.is_dir() => &[Mode::DIR],
            Ok(_) => &[Mode::FILE],
            Err(_) => &[Mode::FILE, Mode::DIR],
        };
        !modes
            .iter()
            .any(|&mode| git::excluded_path(&mut self.excludes, &self.repo, rela, mode))
    }

    /// Whether a folder above `rela` is excluded, which excludes everything under it.
    fn under_ignored(&mut self, rela: &Path) -> bool {
        if self.ignored.len() > FOLDERS_KEPT {
            self.ignored.clear();
        }
        let Some(parent) = rela.parent() else {
            return false;
        };
        let mut folder = PathBuf::new();
        for part in parent.components() {
            folder.push(part);
            let ignored = match self.ignored.get(&folder) {
                Some(&ignored) => ignored,
                None => {
                    let ignored = git::excluded_path(
                        &mut self.excludes,
                        &self.repo,
                        &folder,
                        gix::index::entry::Mode::DIR,
                    );
                    self.ignored.insert(folder.clone(), ignored);
                    ignored
                }
            };
            if ignored {
                return true;
            }
        }
        false
    }

    /// Whether a folder above `rela`, inside the tree, holds its own `.git`.
    fn in_nested(&mut self, rela: &Path) -> bool {
        if self.nested.len() > FOLDERS_KEPT {
            self.nested.clear();
        }
        let mut folder = rela.parent();
        while let Some(at) = folder.filter(|at| !at.as_os_str().is_empty()) {
            let root = &self.roots[0];
            let nested = *self
                .nested
                .entry(at.to_path_buf())
                .or_insert_with(|| root.join(at).join(".git").exists());
            if nested {
                return true;
            }
            folder = at.parent();
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder that is gone keeps the spelling it had while it was there.
    #[cfg(unix)]
    #[test]
    fn canonical_gone() {
        let base = std::env::temp_dir().join(format!("vigia-canonical-{}", std::process::id()));
        let real = base.join("real");
        std::fs::create_dir_all(&real).expect("mkdir");
        let link = base.join("link");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&real, &link).expect("symlink");
        let gone = canonical(&link.join("gone"));
        let want = real.canonicalize().expect("real").join("gone");
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(gone, want);
    }

    #[test]
    fn lists_paths() {
        let folder = Path::new("/c/worktrees");
        for path in [
            "/c/worktrees",
            "/c/worktrees/one",
            "/c/worktrees/one/gitdir",
        ] {
            assert!(lists(folder, Path::new(path)), "{path} does not re-list");
        }
        for path in [
            "/c/worktrees/one/locked",
            "/c/worktrees/one/index",
            "/c/worktrees/one/logs/HEAD",
            "/c/index",
        ] {
            assert!(!lists(folder, Path::new(path)), "{path} re-lists");
        }
    }

    #[test]
    fn refresh_paths() {
        let commons = [PathBuf::from("/c")];
        let folders = [PathBuf::from("/c/worktrees")];
        for path in [
            "/c/HEAD",
            "/c/worktrees/one/HEAD",
            "/c/worktrees/one/locked",
        ] {
            assert!(
                refreshes(&commons, &folders, Path::new(path)),
                "{path} does not refresh"
            );
        }
        for path in [
            "/c/index",
            "/c/worktrees/one/index",
            "/c/worktrees/one/logs/HEAD",
            "/c/refs/heads/HEAD",
        ] {
            assert!(
                !refreshes(&commons, &folders, Path::new(path)),
                "{path} refreshes"
            );
        }
    }

    #[test]
    fn index_refresh_quiet() {
        let dir = std::env::temp_dir().join(format!("vigia-committed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        git(&dir, &["init", "-q"]);
        std::fs::write(dir.join("a"), "x\n").expect("write");
        git(&dir, &["add", "a"]);
        git(&dir, &["commit", "-q", "-m", "a"]);
        let paths = [dir.join(".git/index")];
        let mut index = IndexWatch::at(paths[0].clone(), gix::hash::Kind::Sha1);
        index.moved();
        // A new mtime, so the refresh rewrites the index with nothing staged.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(dir.join("a"), "x\n").expect("touch");
        git(&dir, &["update-index", "--really-refresh"]);
        assert!(!committed(&paths, &mut index), "a stat refresh pulsed");
        std::fs::write(dir.join("b"), "y\n").expect("write");
        git(&dir, &["add", "b"]);
        assert!(
            committed(&paths, &mut index),
            "staging a file did not pulse"
        );
        assert!(
            committed(&[dir.join(".git/HEAD")], &mut index),
            "HEAD moving did not pulse"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_units_room() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        assert_eq!(files_units(&here, 0), None, "a tree fitted in no room");
        assert!(
            files_units(&here, u64::MAX).is_some(),
            "a tree did not fit in any room"
        );
    }

    fn listing_on(common: &Path) -> (Listing, mpsc::Receiver<Asked>) {
        let (requests, asked) = mpsc::channel();
        let listing = Listing {
            list: list_watch(
                common,
                None,
                Arc::new(Mutex::new(Vec::new())),
                Arc::default(),
                requests.clone(),
                Arc::new(Heard::default()),
                Arc::default(),
            ),
            listed: Vec::new(),
            held: Vec::new(),
            requests,
            heard: Arc::default(),
        };
        (listing, asked)
    }

    /// An empty common dir of its own.
    fn common_dir(name: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("vigia-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).expect("mkdir");
        base.canonicalize().expect("canonical")
    }

    #[test]
    fn kept_never_unwatched() {
        let [gone, kept, new] = ["gone", "kept", "new"].map(PathBuf::from);
        let ops: Vec<(bool, PathBuf)> =
            watch_changes(&[gone.clone(), kept.clone()], &[kept.clone(), new.clone()])
                .into_iter()
                .map(|op| match op {
                    notify::PathOp::Watch(path, _) => (true, path),
                    notify::PathOp::Unwatch(path) => (false, path),
                    other => panic!("{other:?}"),
                })
                .collect();
        assert_eq!(ops, [(false, gone), (true, kept), (true, new)]);
    }

    #[test]
    fn made_after_read() {
        // A folder made between the read and the watches is watched too, the
        // first time `worktrees` appears as well as later.
        let common = common_dir("after-read");
        let folder = common.join("worktrees");
        let (mut listing, _asked) = listing_on(&common);
        for id in ["first", "second"] {
            let made = folder.join(id);
            watch_found(&mut listing, || {
                let found = listing_folders(&folder);
                std::fs::create_dir_all(&made).expect("mkdir");
                found
            });
            assert!(
                listing.listed.contains(&folder) && listing.listed.contains(&made),
                "{id} went unseen: {:?}",
                listing.listed
            );
        }
        let _ = std::fs::remove_dir_all(&common);
    }

    #[test]
    fn rereads_bounded() {
        // New folders at every read do not keep the arming thread here.
        let common = common_dir("bounded");
        let folder = common.join("worktrees");
        std::fs::create_dir(&folder).expect("mkdir");
        let (mut listing, _asked) = listing_on(&common);
        let (mut reads, mut last) = (0, Vec::new());
        watch_found(&mut listing, || {
            reads += 1;
            assert!(reads < 50, "the reads do not end");
            std::fs::create_dir(folder.join(format!("t{reads}"))).expect("mkdir");
            last = listing_folders(&folder);
            last.clone()
        });
        let _ = std::fs::remove_dir_all(&common);
        assert_eq!(reads, PASSES);
        assert_eq!(
            listing.listed, last,
            "what the last read found is unwatched"
        );
    }

    #[test]
    fn drift_after_checkout() {
        let id = gix::ObjectId::null(gix::hash::Kind::Sha1);
        let on = |ends| Sides {
            branch: Some("a".to_owned()),
            ends,
            shallow: None,
        };
        let sides = on(Some((id, id)));
        let count = |branch| Some(Drift::counted(branch, 1, 0));
        let told = tracked(&sides, count("a")).expect("its own branch's count");
        assert_eq!(told.drift, count("a"));
        assert_eq!(tracked(&sides, count("b")), None, "another branch's count");
        assert_eq!(tracked(&sides, None), None, "a count that failed");
        let bare = tracked(&on(None), None).expect("nothing to count is an answer");
        assert_eq!(bare.drift, None);
    }

    #[test]
    fn drift_redraws() {
        let on = |branch: &str, ahead| Tracked {
            branch: Some(branch.to_owned()),
            drift: Some(Drift::counted(branch, ahead, 0)),
        };
        let loose = Tracked {
            branch: None,
            drift: None,
        };
        let level = on("a", 0);
        assert!(redraws(None, Some(&loose)), "a first count, of nothing");
        assert!(redraws(Some(&level), None), "a count that failed");
        assert!(!redraws(Some(&level), Some(&level)));
        assert!(redraws(Some(&level), Some(&on("a", 1))));
        assert!(redraws(Some(&level), Some(&on("b", 0))), "a checkout");
        assert!(redraws(Some(&loose), Some(&level)), "a branch at last");
        assert!(
            !redraws(Some(&on("a", 100)), Some(&on("a", 101))),
            "both `99+`"
        );
    }

    /// A worktree on its way out has lost its `.git` and still has its folder.
    #[test]
    fn open_folder_only() {
        // This repository stands around the folder.
        let around = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(
            Worktree::discover(around).is_ok(),
            "no repository around it"
        );
        let mut counting = Counting::new(around, Arc::new(Touched::default()));
        let folder = Tree {
            key: canonical(around),
            workdir: around.to_path_buf(),
            git_dir: counting.own_git.clone(),
        };
        assert!(
            counting.open(&folder).is_none(),
            "opened the worktree around it"
        );
    }

    /// A count is kept while neither `HEAD` moved: a write in a worktree must
    /// not walk its history again.
    #[test]
    fn commits_kept() {
        // This repository stands in for both sides.
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let opened = Worktree::discover(here).expect("discover");
        let mut counting = Counting::new(opened.workdir(), Arc::new(Touched::default()));
        let key = canonical(opened.workdir());
        let trees = [Tree {
            key: key.clone(),
            workdir: opened.workdir().to_path_buf(),
            git_dir: counting.own_git.clone(),
        }];
        assert!(counting.read_base(), "nothing to count against");
        let ahead = |counting: &mut Counting| {
            let counted = counting.count_ahead(&trees);
            counted.get(&key).copied()
        };
        assert_eq!(ahead(&mut counting), Some(0), "ahead of itself");

        let held = |counting: &mut Counting, ahead: Option<u32>| {
            counting.aheads.values_mut().for_each(|held| *held = ahead);
        };
        held(&mut counting, Some(41));
        assert!(!counting.read_base(), "nothing moved");
        assert_eq!(ahead(&mut counting), Some(41), "counted again");

        assert!(counting.late(&trees).is_empty(), "counted at this `HEAD`");
        counting.counted_at.clear();
        assert_eq!(counting.late(&trees).len(), 1, "a new `HEAD`");

        // One that failed is not tried again until the rows open.
        held(&mut counting, None);
        assert_eq!(ahead(&mut counting), None, "tried again at once");

        held(&mut counting, Some(41));
        counting.base = Base::default();
        assert!(counting.read_base(), "the base moved");
        assert_eq!(ahead(&mut counting), Some(0), "an old base's count");
    }

    /// Lines counted again keep the last count of commits until the next.
    #[test]
    fn hold_keeps_ahead() {
        let nowhere = Path::new("vigia-hold");
        let others = Others::start(nowhere, nowhere, None, |_| false, || {});
        let key = nowhere.join("one");
        let tally = |ahead, files| Tally {
            ahead,
            files,
            ..Tally::default()
        };
        let mut shared = lock(&others.shared);
        shared.hold(vec![(key.clone(), tally(0, 1))]);
        assert!(shared.hold_ahead(&HashMap::from([(key.clone(), 4)])));
        shared.hold(vec![(key.clone(), tally(0, 2))]);
        let held = shared.tallies.get(&key).copied();
        drop(shared);
        assert_eq!(held, Some(tally(4, 2)));
    }

    fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .output()
            .expect("git runs");
        assert!(out.status.success(), "{args:?}: {out:?}");
    }

    /// A folder with a repository in `main` and a linked worktree for each of
    /// `names` beside it: the folder, then `main`.
    fn linked(name: &str, names: &[&str]) -> (PathBuf, PathBuf) {
        // Not canonical: git cannot run in a `\\?\` folder.
        let base = std::env::temp_dir().join(format!("vigia-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let main = base.join("main");
        std::fs::create_dir_all(&main).expect("mkdir");
        git(&main, &["init", "-q"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "first"]);
        for name in names {
            let beside = format!("../{name}");
            git(&main, &["worktree", "add", "-q", "-b", name, &beside]);
        }
        (base, main)
    }

    fn until(what: &str, done: &dyn Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(30);
        while !done() {
            assert!(Instant::now() < until, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The cursor's worktree is listed when it lands while the rows are being
    /// counted for opening.
    #[test]
    fn focus_during_count() {
        let (base, main) = linked("focus-count", &["one", "two"]);
        for name in ["one", "two"] {
            std::fs::write(base.join(name).join("new.txt"), "n\n").expect("write");
        }
        // The files a wake could draw under another worktree's cursor. Asked at
        // each wake, since the next count puts them right.
        let wrong: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
        let seen: Arc<std::sync::OnceLock<Arc<Mutex<Shared>>>> = Arc::default();
        let others = {
            let (wrong, seen) = (Arc::clone(&wrong), Arc::clone(&seen));
            Others::start(
                &main,
                &main.join(".git"),
                None,
                |_| false,
                move || {
                    let Some(shared) = seen.get() else { return };
                    let shared = lock(shared);
                    let drawn = shared.files.as_ref().map(|files| files.key.clone());
                    let drawn = drawn.filter(|key| shared.focus.as_ref() != Some(key));
                    drop(shared);
                    lock(&wrong).extend(drawn);
                },
            )
        };
        assert!(seen.set(Arc::clone(&others.shared)).is_ok());
        until("never listed", &|| others.list().len() == 2);
        let [one, two] = ["one", "two"].map(|name| canonical(&base.join(name)));
        // Opened, and opened again with `one` under the cursor: each time the
        // cursor moves while the count runs.
        for (from, to) in [(None, &one), (Some(&one), &two)] {
            others.show(false);
            others.focus(from.map(PathBuf::as_path));
            let (entered, inside) = mpsc::channel();
            let (release, held) = mpsc::channel::<()>();
            lock(&others.shared).midway = Some(Box::new(move || {
                let _ = entered.send(());
                let _ = held.recv();
            }));
            others.show(true);
            inside
                .recv_timeout(Duration::from_secs(30))
                .expect("the rows were never counted");
            others.focus(Some(to));
            drop(release);
            until("the files were never listed", &|| {
                others.files().is_some_and(|files| files.key == *to)
            });
        }
        let wrong = std::mem::take(&mut *lock(&wrong));
        assert!(wrong.is_empty(), "drawn under another's cursor: {wrong:?}");
        drop(others);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Reads that others cause and that fail take none of the retries, and once
    /// those are used up a pane that draws asks again, at most every three seconds.
    #[test]
    fn failed_reads_bounded() {
        let (base, main) = linked("fail-bounded", &["one"]);
        let sessions = base.join("state").join("sessions");
        std::fs::create_dir_all(&sessions).expect("mkdir");
        let state = Some(base.join("state"));
        let others = Others::start(&main, &main.join(".git"), state, |_| false, || {});
        until("never armed", &|| others.arms() > 0);
        // No room to watch the registrations, so no event causes a read.
        lock(&others.shared).left = 0;
        // Everything asked for before it is done when this returns.
        let caught_up = || {
            let rereads = others.rereads();
            others.reread();
            until("the thread stopped", &|| others.rereads() > rereads);
        };
        others.want_sessions(true);
        caught_up();
        let marks = sessions.join("lineage");
        std::fs::write(&marks, "not a folder").expect("block");
        let reads = others.agent_reads();
        let mut sought = HashSet::new();
        for (nth, id) in (1..).zip(["g1", "g2", "g3", "g4"]) {
            // No retry until the fourth: on a slow machine one could join a new
            // agent's read, and the two make one.
            lock(&others.shared).retries_held = nth < 4;
            sought.insert(id.to_owned());
            others.seek(sought.clone());
            caught_up();
            let read = others.agent_reads() - reads;
            assert!(read >= nth, "a new agent cost no read: {read} of {nth}");
        }
        until("the retries were used up by other reads", &|| {
            others.agent_reads() == reads + 7
        });
        std::fs::remove_file(&marks).expect("unblock");
        std::thread::sleep(Duration::from_millis(3500));
        assert_eq!(others.agent_reads(), reads + 7, "read with nothing drawn");
        // Each failed read wakes a pane, which asks as it draws.
        let failed = lock(&others.shared).failed.expect("the last read failed");
        let due = failed + Duration::from_secs(3);
        for early in (1..=20).rev() {
            others.seek_at(sought.clone(), due - Duration::from_millis(early));
        }
        caught_up();
        assert_eq!(others.agent_reads(), reads + 7, "read on every paint");
        // Due by now, since the wait above was longer.
        others.seek(sought.clone());
        caught_up();
        assert_eq!(others.agent_reads(), reads + 8, "it was never asked again");
        assert_eq!(others.ended(), sought);
        drop(others);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn lost_event_counted() {
        // Windows reports a commit's folder as changed, which re-arms, and can
        // drop the index event with the old watch. Here no name is ever heard.
        let (base, main) = linked("relist", &["one"]);
        let one = base.join("one");
        let others = Others::start(&main, &main.join(".git"), None, |_| false, || {});
        until("never listed", &|| others.any());
        let key = others.list()[0].key().to_path_buf();
        let ahead = || others.tally(&key).map(|tally| tally.ahead);
        others.show(true);
        until("never counted", &|| ahead() == Some(0));
        let commit = || git(&one, &["commit", "-q", "--allow-empty", "-m", "more"]);
        others.touched.showing.store(false, Ordering::Relaxed);
        commit();
        until("the timed look never counted it", &|| ahead() == Some(1));

        // Only a timed pass reads the sessions, so the same number of reads
        // means the re-arm counted.
        let counted = (2..7).any(|commits| {
            commit();
            let timed = others.agent_reads();
            let _ = others.requests.send(Asked::Relist);
            until("the commit was never counted", &|| ahead() == Some(commits));
            others.agent_reads() == timed
        });
        assert!(counted, "only the timed look counted");

        // Nothing moved since, so one more re-arm counts nothing. The last
        // commit's changed lines are counted a step after it.
        std::thread::sleep(PULSE_STEP * 2);
        let (reads, passes) = (others.tally_reads(), others.passes());
        let _ = others.requests.send(Asked::Relist);
        until("no pass", &|| others.passes() > passes + 1);
        // Past the step a write waits for before it is counted.
        std::thread::sleep(PULSE_STEP * 2);
        assert_eq!(others.tally_reads(), reads, "an idle re-arm counted");
        drop(others);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn gone_is_unwatched() {
        // A folder that went after the read fails to be watched again, and its
        // old watch goes with it.
        let common = common_dir("gone");
        let one = common.join("one");
        std::fs::create_dir(&one).expect("mkdir");
        let (mut listing, _asked) = listing_on(&common);
        let watched = listing.rewatch(Vec::new(), vec![one.clone()]);
        assert!(watched.contains(&one), "not watched to begin with");
        std::fs::remove_dir(&one).expect("rmdir");
        let watched = listing.rewatch(watched, vec![one.clone()]);
        assert!(watched.is_empty(), "{watched:?}");
        let held = listing.list.as_ref().expect("a watcher").watched_paths();
        let held = held.expect("the watched paths");
        assert!(held.iter().all(|held| held.path != one), "{held:?}");
        let _ = std::fs::remove_dir_all(&common);
    }

    #[test]
    fn remade_still_heard() {
        // A folder deleted and made again under its name is another folder, and
        // only watching it again hears what is written in it.
        let common = common_dir("remade");
        let folder = common.join("worktrees");
        let one = folder.join("one");
        std::fs::create_dir_all(&one).expect("mkdir");
        let (mut listing, asked) = listing_on(&common);
        watch_listing(&mut listing, &folder);
        let quiet = || while asked.recv_timeout(Duration::from_millis(500)).is_ok() {};
        for gone in [&one, &folder] {
            quiet();
            std::fs::remove_dir_all(gone).expect("remove");
            // Windows can hold the name until the watch on it has closed.
            let until = Instant::now() + Duration::from_secs(10);
            while let Err(why) = std::fs::create_dir_all(&one) {
                assert!(Instant::now() < until, "mkdir: {why}");
                std::thread::sleep(Duration::from_millis(20));
            }
            watch_listing(&mut listing, &folder);
            quiet();
            std::fs::write(one.join("gitdir"), "x").expect("write");
            let until = Instant::now() + Duration::from_secs(10);
            let heard = loop {
                match asked.recv_timeout(until.saturating_duration_since(Instant::now())) {
                    Ok(Asked::Relist) => break true,
                    Ok(_) => {}
                    Err(_) => break false,
                }
            };
            assert!(heard, "nothing heard once {} was remade", gone.display());
        }
        let _ = std::fs::remove_dir_all(&common);
    }

    /// A worktree folder made while the listing re-arms is listed, or a request
    /// follows that reads the listing again.
    #[test]
    fn rewatch_blind_window() {
        use std::time::Duration;
        const ROUNDS: u64 = 400;
        let base = std::env::temp_dir().join(format!("vigia-blind-{}", std::process::id()));
        let common = base.join("common");
        let folder = common.join("worktrees");
        std::fs::create_dir_all(&folder).expect("mkdir");
        let (mut listing, asked) = listing_on(&common);
        watch_listing(&mut listing, &folder);
        std::thread::sleep(Duration::from_millis(300));
        let mut lost = Vec::new();
        for round in 0..ROUNDS {
            while asked.try_recv().is_ok() {}
            let made = folder.join(format!("t{round}"));
            let maker = {
                let made = made.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_micros((round % 40) * 50));
                    std::fs::create_dir(&made).expect("mkdir");
                })
            };
            watch_listing(&mut listing, &folder);
            maker.join().expect("maker");
            let seen = listing.listed.contains(&made)
                || asked.recv_timeout(Duration::from_secs(2)).is_ok();
            if !seen {
                lost.push(round);
            }
        }
        let _ = std::fs::remove_dir_all(&base);
        assert!(
            lost.is_empty(),
            "{} of {ROUNDS} folders went unseen: {lost:?}",
            lost.len()
        );
    }

    /// A target that fails to arm is not recorded as watched, so the next read
    /// arms it again.
    #[test]
    fn failed_target_unkept() {
        let base = std::env::temp_dir().join(format!("vigia-failed-{}", std::process::id()));
        std::fs::create_dir_all(&base).expect("mkdir");
        let gone = base.join("gone");
        let (requests, _asked) = mpsc::channel();
        let watch = registry_watch(
            vec![base.clone(), gone.clone()],
            vec![base.clone(), gone],
            Vec::new(),
            &requests,
        )
        .expect("a watcher");
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(watch.targets, vec![base], "a failed target was kept");
        assert_eq!(watch.units, 1);
    }
}

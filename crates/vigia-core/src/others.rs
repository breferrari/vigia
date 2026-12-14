//! The repository's other worktrees, watched for writes off the frame path.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Instant, SystemTime};

use notify::{RecursiveMode, Watcher as _};

use crate::git::{self, excludes_of};
use crate::pulse::{PULSE_CELLS, Pulse, ROW_CELLS};
use crate::watch::{IndexWatch, roots_of, within};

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
    /// Its working tree, or its git dir when the tree cannot be named.
    pub workdir: PathBuf,
    /// What its watch sees. Only an open worktree is watched.
    pub coverage: Coverage,
    /// What its `HEAD` names.
    pub head: Head,
    /// Whether its tree can be read.
    pub reach: Reach,
    /// The lock's reason, empty when it gives none; `None` when not locked.
    pub locked: Option<String>,
}

/// How recently one worktree was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activity {
    /// Each cell's height, oldest first.
    pub cells: [u8; ROW_CELLS],
    /// The last write counted.
    pub last: Option<Instant>,
}

/// The repository's other worktrees and the pulse of what is written in them.
pub struct Others {
    shared: Arc<Mutex<Shared>>,
}

struct Shared {
    /// The watch on the common dir, and on `worktrees` and its folders once they exist.
    list: Option<notify::RecommendedWatcher>,
    /// The folders `list` watches beyond the common dir.
    listed: Vec<PathBuf>,
    others: Vec<Other>,
    pulse: Pulse,
    /// Each watched worktree's own pulse, by canonical tree.
    rows: HashMap<PathBuf, Pulse<ROW_CELLS>>,
    watches: Vec<notify::RecommendedWatcher>,
    arms: u64,
}

impl Others {
    /// Watch the other worktrees of the repository `workdir` belongs to. `session`
    /// says whether an agent session is registered in a worktree, which puts it
    /// first in the budget. `wake` is called from a watch thread whenever what
    /// [`Others::cells`] or [`Others::list`] would return has changed.
    ///
    /// Nothing is armed on the caller's thread: an arming thread lists and
    /// counts, and the pulse is flat until it is done.
    #[must_use]
    pub fn start(
        workdir: &Path,
        common_dir: &Path,
        session: impl Fn(&Path) -> bool + Send + 'static,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let shared = Arc::new(Mutex::new(Shared {
            list: None,
            listed: Vec::new(),
            others: Vec::new(),
            pulse: Pulse::new(Instant::now()),
            rows: HashMap::new(),
            watches: Vec::new(),
            arms: 0,
        }));
        let (requests, asked) = mpsc::channel::<Asked>();
        lock(&shared).list = list_watch(common_dir, requests.clone());
        let armer = {
            let shared = Arc::clone(&shared);
            let wake = Arc::clone(&wake);
            let workdir = workdir.to_path_buf();
            let folder = common_dir.join("worktrees");
            move || {
                while let Ok(first) = asked.recv() {
                    // Requests that piled up while arming are one more.
                    let wanted = std::iter::once(first).chain(asked.try_iter()).max();
                    if wanted == Some(Asked::Arm) {
                        watch_listing(&shared, &folder);
                        arm(&workdir, &session, &shared, &wake);
                    } else {
                        reread_heads(&workdir, &shared, &wake);
                    }
                }
            }
        };
        let _ = std::thread::Builder::new()
            .name("vigia-others".to_owned())
            .spawn(armer);
        let _ = requests.send(Asked::Arm);
        Self { shared }
    }

    /// The other worktrees, as last armed.
    #[must_use]
    pub fn list(&self) -> Vec<Other> {
        lock(&self.shared).others.clone()
    }

    /// Whether the repository has a worktree other than the pane's.
    #[must_use]
    pub fn any(&self) -> bool {
        !lock(&self.shared).others.is_empty()
    }

    /// The pulse's cells at `now`, oldest first, and whether it is hot.
    #[must_use]
    pub fn cells(&self, now: Instant) -> ([u8; PULSE_CELLS], bool) {
        let shared = lock(&self.shared);
        (shared.pulse.cells(now), shared.pulse.hot(now))
    }

    /// When the pulse next changes with nothing written.
    #[must_use]
    pub fn due(&self, now: Instant) -> Option<Instant> {
        lock(&self.shared).pulse.due(now)
    }

    /// How recently the worktree at `workdir` was written. Flat for one not
    /// watched for files or commits.
    #[must_use]
    pub fn activity(&self, workdir: &Path, now: Instant) -> Activity {
        let shared = lock(&self.shared);
        let row = shared.rows.get(&canonical(workdir));
        Activity {
            cells: row.map_or([0; ROW_CELLS], |row| row.cells(now)),
            last: row.and_then(Pulse::last_write),
        }
    }

    /// How many times the worktrees have been listed and armed.
    #[doc(hidden)]
    #[must_use]
    pub fn arms(&self) -> u64 {
        lock(&self.shared).arms
    }
}

/// What a change in the git dirs asks of the arming thread. An arm reads the
/// heads too, so it outranks a re-read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Asked {
    Heads,
    Arm,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Watch `<common>/worktrees` for a worktree added or removed, and `<common>`
/// for that folder being made.
fn list_watch(common_dir: &Path, requests: Sender<Asked>) -> Option<notify::RecommendedWatcher> {
    // Every spelling: FSEvents reports `/private/var` for a watch armed on `/var`.
    let commons = roots_of(common_dir);
    let spelled: Vec<PathBuf> = commons
        .iter()
        .map(|common| common.join("worktrees"))
        .collect();
    let mut backend = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Some(event) = written(res) else {
            return;
        };
        if event
            .paths
            .iter()
            .any(|path| spelled.iter().any(|folder| lists(folder, path)))
        {
            let _ = requests.send(Asked::Arm);
        } else if event
            .paths
            .iter()
            .any(|path| names_head(&commons, &spelled, path))
        {
            let _ = requests.send(Asked::Heads);
        }
    })
    .ok()?;
    backend
        .watch(common_dir, RecursiveMode::NonRecursive)
        .ok()?;
    Some(backend)
}

/// Whether a change at `path` can add or remove a worktree: `worktrees`, one of
/// its folders, or the `gitdir` and `locked` git writes into one. git removes
/// `locked` last, once the new worktree is whole.
fn lists(folder: &Path, path: &Path) -> bool {
    path.strip_prefix(folder).is_ok_and(|rest| {
        let mut parts = rest.components();
        match (parts.next(), parts.next(), parts.next()) {
            (_, None, _) => true,
            (Some(_), Some(name), None) => {
                name.as_os_str() == "gitdir" || name.as_os_str() == "locked"
            }
            _ => false,
        }
    })
}

/// Whether `path` is a worktree's `HEAD`: the main one's in a spelling of the
/// common dir, or a linked one's in a folder of `worktrees`.
fn names_head(commons: &[PathBuf], folders: &[PathBuf], path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == "HEAD")
        && path.parent().is_some_and(|parent| {
            commons.iter().any(|common| parent == common)
                || parent
                    .parent()
                    .is_some_and(|up| folders.iter().any(|folder| up == folder))
        })
}

/// Read every other worktree's head again, waking the pane when one changed.
fn reread_heads(workdir: &Path, shared: &Mutex<Shared>, wake: &Arc<dyn Fn() + Send + Sync>) {
    let heads: HashMap<PathBuf, Head> = others_of(workdir)
        .into_iter()
        .map(|listed| (canonical(&listed.tree), listed.head))
        .collect();
    let mut changed = false;
    for other in &mut lock(shared).others {
        if let Some(head) = heads.get(&canonical(&other.workdir))
            && *head != other.head
        {
            other.head = head.clone();
            changed = true;
        }
    }
    if changed {
        wake();
    }
}

/// Watch `worktrees` and each of its folders, again on every arm: inotify drops a
/// watch with its folder, and git deletes an empty `worktrees`.
fn watch_listing(shared: &Mutex<Shared>, folder: &Path) {
    let mut wanted = Vec::new();
    if folder.is_dir() {
        wanted.push(folder.to_path_buf());
        if let Ok(entries) = std::fs::read_dir(folder) {
            wanted.extend(
                entries
                    .flatten()
                    .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                    .map(|entry| entry.path()),
            );
        }
    }
    let mut shared = lock(shared);
    let Shared { list, listed, .. } = &mut *shared;
    let Some(list) = list.as_mut() else {
        return;
    };
    for old in listed.drain(..) {
        let _ = list.unwatch(&old);
    }
    for path in wanted {
        if list.watch(&path, RecursiveMode::NonRecursive).is_ok() {
            listed.push(path);
        }
    }
}

/// List the other worktrees, decide each one's coverage, and arm.
fn arm(
    workdir: &Path,
    session: &impl Fn(&Path) -> bool,
    shared: &Arc<Mutex<Shared>>,
    wake: &Arc<dyn Fn() + Send + Sync>,
) {
    // Dropped first and outside the lock: a watcher's drop waits for its event
    // thread, which can be waiting on the lock in `pulse`. On Linux the old watches
    // would also count against the budget twice.
    let old = std::mem::take(&mut lock(shared).watches);
    drop(old);
    let mut found = others_of(workdir);
    // Sessions first, then the most recently written.
    found.sort_by_cached_key(|listed| {
        (
            std::cmp::Reverse(session(&listed.tree)),
            std::cmp::Reverse(written_at(&listed.git_dir)),
        )
    });
    let mut left = budget();
    // Every worktree of one repository shares its object format.
    let hash = git::object_hash_at(workdir);
    let mut watches = Vec::new();
    let mut others = Vec::new();
    for listed in found {
        let (tree, git_dir) = (&listed.tree, &listed.git_dir);
        let key = canonical(tree);
        let mut coverage = Coverage::Unwatched;
        if listed.reach != Reach::Open {
            // Listed, not watched.
        } else if let Some(units) = files_units(tree, left)
            && let Some(watch) = files_watch(tree, &key, shared, wake)
        {
            left -= units;
            watches.push(watch);
            coverage = Coverage::Files;
        } else if left >= COMMITS_UNITS
            && let Some(watch) = commits_watch(git_dir, &key, hash, shared, wake)
        {
            left -= COMMITS_UNITS;
            watches.push(watch);
            coverage = Coverage::Commits;
        }
        others.push(Other {
            workdir: listed.tree,
            coverage,
            head: listed.head,
            reach: listed.reach,
            locked: listed.locked,
        });
    }
    others.sort_by(|a, b| a.workdir.cmp(&b.workdir));
    {
        let mut shared = lock(shared);
        let keys: Vec<PathBuf> = others
            .iter()
            .map(|other| canonical(&other.workdir))
            .collect();
        shared.rows.retain(|key, _| keys.contains(key));
        for key in keys {
            shared
                .rows
                .entry(key)
                .or_insert_with(|| Pulse::new(Instant::now()));
        }
        shared.watches = watches;
        shared.others = others;
        shared.arms += 1;
    }
    wake();
}

/// The watch units a commits-only watch takes: its git dir and its `logs`.
const COMMITS_UNITS: u64 = 2;

/// Every worktree of `workdir`'s repository but its own.
fn others_of(workdir: &Path) -> Vec<git::Checkout> {
    let own = canonical(workdir);
    let mut found = git::worktrees_of(workdir);
    found.retain(|listed| canonical(&listed.tree) != own);
    found.sort_by(|a, b| a.tree.cmp(&b.tree));
    found.dedup_by(|a, b| canonical(&a.tree) == canonical(&b.tree));
    found
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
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

/// A recursive watch on `tree` that counts a write the pane would list.
fn files_watch(
    tree: &Path,
    key: &Path,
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
    let shared = Arc::clone(shared);
    let wake = Arc::clone(wake);
    let key = key.to_path_buf();
    // Links are not followed, as git does not follow them and the count above does
    // not: inotify would otherwise take a watch for every folder behind one.
    let handler = move |res: notify::Result<notify::Event>| {
        let Some(event) = written(res) else {
            return;
        };
        // A step this worktree already counted takes no judging: a build writes
        // thousands of paths.
        if lock(&shared)
            .rows
            .get(&key)
            .is_some_and(|row| row.counted(Instant::now()))
        {
            return;
        }
        if event.paths.iter().any(|path| judge.listed(path)) {
            pulse(&shared, &*wake, &key);
        }
    };
    let config = notify::Config::default().with_follow_symlinks(false);
    let mut backend = notify::RecommendedWatcher::new(handler, config).ok()?;
    backend.watch(tree, RecursiveMode::Recursive).ok()?;
    Some(backend)
}

/// Non-recursive watches on `git_dir` and its `logs`, for commits and staging.
fn commits_watch(
    git_dir: &Path,
    key: &Path,
    hash: gix::hash::Kind,
    shared: &Arc<Mutex<Shared>>,
    wake: &Arc<dyn Fn() + Send + Sync>,
) -> Option<notify::RecommendedWatcher> {
    let shared = Arc::clone(shared);
    let wake = Arc::clone(wake);
    let key = key.to_path_buf();
    let mut index = IndexWatch::at(git_dir.join("index"), hash);
    // Seeded, so the first stat refresh after arming is not a write.
    index.moved();
    let mut backend = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Some(event) = written(res) else {
            return;
        };
        if committed(&event.paths, &mut index) {
            pulse(&shared, &*wake, &key);
        }
    })
    .ok()?;
    backend.watch(git_dir, RecursiveMode::NonRecursive).ok()?;
    let logs = git_dir.join("logs");
    if logs.is_dir() {
        let _ = backend.watch(&logs, RecursiveMode::NonRecursive);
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

/// Count a write in the worktree `key`, waking the pane when the header's
/// pulse changed. A row alone changing wakes nothing while nothing draws it.
fn pulse(shared: &Mutex<Shared>, wake: &(dyn Fn() + Send + Sync), key: &Path) {
    let now = Instant::now();
    let changed = {
        let mut shared = lock(shared);
        if let Some(row) = shared.rows.get_mut(key) {
            row.hit(now);
        }
        shared.pulse.hit(now)
    };
    if changed {
        wake();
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

    #[test]
    fn lists_paths() {
        let folder = Path::new("/c/worktrees");
        for path in [
            "/c/worktrees",
            "/c/worktrees/one",
            "/c/worktrees/one/gitdir",
            "/c/worktrees/one/locked",
        ] {
            assert!(lists(folder, Path::new(path)), "{path} does not re-list");
        }
        for path in [
            "/c/worktrees/one/index",
            "/c/worktrees/one/logs/HEAD",
            "/c/index",
        ] {
            assert!(!lists(folder, Path::new(path)), "{path} re-lists");
        }
    }

    #[test]
    fn index_refresh_quiet() {
        let dir = std::env::temp_dir().join(format!("vigia-committed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .current_dir(&dir)
                .output()
                .expect("git runs");
            assert!(done.status.success(), "git {args:?}: {done:?}");
        };
        git(&["init", "-q"]);
        std::fs::write(dir.join("a"), "x\n").expect("write");
        git(&["add", "a"]);
        git(&["commit", "-q", "-m", "a"]);
        let paths = [dir.join(".git/index")];
        let mut index = IndexWatch::at(paths[0].clone(), gix::hash::Kind::Sha1);
        index.moved();
        // A new mtime, so the refresh rewrites the index with nothing staged.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(dir.join("a"), "x\n").expect("touch");
        git(&["update-index", "--really-refresh"]);
        assert!(!committed(&paths, &mut index), "a stat refresh pulsed");
        std::fs::write(dir.join("b"), "y\n").expect("write");
        git(&["add", "b"]);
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
}

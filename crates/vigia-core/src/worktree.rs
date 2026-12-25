use std::cell::{Cell, Ref, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use gix::bstr::{BString, ByteSlice};
use gix::status::index_worktree::{Item, iter::Summary};

use crate::breadth::Gauge;
use crate::change::{ChangeKind, FileChange, Origin, PathKey, Side};
use crate::compared::{Compared, Comparing, Unread, Verdict, Verdicts, Version};
use crate::error::{Error, Result};
use crate::frame::{Fingerprint, Frame, config_moved, fingerprint, followed_print, settled};
use crate::git::{self, Walk, filter::Filter};
use crate::hidden::Hidden;
use crate::hunk::{self, FileDiff, Text};
use crate::picture::{self, Format, ImageSide, Picture, Source, Sources};
use crate::rename;
use crate::standing::Standing;
use crate::watch::{WatchOptions, Watcher};

/// Knobs that change what a change sweep costs, and what it reports.
///
/// Borrowed rather than owned so this stays `Copy`: a compiled pattern is not,
/// and the walk needs one only for as long as it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc(hidden)]
pub struct ChangeOptions<'h> {
    /// Pair deletions with additions so a moved file reads as one change.
    pub track_renames: bool,
    /// Paths the reader asked to keep out of the pane. Applied here rather than
    /// at render, so a hidden path is absent from everything downstream of the
    /// walk instead of merely undrawn.
    pub hide: Option<&'h Hidden>,
}

impl Default for ChangeOptions<'_> {
    fn default() -> Self {
        Self {
            track_renames: true,
            hide: None,
        }
    }
}

/// The id git would store an untracked file under, and what proves it still
/// holds.
struct Hashed {
    print: Fingerprint,
    /// [`Filter::storing`] when it was read.
    stored: u64,
    id: gix::ObjectId,
}

/// A pair's score, and the frame that last asked for it or filed it.
struct DatedScore {
    score: u64,
    frame: u64,
}

/// A working tree under observation.
pub struct Worktree {
    /// The repository under its current configuration. The watcher takes a clone.
    /// A borrow must end inside the method that took it, or a reload waits a tick.
    live: RefCell<gix::Repository>,
    /// What the status walk reads: `live` with every `filter` section removed, so
    /// the walk compares a filtered file as its raw bytes and starts no driver.
    status: RefCell<gix::Repository>,
    workdir: PathBuf,
    common_dir: PathBuf,
    /// The clean filter: built on the first working-tree read after each
    /// [`Frame::advance`], and not before.
    filter: RefCell<Option<Filter>>,
    /// The files under the git dir that shape the clean filter: the
    /// configuration and `info/attributes`.
    filter_sources: [PathBuf; 2],
    /// The config's fingerprint when `live` last loaded it. `None` at open, so the
    /// first tick reloads: a write between opening and a stat would be missed.
    loaded_config: Cell<Option<Fingerprint>>,
    /// How many reloads have landed, so a frame can drop what it cached before one.
    reloads: Cell<u64>,
    status_walks: Cell<u64>,
    /// Each untracked file's id as the last walk with a deletion found it, kept
    /// only once the file's fingerprint has settled.
    hashes: RefCell<HashMap<PathKey, Hashed>>,
    /// Whether the next walk leaves the large files it cannot answer for unread.
    compare_aside: Cell<bool>,
    /// What the last walk compared, until it is taken.
    comparing: RefCell<Option<Arc<Comparing>>>,
    /// What the walks before found of the large files they had to compare.
    verdicts: RefCell<Arc<Verdicts>>,
    /// Untracked files read for their id.
    files_hashed: Cell<u64>,
    /// Why the last walk lists no untracked file, when it had to leave them out.
    untracked_lost: RefCell<Option<std::sync::Arc<str>>>,
    /// Whether the next walk tries untracked files again after leaving them out.
    untracked_retry: Cell<bool>,
    /// Folders holding tracked files that the last walk left out because they
    /// could not be entered.
    unreadable: RefCell<LeftOut>,
    /// The rule files a refused walk could not read; `None` until searched.
    rule_files: RefCell<Option<RuleFiles>>,
    /// Folders the last walk could not list, counted by gix and named here.
    unlisted: RefCell<Unlisted>,
    /// How many folders the last walk could not list, as gix counts them.
    read_dir_errors: Cell<u32>,
    listing_searches: Cell<u64>,
    listing_cap: Cell<usize>,
    /// The position list's walk, kept so the next page carries on from its queue.
    history: RefCell<Option<git::History>>,
    /// LFS files compared with their local object.
    lfs_compares: Cell<u64>,
    /// Stored blobs read to learn whether they are LFS pointers.
    lfs_blob_reads: Cell<u64>,
    /// Stored blobs whose size was read for the same.
    lfs_size_reads: Cell<u64>,
    /// Paths asked whether LFS cleans them.
    lfs_asks: Cell<u64>,
    /// Whether the configuration names Git LFS, read with it.
    lfs: Cell<bool>,
    /// Whether each LFS file's bytes equal its object, by its fingerprint and its
    /// stored blob, kept only once the fingerprint has settled.
    lfs_verdicts: RefCell<HashMap<PathKey, (LfsKey, bool)>>,
    /// LFS objects the last diff found missing, which [`Frame`] keeps so the diff
    /// is read again once one arrives.
    lfs_missing: RefCell<Vec<PathBuf>>,
    /// What each stored blob the walk flagged is as an LFS pointer, if one.
    lfs_pointers: RefCell<HashMap<gix::ObjectId, Option<(String, u64)>>>,
    /// Bytes the current walk may still compare.
    lfs_budget: Cell<u64>,
    /// When the last walk's undecided LFS files can be decided: a print that
    /// settles, or at once for a file the walk could not afford.
    lfs_wait: Cell<Option<std::time::SystemTime>>,
    /// Git's score for each pair of versions a walk weighed as a rename, in order,
    /// so a walk reads a removal's scores in one run.
    pair_scores: RefCell<BTreeMap<rename::PairKey, DatedScore>>,
    /// Whether each small worktree side under LFS is a pointer, by its stamp.
    worktree_pointers: RefCell<HashMap<u64, bool>>,
    /// The scores an LFS pair took without its object, by the object's path.
    lfs_unfetched: RefCell<HashMap<rename::PairKey, PathBuf>>,
    /// [`PAIRS_KEPT`], lower in a test that fills the record.
    pairs_kept: Cell<usize>,
    /// The scores a full record may drop this frame, found when first needed.
    stale_keys: RefCell<Option<Vec<rename::PairKey>>>,
    /// Frames walked, which dates each score.
    pair_frame: Cell<u64>,
    /// How many of `pair_scores` carry this frame, so none is counted to know.
    pairs_asked: Cell<usize>,
    /// Whether the walk has no worker, the notes listing's or a library
    /// caller's, and reads up to [`rename::LISTING_BUDGET`] in place of a
    /// frame's budgets.
    listing: Cell<bool>,
    /// Candidate bytes scored, for the tests that bound a frame.
    pair_bytes: Cell<u64>,
    /// Pairs scored, for the same.
    pairs_scored: Cell<u64>,
    /// Sides read to weigh or score them, for the same.
    side_reads: Cell<u64>,
    /// How many times `pair_scores` dropped scores.
    pair_epoch: Cell<u64>,
    /// Each blob's size, as the rename pass found it.
    blob_sizes: RefCell<HashMap<gix::ObjectId, u64>>,
    /// Whether a worker takes the sides a walk cannot afford to size, with
    /// [`rename::Rest`]. Without one, a settle walk sizes them.
    sides_handed: Cell<bool>,
    /// Whether the last count left a side or a pair that another would weigh.
    count_unweighed: Cell<bool>,
    /// How many times the size cache was emptied to make room.
    size_clears: Cell<u64>,
    walked: Walked,
}

/// The walk state that belongs to one walker: the frame's, or a count's.
struct Walked {
    /// Candidate bytes the current frame may still score.
    pair_budget: Cell<u64>,
    /// The pairs the last walks could not afford, for the picture worker.
    unscored: RefCell<Vec<rename::Candidate>>,
    /// Those past [`rename::LISTED_MAX`] the record has room for, the same way,
    /// until taken; `None` once taken.
    rest: RefCell<Option<rename::Rest>>,
    /// Pairs the worker answered since the walk, until `rest` is taken.
    filed: RefCell<Vec<rename::PairKey>>,
    /// Each side this walk holds a size for, over every run it pairs, by blob
    /// id or file stamp: whether it was handed on.
    walk_sides: RefCell<HashMap<u64, bool>>,
    /// Whether this frame's budget ran out before every side was weighed.
    sides_left: Cell<bool>,
    /// Whether this frame had more pairs for the worker than it listed.
    pairs_unlisted: Cell<bool>,
    /// Whether a walk left a pair unweighed for want of room in the record.
    room_wanted: Cell<bool>,
    /// Whether a count is walking: its sides are bounded as handed ones are,
    /// and left for the next count rather than handed.
    counting: Cell<bool>,
}

impl Walked {
    fn new(budget: u64, counting: bool) -> Self {
        Self {
            pair_budget: Cell::new(budget),
            unscored: RefCell::default(),
            rest: RefCell::default(),
            filed: RefCell::default(),
            walk_sides: RefCell::default(),
            sides_left: Cell::new(false),
            pairs_unlisted: Cell::new(false),
            room_wanted: Cell::new(false),
            counting: Cell::new(counting),
        }
    }

    /// Trade every piece of state with `other`. Destructured whole, so a field
    /// added to the struct cannot be left out.
    fn swap(&self, other: &Self) {
        let Self {
            pair_budget,
            unscored,
            rest,
            filed,
            walk_sides,
            sides_left,
            pairs_unlisted,
            room_wanted,
            counting,
        } = self;
        pair_budget.swap(&other.pair_budget);
        unscored.swap(&other.unscored);
        rest.swap(&other.rest);
        filed.swap(&other.filed);
        walk_sides.swap(&other.walk_sides);
        sides_left.swap(&other.sides_left);
        pairs_unlisted.swap(&other.pairs_unlisted);
        room_wanted.swap(&other.room_wanted);
        counting.swap(&other.counting);
    }

    /// Start a frame's walks on `budget`, keeping the collections' room.
    /// Destructured whole for `swap`'s reason; whether a count is walking is
    /// not the frame's to reset.
    fn renew(&self, budget: u64) {
        let Self {
            pair_budget,
            unscored,
            rest,
            filed,
            walk_sides,
            sides_left,
            pairs_unlisted,
            room_wanted,
            counting: _,
        } = self;
        pair_budget.set(budget);
        unscored.borrow_mut().clear();
        rest.replace(Some(rename::Rest::default()));
        filed.borrow_mut().clear();
        walk_sides.borrow_mut().clear();
        sides_left.set(false);
        room_wanted.set(false);
        pairs_unlisted.set(false);
    }

    /// Whether this walk left a side or a pair another would weigh.
    fn unweighed(&self) -> bool {
        self.sides_left.get() || !self.unscored.borrow().is_empty()
    }
}

/// A count's state swapped in, swapped back out on drop, so a panic in the
/// count cannot leave it in the frame.
struct Swapped<'w> {
    frame: &'w Walked,
    other: Walked,
}

impl<'w> Swapped<'w> {
    fn new(frame: &'w Walked, other: Walked) -> Self {
        frame.swap(&other);
        Self { frame, other }
    }
}

impl Drop for Swapped<'_> {
    fn drop(&mut self) {
        self.frame.swap(&self.other);
    }
}

impl Worktree {
    /// Find the repository at or above `path` and open its working tree.
    ///
    /// # Errors
    ///
    /// `path` is not inside a git repository, the repository it finds is bare and has no
    /// worktree to compare against, or its configuration cannot be read without its
    /// filter drivers.
    pub fn discover(path: impl AsRef<Path>) -> Result<Self> {
        let repo = git::discover(path).map_err(|e| Error::Discover(Box::new(e)))?;
        let workdir = repo.workdir().ok_or(Error::Bare)?.to_path_buf();
        let common = repo.common_dir();
        let common_dir = common.to_path_buf();
        let filter_sources = [
            common.join("config"),
            common.join("info").join("attributes"),
        ];
        let lfs = lfs_configured(&repo);
        Ok(Self {
            status: RefCell::new(git::without_drivers(&repo)?),
            live: RefCell::new(repo),
            workdir,
            common_dir,
            filter: RefCell::new(None),
            filter_sources,
            loaded_config: Cell::new(None),
            reloads: Cell::new(0),
            status_walks: Cell::new(0),
            hashes: RefCell::default(),
            compare_aside: Cell::new(false),
            comparing: RefCell::default(),
            verdicts: RefCell::default(),
            files_hashed: Cell::new(0),
            untracked_lost: RefCell::new(None),
            untracked_retry: Cell::new(false),
            unreadable: RefCell::default(),
            rule_files: RefCell::default(),
            unlisted: RefCell::default(),
            read_dir_errors: Cell::new(0),
            listing_searches: Cell::new(0),
            listing_cap: Cell::new(LISTING_SEARCH),
            history: RefCell::new(None),
            lfs_compares: Cell::new(0),
            lfs_blob_reads: Cell::new(0),
            lfs_size_reads: Cell::new(0),
            lfs_asks: Cell::new(0),
            lfs_verdicts: RefCell::new(HashMap::new()),
            lfs_missing: RefCell::new(Vec::new()),
            lfs_pointers: RefCell::new(HashMap::new()),
            lfs_budget: Cell::new(LFS_COMPARE_MAX),
            lfs_wait: Cell::new(None),
            lfs: Cell::new(lfs),
            pair_scores: RefCell::new(BTreeMap::new()),
            lfs_unfetched: RefCell::new(HashMap::new()),
            worktree_pointers: RefCell::new(HashMap::new()),
            pairs_kept: Cell::new(PAIRS_KEPT),
            stale_keys: RefCell::new(None),
            pair_frame: Cell::new(0),
            pairs_asked: Cell::new(0),
            listing: Cell::new(false),
            pair_bytes: Cell::new(0),
            pairs_scored: Cell::new(0),
            side_reads: Cell::new(0),
            pair_epoch: Cell::new(0),
            blob_sizes: RefCell::new(HashMap::new()),
            sides_handed: Cell::new(false),
            count_unweighed: Cell::new(false),
            size_clears: Cell::new(0),
            walked: Walked::new(rename::FRAME_BUDGET, false),
        })
    }

    /// Absolute path of the working tree root.
    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    /// This worktree's own git dir, which for a linked one is not the common one.
    pub fn git_dir(&self) -> PathBuf {
        self.repo().git_dir().to_path_buf()
    }

    /// The repository's common git dir, which every linked worktree of it shares.
    pub fn common_dir(&self) -> &Path {
        &self.common_dir
    }

    /// Whether `other` is a worktree of the same repository.
    #[must_use]
    pub fn same_repository(&self, other: &Self) -> bool {
        crate::git::same_dir(&self.common_dir, &other.common_dir)
    }

    pub(crate) fn repo(&self) -> Ref<'_, gix::Repository> {
        self.live.borrow()
    }

    /// The commit HEAD points at, `None` when HEAD is unborn or unreadable.
    pub(crate) fn head_id(&self) -> Option<gix::ObjectId> {
        git::head(&self.repo()).ok()
    }

    /// The branch HEAD names, shortened, or `None` when HEAD is detached.
    pub fn branch(&self) -> Option<String> {
        git::branch_name(&self.repo())
    }

    /// Stream the working-tree-vs-index changes with default options. Moved
    /// files are paired as [`Worktree::changes_of`] pairs them.
    ///
    /// # Errors
    ///
    /// `gix` cannot walk the worktree's status.
    #[doc(hidden)]
    pub fn changes(&self) -> Result<Changes<'static>> {
        self.changes_with(ChangeOptions::default())
    }

    /// Stream the working-tree-vs-index changes. Moved files are paired as
    /// [`Worktree::changes_of`] pairs them.
    ///
    /// # Errors
    ///
    /// `gix` cannot walk the worktree's status.
    #[doc(hidden)]
    pub fn changes_with<'h>(&self, options: ChangeOptions<'h>) -> Result<Changes<'h>> {
        self.changes_of(Origin::Unstaged, options)
    }

    /// Stream one comparison's changes.
    ///
    /// The walk pairs moved files itself: it reads up to 64 MiB of rename
    /// candidates and 64 MiB of LFS objects, holding each until the walk ends,
    /// and reports a pair past that as removed and added.
    ///
    /// # Errors
    ///
    /// `gix` cannot walk the worktree's status.
    #[doc(hidden)]
    pub fn changes_of<'h>(
        &self,
        origin: Origin,
        options: ChangeOptions<'h>,
    ) -> Result<Changes<'h>> {
        self.whole(|| {
            self.renew_pair_budget();
            self.walk_of(origin, options)
        })
    }

    /// [`Worktree::changes_of`] on the budget already set, for a frame's walks.
    pub(crate) fn walk_of<'h>(
        &self,
        origin: Origin,
        options: ChangeOptions<'h>,
    ) -> Result<Changes<'h>> {
        let inner = match origin {
            Origin::Unstaged => self.unstaged(options.track_renames)?,
            Origin::Staged => Inner::Collected(self.staged(options)?.into_iter()),
        };
        Ok(Changes::over(inner, options.hide))
    }

    /// The working tree against the index, less the LFS files whose bytes are
    /// their object.
    fn unstaged(&self, track_renames: bool) -> Result<Inner> {
        let walked = self.unstaged_lfs(track_renames)?;
        if !track_renames {
            return Ok(walked);
        }
        let walked: Vec<FileChange> = walked.collect::<Result<_>>()?;
        Ok(Inner::Collected(self.paired(walked).into_iter()))
    }

    /// [`Worktree::unstaged`] before what `gix` left unpaired is paired.
    fn unstaged_lfs(&self, track_renames: bool) -> Result<Inner> {
        let walked = self.unstaged_walk(track_renames)?;
        if !self.lfs.get() {
            return Ok(walked);
        }
        let walked: Vec<FileChange> = walked.collect::<Result<_>>()?;
        // A pane open for days keeps nothing for a file the walk stopped flagging.
        let flagged: std::collections::HashSet<&[u8]> =
            walked.iter().map(FileChange::key).collect();
        let blobs: std::collections::HashSet<gix::ObjectId> =
            walked.iter().filter_map(|change| change.before).collect();
        self.lfs_verdicts
            .borrow_mut()
            .retain(|path, _| flagged.contains(&path[..]));
        self.lfs_pointers
            .borrow_mut()
            .retain(|id, _| blobs.contains(id));
        self.lfs_budget.set(self.walk_budget(LFS_COMPARE_MAX));
        self.lfs_wait.set(None);
        let kept: Vec<FileChange> = walked
            .into_iter()
            .filter(|change| !self.lfs_unchanged(change))
            .collect();
        Ok(Inner::Collected(kept.into_iter()))
    }

    /// Whether `change` is an LFS file whose worktree bytes are the object its
    /// stored pointer names, which the walk flagged only because their timestamp
    /// moved. The checks run cheapest first.
    fn lfs_unchanged(&self, change: &FileChange) -> bool {
        if change.kind != ChangeKind::Modified
            || change.after != Some(Side::Worktree)
            || change.maybe_symlink
            || change.mode_changed
        {
            return false;
        }
        let Some(id) = change.before else {
            return false;
        };
        // A blob already known to be no pointer needs no attribute. Any other is
        // asked for its attribute before it is opened, and on every walk: the
        // caches hold only what the bytes say.
        let plain = matches!(self.lfs_pointers.borrow().get(&id), Some(None));
        if plain || !self.lfs_cleaned(&change.path) {
            return false;
        }
        let Some((oid, size)) = self.stored_pointer(id, &change.path) else {
            return false;
        };
        let path = change.disk_path(&self.workdir);
        let started = std::time::SystemTime::now();
        let Some(print) = followed_print(&path) else {
            return false;
        };
        let key = (print, id);
        let cached = self
            .lfs_verdicts
            .borrow()
            .get(change.key())
            .filter(|(seen, _)| *seen == key)
            .map(|&(_, same)| same);
        if let Some(same) = cached {
            return same;
        }
        let Some(same) = self.lfs_compare(&path, &oid, size, print) else {
            return false;
        };
        // A print still inside the settle margin can hide a same-length rewrite,
        // so its verdict holds for this walk, and the walk after it settles asks
        // again.
        if settled(print.settles_from(), started) {
            self.lfs_verdicts
                .borrow_mut()
                .insert(Box::from(change.key()), (key, same));
        } else {
            self.lfs_wait_until(print.settles_from() + crate::frame::SETTLE_MARGIN);
        }
        same
    }

    /// Whether the worktree file at `path`, of fingerprint `print`, holds the LFS
    /// object `oid` of `size` bytes, or `None` when that cannot be decided this
    /// walk: the object is not fetched, the walk's compare budget is spent, or a
    /// read failed.
    fn lfs_compare(&self, path: &Path, oid: &str, size: u64, print: Fingerprint) -> Option<bool> {
        if print.len() != size {
            return Some(false);
        }
        // A larger compare would cost the frame its budget, and belongs off the
        // paint.
        if size > self.lfs_budget.get() {
            self.lfs_wait_until(std::time::SystemTime::now());
            return None;
        }
        let object = self.lfs_path(oid).ok()?;
        self.lfs_budget.update(|v| v - size);
        self.lfs_compares.update(|v| v + 1);
        same_bytes(path, &object, size)
    }

    /// Git's score for an LFS file in the worktree, of `raw` bytes, against the
    /// removed blob `old`: that of the pointer git would store, which names
    /// `old`'s object only when the bytes are that object.
    fn lfs_score(&self, old: &[u8], to: &FileChange, raw: u64) -> LfsScore {
        let spans = rename::Spans::of_side(old, false);
        let score = |oid: &str| {
            let pointer = picture::lfs_pointer_text(oid, raw);
            spans.score(&rename::Spans::of_side(pointer.as_bytes(), false))
        };
        let missed = || LfsScore::Scored(score(NO_OID));
        let Some((oid, size)) = picture::lfs_pointer(old).filter(|&(_, size)| size == raw) else {
            return missed();
        };
        // Git would hash the bytes; vigia has no SHA-256.
        let object = match self.lfs_path(oid) {
            Ok(object) => object,
            Err(missing) => return LfsScore::Unfetched(score(NO_OID), missing),
        };
        if size > self.lfs_budget.get() {
            return LfsScore::Worker(score(NO_OID));
        }
        self.lfs_budget.update(|v| v - size);
        self.lfs_compares.update(|v| v + 1);
        match same_bytes(&to.disk_path(&self.workdir), &object, size) {
            Some(true) => LfsScore::Scored(score(oid)),
            _ => missed(),
        }
    }

    /// Whether git cleans `path` through LFS.
    fn lfs_cleaned(&self, path: &str) -> bool {
        self.lfs_asks.update(|v| v + 1);
        self.with_filter(|filter| filter.diff_attribute(path))
            .is_ok_and(|(_, lfs)| lfs)
    }

    /// The object and size the blob `id` names when it is an LFS pointer, read
    /// once per blob, with no read of a blob too large to be one.
    fn stored_pointer(&self, id: gix::ObjectId, path: &str) -> Option<(String, u64)> {
        if let Some(found) = self.lfs_pointers.borrow().get(&id) {
            return found.clone();
        }
        self.lfs_size_reads.update(|v| v + 1);
        let small = git::object_size(&self.repo(), id)
            .is_some_and(|size| size < picture::POINTER_MAX as u64);
        let found = small
            .then(|| {
                self.lfs_blob_reads.update(|v| v + 1);
                self.blob(id, path).ok()
            })
            .flatten()
            .and_then(|blob| owned_pointer(&blob));
        self.lfs_pointers.borrow_mut().insert(id, found.clone());
        found
    }

    /// The working tree against the index, with each file moved unchanged
    /// paired when `track_renames`.
    ///
    /// `gix` can pair them too, but it reads and hashes every untracked file on
    /// every walk that does, and takes no hash from its caller.
    fn unstaged_walk(&self, track_renames: bool) -> Result<Inner> {
        // No fallback: a stream cannot be taken again once read from. The pane
        // always tracks renames, so only library callers come this way.
        if !track_renames {
            return Ok(Inner::Streamed(self.walk(Walk::Streamed, true, &[])?));
        }
        let changes = self.paired_exact(self.drained()?);
        Ok(Inner::Collected(changes.into_iter()))
    }

    /// `changes` with each removal paired with an untracked file of the same
    /// bytes, as git stores them.
    fn paired_exact(&self, changes: Vec<FileChange>) -> Vec<FileChange> {
        let removed: std::collections::HashSet<gix::ObjectId> = changes
            .iter()
            .filter(|change| change.kind == ChangeKind::Removed)
            .filter_map(|change| change.before)
            .collect();
        let hashed = if removed.is_empty() {
            self.hashes.take();
            Vec::new()
        } else {
            self.hash_added(&changes)
        };
        if !hashed.iter().any(|(_, id)| removed.contains(id)) {
            return changes;
        }
        let sides = changes
            .iter()
            .enumerate()
            .filter(|(_, change)| change.kind == ChangeKind::Removed)
            .filter_map(|(at, change)| Some((at, change.before?)))
            .chain(hashed.into_iter().filter(|(_, id)| removed.contains(id)))
            .map(|(at, id)| git::ExactSide::new(at, id, &changes[at]));
        // The pairs are lost with the pairing alone; the changes still list.
        let pairs = git::exact_pairs(&self.status.borrow(), sides).unwrap_or_default();
        renamed(changes, &pairs)
    }

    /// The id git would give each untracked file of `changes`, by its place
    /// there. A file read on an earlier walk is not read again until it, or how
    /// git would store it, changes. One that cannot be read has none.
    fn hash_added(&self, changes: &[FileChange]) -> Vec<(usize, gix::ObjectId)> {
        let mut kept = self.hashes.take();
        // Its own, so the buffers a large file fills are freed with the walk,
        // and over the walk's repository, so a broken `filter` section pairs.
        let Ok(mut filter) = Filter::new(&self.status.borrow()) else {
            return Vec::new();
        };
        // Built afresh from this walk's files, so one no longer listed is dropped.
        let mut held = HashMap::with_capacity(kept.len());
        let mut ids = Vec::new();
        for (at, change) in changes.iter().enumerate() {
            if change.kind != ChangeKind::Added {
                continue;
            }
            let path = change.disk_path(&self.workdir);
            let started = std::time::SystemTime::now();
            let Some(print) = fingerprint(&path) else {
                continue;
            };
            let Some(rela) = git::path_of(change.key()) else {
                continue;
            };
            // Nothing converts a link.
            let stored = if change.regular {
                match filter.storing(rela) {
                    Ok(stored) => stored,
                    Err(_) => continue,
                }
            } else {
                0
            };
            if let Some((key, hash)) = kept.remove_entry(change.key())
                && (hash.print, hash.stored) == (print, stored)
            {
                ids.push((at, hash.id));
                held.insert(key, hash);
                continue;
            }
            self.files_hashed.update(|v| v + 1);
            let id = if change.regular {
                filter.object_id(rela, &path)
            } else {
                Self::link_target(&path, &change.path)
                    .ok()
                    .and_then(|target| git::blob_id(self.repo().object_hash(), &target))
            };
            let Some(id) = id else {
                continue;
            };
            ids.push((at, id));
            // A print still inside the settle margin can hide a same-length
            // rewrite, so the next walk reads the file again.
            if settled(print.settles_from(), started) {
                held.insert(Box::from(change.key()), Hashed { print, stored, id });
            }
        }
        // A walk that lost its untracked files does not say that they are gone.
        if self.untracked_lost.borrow().is_some() {
            held.extend(kept);
        }
        self.hashes.replace(held);
        ids
    }

    /// A walk in path order, drained. One that fails is taken again without
    /// untracked files, so one bad directory entry costs the untracked list
    /// rather than the pane.
    /// `gix` gives the failure no type of its own, so any failure takes that path.
    ///
    /// Before that, a folder holding tracked files that cannot be entered, which
    /// ends a whole walk in `gix`, is looked for and left out, as git leaves it
    /// out.
    fn drained(&self) -> Result<Vec<FileChange>> {
        // Until an entry moves, what failed the walk is still there, and a
        // second walk would only fail again. A retry asked before this walk is
        // spent by it.
        let retry = self.untracked_retry.replace(false);
        let lost = self.untracked_lost.borrow().is_some();
        let kept = self.unreadable.borrow();
        if !retry && (lost || !kept.is_empty()) {
            let walked = self.walk_without(!lost, &kept);
            drop(kept);
            if walked.is_ok() {
                self.note_unlisted(retry, false);
            }
            return walked;
        }
        drop(kept);
        let mut left_out = LeftOut::default();
        let mut folders = false;
        let mut rules = false;
        let (changes, lost) = fall_back(|untracked| {
            loop {
                let failed = match self.walk_without(untracked, &left_out) {
                    Err(failed) => failed,
                    walked => return walked,
                };
                let mut found = false;
                let refused = denied(&failed);
                if !folders && refused {
                    folders = true;
                    left_out.folders = self.unenterable();
                    found |= !left_out.folders.is_empty();
                }
                // Also after the folders were left out and the walk failed again.
                if !found && !rules && refused {
                    rules = true;
                    self.find_rule_files();
                    left_out.attributes_folders = self.rule_folders();
                    found |= !left_out.attributes_folders.is_empty();
                }
                if !found {
                    return Err(failed);
                }
            }
        });
        // A whole walk read every rule file it needed.
        if changes.is_ok() && lost.is_none() && left_out.attributes_folders.is_empty() {
            self.rule_files.borrow_mut().take();
        }
        if let Some(kept) = self.rule_files.borrow_mut().as_mut() {
            let walked = WalkOutcome {
                listed: changes.is_ok(),
                searched: rules,
                left_out: &left_out.attributes_folders,
                untracked_lost: lost.is_some(),
            };
            kept.settle(&walked);
        }

        *self.untracked_lost.borrow_mut() = lost;
        *self.unreadable.borrow_mut() = if changes.is_ok() {
            LeftOut::new(left_out.folders, left_out.attributes_folders)
        } else {
            LeftOut::default()
        };
        if changes.is_ok() {
            self.note_unlisted(retry, true);
        }
        changes
    }

    /// A walk in path order with `left_out`'s folders excluded, drained. Taken again when a
    /// worktree was emptied under it, the pane's own or a submodule: with its
    /// `.git` gone it no longer reads as a repository, and the next walk ends.
    fn walk_without(&self, untracked: bool, left_out: &LeftOut) -> Result<Vec<FileChange>> {
        let mut takes = 1;
        loop {
            match self.drain(self.walk(Walk::Sorted, untracked, left_out.all())?) {
                Err(failed) if takes < EMPTIED_TAKES && git::emptied(&failed) => takes += 1,
                walked => return walked,
            }
        }
    }

    /// Every change of a walk, and how many folders it could not list.
    fn drain(&self, walking: git::Walking) -> Result<Vec<FileChange>> {
        let mut inner = Inner::Streamed(walking);
        let changes = inner.by_ref().collect::<Result<Vec<_>>>()?;
        if let Inner::Streamed(walking) = &inner {
            self.read_dir_errors.set(walking.read_dir_errors());
        }
        Ok(changes)
    }

    /// Name the folders the last walk could not list. Searched for when the
    /// count gix gives changed, or after a moved entry when a named folder lists
    /// again.
    fn note_unlisted(&self, retry: bool, renamed: bool) {
        let count = self.read_dir_errors.get();
        let mut unlisted = self.unlisted.borrow_mut();
        // Readable again, moved or gone.
        let listed_again = || {
            unlisted.folders.iter().any(|folder| {
                std::fs::read_dir(self.workdir.join(folder)).map_or_else(
                    |e| e.kind() != std::io::ErrorKind::PermissionDenied,
                    |_| true,
                )
            })
        };
        let changed = if count == 0 {
            std::mem::take(&mut *unlisted).count != 0
        } else if count != unlisted.count || (retry && listed_again()) {
            let skip = self.unreadable.borrow().folders.clone();
            let (folders, named_elsewhere, capped) = self.unlistable(count, &skip);
            // A search that read every folder found all there is: the rest of
            // the count was a folder that went away mid-walk.
            let more = if capped {
                (count as usize).saturating_sub(folders.len() + named_elsewhere)
            } else {
                0
            };
            *unlisted = Unlisted {
                count,
                folders,
                more,
            };
            true
        } else {
            false
        };
        // `renamed`: the left-out folders were just named afresh, without these.
        if changed || renamed {
            let folders = unlisted.folders.clone();
            drop(unlisted);
            self.unreadable.borrow_mut().name_unlisted(folders);
        }
    }

    /// The outermost folders the walk would enter that cannot be listed,
    /// stopping at `count` found or the cap. Also how many of `skip` cannot be
    /// listed, since gix counts those too, and whether the cap stopped it.
    fn unlistable(&self, count: u32, skip: &[BString]) -> (Vec<String>, usize, bool) {
        self.listing_searches.update(|n| n + 1);
        let repo = self.repo();
        let Ok(mut excludes) = git::excludes_of(&repo) else {
            return (Vec::new(), 0, false);
        };
        let mut found = Vec::new();
        let mut skipped = 0;
        let capped = self.each_folder(&repo, Some(&mut excludes), skip, |met| {
            match met {
                Met::Refused(folder) => found.push(folder.to_str_lossy().into_owned()),
                Met::Skipped => skipped += 1,
                Met::Listed(_) => {}
            }
            if found.len() + skipped >= count as usize {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
        found.sort_unstable();
        (found, skipped, capped)
    }

    /// A depth-first `read_dir` from the root, in git's name order, past
    /// folders `excludes` ignores, nested repositories and `skip`, until `visit`
    /// breaks or [`LISTING_SEARCH`] folders are read. Whether the cap stopped it.
    fn each_folder(
        &self,
        repo: &gix::Repository,
        mut excludes: Option<&mut gix::worktree::Stack>,
        skip: &[BString],
        mut visit: impl FnMut(Met<'_>) -> ControlFlow<()>,
    ) -> bool {
        let precompose = git::precomposes(repo);
        let cap = self.listing_cap.get();
        let mut stack = vec![BString::default()];
        let mut read = 0;
        while let Some(folder) = stack.pop() {
            if read >= cap {
                return true;
            }
            read += 1;
            let Some(rela) = git::path_of(&folder) else {
                continue;
            };
            let entries: Vec<_> = match std::fs::read_dir(self.workdir.join(rela)) {
                Ok(entries) => entries.flatten().collect(),
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    if visit(Met::Refused(folder.as_bstr())).is_break() {
                        return false;
                    }
                    continue;
                }
                Err(_) => continue,
            };
            // A nested repository is its own walk's, not this one's.
            if !folder.is_empty() && entries.iter().any(|entry| entry.file_name() == ".git") {
                continue;
            }
            if visit(Met::Listed(folder.as_bstr())).is_break() {
                return false;
            }
            let mut children = Vec::new();
            for entry in entries {
                if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    continue;
                }
                // As gix names it, so `skip` and the excludes match.
                let raw = entry.file_name();
                let name = if precompose {
                    git::precomposed(raw.as_os_str())
                } else {
                    raw.as_os_str().into()
                };
                let name = git::bytes_of(&name)
                    .map(ToOwned::to_owned)
                    .unwrap_or_default();
                if name.is_empty() || (folder.is_empty() && name == ".git") {
                    continue;
                }
                let mut child = folder.clone();
                if !child.is_empty() {
                    child.push(b'/');
                }
                child.extend_from_slice(&name);
                let ignored = excludes.as_deref_mut().is_some_and(|excludes| {
                    git::excluded(
                        excludes,
                        repo,
                        child.as_bstr(),
                        gix::index::entry::Mode::DIR,
                    )
                });
                if ignored {
                    continue;
                }
                if !skip.contains(&child) {
                    children.push(child);
                } else if std::fs::read_dir(entry.path()).is_err() && visit(Met::Skipped).is_break()
                {
                    return false;
                }
            }
            // Popped in name order, as git walks.
            children.sort_unstable_by(|a, b| b.cmp(a));
            stack.extend(children);
        }
        false
    }

    /// Search for the rule files a refused walk could not read, unless every
    /// file the last search named is still refused. Moved entries do not count.
    fn find_rule_files(&self) {
        let holds = self
            .rule_files
            .borrow()
            .as_ref()
            .is_some_and(RuleFiles::holds);
        if !holds {
            *self.rule_files.borrow_mut() = Some(self.unreadable_rule_files());
        }
    }

    /// The worktree folders holding the attribute files the last search named.
    /// A file at the top or outside the worktree has no folder to leave out.
    /// An ignore file's folder is not left out: an exclude pathspec does not
    /// keep `gix-dir` from walking into the folder and reading it.
    fn rule_folders(&self) -> Vec<BString> {
        let kept = self.rule_files.borrow();
        let mut folders: Vec<BString> = kept
            .iter()
            .flat_map(|kept| &kept.files)
            .filter_map(|file| match &file.kind {
                RuleKind::Attributes(folder) => Some(folder.clone()),
                _ => None,
            })
            .collect();
        folders.sort_unstable();
        folders.dedup();
        folders
    }

    /// The ignore and attribute files that cannot be read, which end a walk in
    /// `gix` where git warns and reads on. The folders the index names come
    /// first; only when none of those holds one is the rest of the tree read.
    fn unreadable_rule_files(&self) -> RuleFiles {
        self.listing_searches.update(|n| n + 1);
        let repo = self.repo();
        let [exclude, excludes_file] = git::rule_files_of(&repo);
        let [_, info_attributes] = &self.filter_sources;
        let attributes_file = git::config_path(&repo, "core.attributesFile")
            .or_else(|| git::user_config_file("attributes"));
        let globals = [
            exclude,
            excludes_file,
            Some(info_attributes.clone()),
            attributes_file,
        ];
        // Each fails the whole walk, so none costs only untracked files.
        let mut named: Vec<RuleFile> = globals
            .into_iter()
            .flatten()
            .filter(|path| denied_open(path))
            .map(|path| {
                let shown = path.strip_prefix(&self.workdir).unwrap_or(&path);
                let shown = shown.to_string_lossy().into_owned();
                RuleFile::new(path, shown, RuleKind::Whole)
            })
            .collect();
        if let Ok(index) = git::index(&repo)
            && let Some(folders) = index_folders(&index)
        {
            for folder in std::iter::once("".as_bytes().as_bstr()).chain(folders.into_keys()) {
                named.extend(self.rule_files_in(folder));
            }
        }
        let mut capped = false;
        if named.is_empty() {
            // Only the folder whose own file cannot be read fails its lookup.
            let mut excludes = git::excludes_of(&repo).ok();
            capped = self.each_folder(&repo, excludes.as_mut(), &[], |met| {
                if let Met::Listed(folder) = met {
                    named.extend(self.rule_files_in(folder));
                }
                ControlFlow::Continue(())
            });
        }
        named.sort_unstable_by(|a, b| a.shown.name.cmp(&b.shown.name));
        RuleFiles {
            files: named,
            capped,
        }
    }

    /// `folder`'s ignore and attribute files that cannot be read, as git shows
    /// them.
    fn rule_files_in<'a>(
        &'a self,
        folder: &'a gix::bstr::BStr,
    ) -> impl Iterator<Item = RuleFile> + 'a {
        [".gitattributes", ".gitignore"]
            .into_iter()
            .filter_map(move |rule| {
                let mut shown = BString::from(folder);
                if !shown.is_empty() {
                    shown.push(b'/');
                }
                shown.extend_from_slice(rule.as_bytes());
                let path = self.workdir.join(git::path_of(&shown)?);
                let kind = match rule {
                    ".gitignore" => RuleKind::Ignore,
                    _ if folder.is_empty() => RuleKind::Whole,
                    _ => RuleKind::Attributes(folder.to_owned()),
                };
                denied_open(&path)
                    .then(|| RuleFile::new(path, shown.to_str_lossy().into_owned(), kind))
            })
    }

    /// The outermost folders holding tracked files that cannot be entered, found
    /// by one `lstat` of a child of each folder the index names.
    /// Empty past [`UNENTERABLE_SEARCH`] folders.
    fn unenterable(&self) -> Vec<BString> {
        let Ok(index) = git::index(&self.repo()) else {
            return Vec::new();
        };
        let Some(folders) = index_folders(&index) else {
            return Vec::new();
        };
        let mut found: Vec<BString> = Vec::new();
        for (folder, inside) in folders {
            let under = |outer: &BString| {
                folder
                    .strip_prefix(outer.as_slice())
                    .is_some_and(|rest| rest.starts_with(b"/"))
            };
            if found.iter().any(under) {
                continue;
            }
            let Some(inside) = git::path_of(inside) else {
                continue;
            };
            if std::fs::symlink_metadata(self.workdir.join(inside))
                .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
            {
                found.push(folder.to_owned());
            }
        }
        found
    }

    /// Folders the last walk could not read, as git names them: those holding
    /// tracked files that could not be entered, and those it could not list.
    #[must_use]
    pub fn unreadable(&self) -> Ref<'_, [String]> {
        Ref::map(self.unreadable.borrow(), |left_out| {
            left_out.names.as_slice()
        })
    }
    /// How many more folders the last walk could not list than
    /// [`Worktree::unreadable`] names, when the search stopped short.
    #[must_use]
    pub fn unreadable_more(&self) -> usize {
        self.unlisted.borrow().more
    }

    /// Ignore and attribute files the last failed walk could not read, as git
    /// names them in its warning.
    #[must_use]
    pub fn unreadable_rules(&self) -> Vec<UnreadableRule> {
        self.rule_files
            .borrow()
            .iter()
            .flat_map(|kept| &kept.files)
            .map(|file| file.shown.clone())
            .collect()
    }

    /// Whether the last failed walk could not read a rule file that the search
    /// stopped at its cap before finding.
    #[must_use]
    pub fn rules_past_cap(&self) -> bool {
        self.rule_files
            .borrow()
            .as_ref()
            .is_some_and(|kept| kept.capped && kept.files.is_empty())
    }

    /// Let the next walk try untracked files again, after an entry moved or had
    /// its metadata changed.
    pub fn retry_untracked(&self) {
        self.untracked_retry.set(true);
    }

    /// Why the last walk listed no untracked file, when it had to leave them out.
    #[must_use]
    pub fn untracked_lost(&self) -> Option<std::sync::Arc<str>> {
        self.untracked_lost.borrow().clone()
    }

    fn walk<'a>(
        &self,
        walk: Walk,
        untracked: bool,
        folders: impl IntoIterator<Item = &'a BString>,
    ) -> Result<git::Walking> {
        self.status_walks.update(|n| n + 1);
        let known = Arc::clone(&self.verdicts.borrow());
        let comparing = Arc::new(Comparing::new(
            self.compare_aside.get(),
            self.reloads.get(),
            known,
        ));
        self.comparing.replace(Some(Arc::clone(&comparing)));
        git::status_walk(&self.status.borrow(), walk, untracked, folders, comparing)
    }

    /// How many changes one comparison holds, without keeping any of them.
    /// Moved files are paired as [`Worktree::changes_of`] pairs them.
    ///
    /// Takes the pattern alone rather than the whole options struct, because this
    /// forces rename tracking on and a caller able to turn it off here would be
    /// changing what the number means rather than what it costs.
    ///
    /// # Errors
    ///
    /// `gix` cannot walk the worktree's status.
    #[doc(hidden)]
    pub fn count_of(&self, origin: Origin, hide: Option<&Hidden>) -> Result<Counted> {
        self.whole(|| self.count_on(rename::LISTING_BUDGET, origin, hide))
    }

    /// [`Worktree::count_of`] on a frame's budget, for the pane's paint.
    ///
    /// # Errors
    ///
    /// `gix` cannot walk the worktree's status.
    #[doc(hidden)]
    pub fn count_framed(&self, origin: Origin, hide: Option<&Hidden>) -> Result<Counted> {
        self.count_on(rename::FRAME_BUDGET, origin, hide)
    }

    /// Whether the last count left a side or a pair unweighed for want of
    /// budget, and weighed something itself, so counting again would weigh more.
    #[doc(hidden)]
    pub fn count_unweighed(&self) -> bool {
        self.count_unweighed.get()
    }

    /// A count on `budget`, with the frame's pairs left as they were.
    fn count_on(&self, budget: u64, origin: Origin, hide: Option<&Hidden>) -> Result<Counted> {
        let before = (
            self.side_reads.get(),
            self.pairs_scored.get(),
            self.size_clears.get(),
        );
        // Its rest is dropped, so nothing the count hands on is weighed.
        let count = Swapped::new(&self.walked, Walked::new(budget, true));
        let counted = self.count_walk(origin, hide);
        let weighed = self.side_reads.get() > before.0 || self.pairs_scored.get() > before.1;
        // A pair past the whole budget, or more sides than the caches hold,
        // would owe a count forever.
        self.count_unweighed
            .set(self.walked.unweighed() && weighed && self.size_clears.get() == before.2);
        drop(count);
        counted
    }

    /// [`Worktree::count_of`] on whatever rename budget is set.
    fn count_walk(&self, origin: Origin, hide: Option<&Hidden>) -> Result<Counted> {
        // Rename tracking on, and the cheaper spelling is wrong here.
        let mut walk = self.walk_of(
            origin,
            ChangeOptions {
                hide,
                ..ChangeOptions::default()
            },
        )?;
        let mut shown = 0;
        for change in &mut walk {
            change?;
            shown += 1;
        }
        Ok(Counted {
            shown,
            hidden: walk.hidden(),
        })
    }

    /// The index against `HEAD^{tree}`, collected.
    fn staged(&self, options: ChangeOptions<'_>) -> Result<Vec<FileChange>> {
        let tree = git::head_tree(&self.repo());
        self.against_index(tree, options)
    }

    /// One tree against the index, which is the staged run's own walk with the
    /// tree left to the caller.
    fn against_index(
        &self,
        tree: gix::ObjectId,
        options: ChangeOptions<'_>,
    ) -> Result<Vec<FileChange>> {
        let repo = self.repo();
        let index = git::index(&repo).map_err(Error::Status)?;

        let renames = if options.track_renames {
            gix::status::tree_index::TrackRenames::Given(git::exact_rewrites())
        } else {
            gix::status::tree_index::TrackRenames::Disabled
        };

        // A sparse index yields no staged run rather than a dead pane.
        if git::is_sparse(&index) {
            return Ok(Vec::new());
        }

        let mut changes = Vec::new();
        git::tree_index_status(&repo, &tree, &index, renames, |change, _, _| {
            if let Some(change) = staged_change(&change) {
                changes.push(change);
            }
            Ok(gix::diff::index::Action::Continue(()))
        })
        .map_err(|e| Error::Status(Box::new(e)))?;
        drop(repo);
        Ok(if options.track_renames {
            self.paired(changes)
        } else {
            changes
        })
    }

    /// `changes` with each removal and addition `gix` left unpaired paired by
    /// git's rule. A pair this frame cannot afford
    /// to score is left unpaired and listed for the picture worker.
    fn paired(&self, changes: Vec<FileChange>) -> Vec<FileChange> {
        /// A side's place in `changes`, its size and its stamp.
        type Measured = (usize, u64, u64);
        /// A removal and an addition weighed as one rename.
        struct Pair {
            from: usize,
            to: usize,
            key: rename::PairKey,
            sizes: (u64, u64),
        }
        impl Pair {
            fn of(from: Measured, to: Measured) -> Self {
                Self {
                    from: from.0,
                    to: to.0,
                    key: (from.2, to.2),
                    sizes: (from.1, to.1),
                }
            }
        }
        enum Weighed {
            Scored(u64),
            /// Left for the worker, or for room in the record.
            Unscored,
            /// Left for the next frame.
            Later,
        }
        let of_kind = |kinds: &[ChangeKind]| -> Vec<usize> {
            (0..changes.len())
                .filter(|&at| kinds.contains(&changes[at].kind))
                .collect()
        };
        // An intent-to-add file is an addition to `git diff`.
        let (removed, added) = (
            of_kind(&[ChangeKind::Removed]),
            of_kind(&[ChangeKind::Added, ChangeKind::IntentToAdd]),
        );
        // Each side's file names, counted over every entry before the budget
        // sizes any, as git counts them.
        let name = |at: usize| changes[at].path.rsplit('/').next().unwrap_or_default();
        let counted = |side: &[usize]| {
            let mut counts: HashMap<&str, usize> = HashMap::new();
            for &at in side {
                *counts.entry(name(at)).or_default() += 1;
            }
            counts
        };
        let (removed_names, added_names) = (counted(&removed), counted(&added));
        // A file name held by one removal and one addition, which git pairs first.
        let shared = |at: usize| {
            removed_names.get(name(at)) == Some(&1) && added_names.get(name(at)) == Some(&1)
        };
        // Git's limit on removals times additions, over what is left unpaired.
        let sides = (removed.len(), added.len());
        let within_limit = |paired: usize| {
            (sides.0 - paired) * (sides.1 - paired) <= rename::RENAME_LIMIT * rename::RENAME_LIMIT
        };
        // Git scores regular files only.
        let regular = |side: Vec<usize>| -> Vec<usize> {
            side.into_iter().filter(|&at| changes[at].regular).collect()
        };
        // Every removal, as git lists them, for the candidate slots below.
        let every_removed = removed.clone();
        let (removed, added) = (regular(removed), regular(added));
        if removed.is_empty() || added.is_empty() {
            return changes;
        }
        // Takes `cost` from the frame's budget, if it has that much left.
        let spend = |cost: u64| -> bool {
            if cost > self.walked.pair_budget.get() {
                return false;
            }
            self.walked.pair_budget.update(|v| v - cost);
            true
        };
        let handing =
            || self.sides_handed.get() && !self.listing.get() && !self.walked.counting.get();
        // Whether the caches have room for the walk to hold `key`'s size. Past
        // it, the side waits for the next event.
        let room = |key: u64| -> bool {
            if !handing() && !self.walked.counting.get() {
                return true;
            }
            let mut sides = self.walked.walk_sides.borrow_mut();
            sides.contains_key(&key)
                || (sides.len() < SIDES_KEPT && sides.insert(key, false).is_none())
        };
        // A side the frame cannot afford to size, handed on once.
        let defer = |key: u64, side: rename::Unsized| {
            if !handing() {
                self.walked.sides_left.set(true);
                return;
            }
            if self.walked.walk_sides.borrow_mut().insert(key, true) != Some(true) {
                self.walked
                    .rest
                    .borrow_mut()
                    .get_or_insert_with(rename::Rest::default)
                    .hold(side, self.repo().git_dir());
            }
        };
        // Each worktree side git cleans through LFS, by its raw size, as sizing
        // found it: git scores the pointer it would store, not these bytes.
        let lfs_sizes: RefCell<HashMap<usize, u64>> = RefCell::default();
        let lfs_size = |at: usize| lfs_sizes.borrow().get(&at).copied();
        // Each side's size and stamp, from a header or a `stat`, before a byte.
        let measure = |at: usize| -> Option<Measured> {
            let change = &changes[at];
            let side = match change.kind {
                ChangeKind::Removed => Side::Blob(change.before?),
                _ => change.after?,
            };
            match side {
                Side::Blob(id) => {
                    let key = picture::blob_stamp(&id);
                    if !room(key) {
                        return None;
                    }
                    // A blob's size never changes, so its header is read once.
                    let size = match self.known_size(id) {
                        Some(size) => size,
                        None => {
                            if !spend(rename::READ_COST) {
                                defer(key, rename::Unsized::Blob(id));
                                return None;
                            }
                            self.side_reads.update(|v| v + 1);
                            self.blob_size(id)?
                        }
                    };
                    Some((at, size, key))
                }
                Side::Worktree => {
                    let meta = std::fs::symlink_metadata(change.disk_path(&self.workdir)).ok()?;
                    if !meta.is_file() {
                        return None;
                    }
                    let lfs = self.lfs_cleaned(&change.path);
                    let stamp = picture::path_stamp(&change.path, &meta);
                    // A pointer in the worktree is stored as it is. Read once
                    // per version.
                    let pointer = lfs && meta.len() < picture::POINTER_MAX as u64 && {
                        if !room(stamp) {
                            return None;
                        }
                        let known = self.worktree_pointers.borrow().get(&stamp).copied();
                        match known {
                            Some(pointer) => pointer,
                            None => {
                                if !spend(rename::READ_COST) {
                                    let path = change.disk_path(&self.workdir);
                                    defer(stamp, rename::Unsized::Pointer(stamp, path));
                                    return None;
                                }
                                self.side_reads.update(|v| v + 1);
                                // A read that failed is asked again on the next walk, and
                                // owes no wake: one would walk an idle pane flat out.
                                let Ok(read) = std::fs::read(change.disk_path(&self.workdir))
                                else {
                                    return None;
                                };
                                let pointer = picture::lfs_oid(&read).is_some();
                                let mut seen = self.worktree_pointers.borrow_mut();
                                if seen.len() >= SIDES_KEPT {
                                    seen.clear();
                                    self.size_clears.update(|v| v + 1);
                                }
                                seen.insert(stamp, pointer);
                                pointer
                            }
                        }
                    };
                    let size = if lfs && !pointer {
                        lfs_sizes.borrow_mut().insert(at, meta.len());
                        picture::lfs_pointer_text(NO_OID, meta.len()).len() as u64
                    } else {
                        meta.len()
                    };
                    Some((at, size, stamp))
                }
            }
        };
        // Both passes ask, and an answer holds for the walk.
        let measured: RefCell<HashMap<usize, Option<Measured>>> = RefCell::default();
        let sized = |at: usize| -> Option<Measured> {
            let known = measured.borrow().get(&at).copied();
            known.unwrap_or_else(|| {
                let side = measure(at);
                measured.borrow_mut().insert(at, side);
                side
            })
        };
        // Each side's bytes as git stores them, read once in this walk however
        // many pairs it is in, through the open repository.
        let read: RefCell<HashMap<usize, Option<std::rc::Rc<Vec<u8>>>>> = RefCell::default();
        let bytes_of = |at: usize| {
            read.borrow_mut()
                .entry(at)
                .or_insert_with(|| {
                    self.side_reads.update(|v| v + 1);
                    let change = &changes[at];
                    let side = match change.kind {
                        ChangeKind::Removed => Side::Blob(change.before?),
                        _ => change.after?,
                    };
                    match side {
                        Side::Blob(id) => self.blob(id, &change.path).ok(),
                        // As git stores it, so the score is git's.
                        Side::Worktree => self.read_worktree(change, &mut 0).ok(),
                    }
                    .map(std::rc::Rc::new)
                })
                .clone()
        };
        // Each side cut into chunks once in this walk, however many pairs it is in.
        let cut: RefCell<HashMap<usize, Option<std::rc::Rc<rename::Spans>>>> = RefCell::default();
        let spans_of = |at: usize| {
            if let Some(spans) = cut.borrow().get(&at) {
                return spans.clone();
            }
            let unset = self.diff_attribute(&changes[at]).is_ok_and(Text::unset);
            let spans =
                bytes_of(at).map(|bytes| std::rc::Rc::new(rename::Spans::of_side(&bytes, unset)));
            cut.borrow_mut().insert(at, spans.clone());
            spans
        };
        // Each side the budget paid for in this walk, which is read at most once.
        let charged: RefCell<std::collections::HashSet<usize>> = RefCell::default();
        let charge = |at: usize, size: u64| -> bool {
            if charged.borrow().contains(&at) {
                return true;
            }
            if size > self.walked.pair_budget.get() {
                return false;
            }
            self.walked.pair_budget.update(|v| v - size);
            self.pair_bytes.update(|v| v + size);
            charged.borrow_mut().insert(at);
            true
        };
        let listed: RefCell<std::collections::HashSet<rename::PairKey>> = self
            .walked
            .unscored
            .borrow()
            .iter()
            .map(|candidate| candidate.key)
            .collect::<std::collections::HashSet<_>>()
            .into();
        // Where a candidate's blobs are read, asked once a walk.
        let homes: std::cell::OnceCell<(PathBuf, PathBuf)> = std::cell::OnceCell::new();
        let homes = || homes.get_or_init(|| (self.repo().git_dir().to_owned(), self.lfs_store()));
        // How many more scores the record takes, with those listed counted in.
        let score_room = || {
            let asked = self.pair_scores.borrow().len() + self.walked.unscored.borrow().len();
            self.pairs_kept.get().saturating_sub(asked)
        };
        let no_score_room = || {
            self.walked.room_wanted.set(true);
            self.walked.pairs_unlisted.set(true);
        };
        // The same room, with those the worker was handed counted in too.
        let rest_room = || {
            let rest = self.walked.rest.borrow();
            score_room().saturating_sub(rest.as_ref().map_or(0, rename::Rest::len))
        };
        // Whether the budget covers what is left to read of the two sides.
        let affordable = |pair: &Pair| -> bool {
            let unread = |at: usize, size: u64| {
                if charged.borrow().contains(&at) {
                    0
                } else {
                    size.max(rename::READ_COST)
                }
            };
            let cost = unread(pair.from, pair.sizes.0) + unread(pair.to, pair.sizes.1);
            cost + rename::PAIR_COST <= self.walked.pair_budget.get()
        };
        // A pair's score, where it is known or affordable; the rest go to the
        // worker.
        let weigh = |pair: &Pair| -> Weighed {
            let list = |differ: Option<u64>| {
                let full = self.walked.unscored.borrow().len() >= rename::LISTED_MAX;
                // Past the listing, only what the record still has room
                // for, and only for a worker to hand it to.
                let rests = full && !self.listing.get() && differ.is_none() && rest_room() > 0;
                if full && !rests {
                    self.walked.pairs_unlisted.set(true);
                    return;
                }
                if !listed.borrow_mut().insert(pair.key) {
                    return;
                }
                let sides = Sources {
                    before: self.removed_source(&changes[pair.from], homes()),
                    after: self.added_source(&changes[pair.to], homes()),
                };
                if !rests {
                    self.walked.unscored.borrow_mut().push(rename::Candidate {
                        key: pair.key,
                        sides,
                        differ_score: differ,
                    });
                    return;
                }
                let mut rest = self.walked.rest.borrow_mut();
                let rest = rest.get_or_insert_with(rename::Rest::default);
                let (before, after) = (rest.side(sides.before), rest.side(sides.after));
                rest.push(pair.key, before, after);
            };
            let known = self
                .pair_scores
                .borrow_mut()
                .get_mut(&pair.key)
                .map(|kept| {
                    self.ask(kept);
                    kept.score
                });
            let score = match known {
                Some(score) => score,
                // Past what the scores hold with those listed, a new score
                // would evict another.
                None if score_room() == 0 => {
                    no_score_room();
                    return Weighed::Unscored;
                }
                None if affordable(pair) => {
                    charge(pair.from, pair.sizes.0.max(rename::READ_COST));
                    charge(pair.to, pair.sizes.1.max(rename::READ_COST));
                    let lfs = lfs_size(pair.to).map(|raw| {
                        let old = bytes_of(pair.from).unwrap_or_default();
                        self.lfs_score(&old, &changes[pair.to], raw)
                    });
                    if let Some(LfsScore::Worker(differ)) = lfs {
                        list(Some(differ));
                        return Weighed::Unscored;
                    }
                    self.walked.pair_budget.update(|v| v - rename::PAIR_COST);
                    self.pairs_scored.update(|v| v + 1);
                    let score = match (&lfs, spans_of(pair.from), spans_of(pair.to)) {
                        (Some(LfsScore::Scored(score) | LfsScore::Unfetched(score, _)), ..) => {
                            *score
                        }
                        (None, Some(old), Some(new)) => old.score(&new),
                        _ => 0,
                    };
                    self.keep_score(pair.key, score);
                    // Dropped once the object lands, so the walk after compares.
                    if let Some(LfsScore::Unfetched(_, missing)) = lfs {
                        self.lfs_unfetched.borrow_mut().insert(pair.key, missing);
                    }
                    score
                }
                // An LFS pair costs little; the next frame scores it.
                None if lfs_size(pair.to).is_some() => {
                    self.walked.sides_left.set(true);
                    return Weighed::Later;
                }
                None => {
                    list(None);
                    return Weighed::Unscored;
                }
            };
            Weighed::Scored(score)
        };
        let mut used = std::collections::HashSet::new();
        let mut renames = Vec::new();
        // Git pairs a shared file name first, when it clears the higher bar.
        let named = |side: &[usize]| -> Vec<Measured> {
            side.iter()
                .copied()
                .filter(|&at| shared(at))
                .filter_map(sized)
                .collect()
        };
        let (named_removed, named_added) = (named(&removed), named(&added));
        let by_name: HashMap<&str, Measured> = named_added
            .into_iter()
            .map(|side| (name(side.0), side))
            .collect();
        let mut named: Vec<Pair> = named_removed
            .into_iter()
            .filter_map(|from| Some(Pair::of(from, *by_name.get(name(from.0))?)))
            .filter(|pair| rename::sizes_fit(pair.sizes.0, pair.sizes.1))
            .collect();
        // The cheapest first, so the budget goes furthest.
        named.sort_by_key(|pair| pair.sizes.0 + pair.sizes.1);
        for pair in named {
            if let Weighed::Scored(score) = weigh(&pair)
                && rename::pairs_by_name(score)
            {
                used.extend([pair.from, pair.to]);
                renames.push((pair.from, pair.to));
            }
        }
        if within_limit(renames.len()) {
            let left = |side: &[usize]| -> Vec<usize> {
                side.iter()
                    .copied()
                    .filter(|at| !used.contains(at))
                    .collect()
            };
            let (left_removed, left_added) = (left(&removed), left(&added));
            // One row a removed version and one column an added one: sides of one
            // stamp share their scores.
            let versions = |side: &[usize]| -> Vec<Measured> {
                let mut seen = std::collections::HashSet::new();
                side.iter()
                    .copied()
                    .filter_map(sized)
                    .filter(|&(_, _, stamp)| seen.insert(stamp))
                    .collect()
            };
            let places = |versions: &[Measured]| -> rename::Places {
                (0..).zip(versions).map(|(at, side)| (side.2, at)).collect()
            };
            let rows = versions(&left_removed);
            let mut columns = versions(&left_added);
            // Stable, so a tie stays in the walk's order.
            columns.sort_by_key(|&(_, size, _)| size);
            let (row_of, column_of) = (places(&rows), places(&columns));
            let mut grid = rename::Grid::new(
                &rows.iter().map(|side| side.1).collect::<Vec<_>>(),
                columns.iter().map(|side| side.1).collect(),
            );
            // Each row's scores, by column.
            let mut scores: Vec<Vec<(usize, u64)>> = Vec::with_capacity(rows.len());
            {
                let mut kept = self.pair_scores.borrow_mut();
                for (row, &(_, _, stamp)) in rows.iter().enumerate() {
                    let mut known = Vec::new();
                    for (&(_, added), dated) in kept.range_mut((stamp, 0)..=(stamp, u64::MAX)) {
                        if let Some(&column) = column_of.get(&added)
                            && grid.take(row, column)
                        {
                            self.ask(dated);
                            known.push((column, dated.score));
                        }
                    }
                    scores.push(known);
                }
            }
            // Those the file-name pass listed.
            for (removed, added) in listed.borrow().iter() {
                if let (Some(&row), Some(&column)) = (row_of.get(removed), column_of.get(added)) {
                    grid.take(row, column);
                }
            }
            let lfs: Vec<bool> = columns
                .iter()
                .map(|&(at, ..)| lfs_size(at).is_some())
                .collect();
            let (mut handed, mut later) = (false, 0);
            while grid.left() > 0 {
                // With no room left, none of the pairs is looked for.
                let next = if score_room() > 0 { grid.peek() } else { None };
                let Some((row, column)) = next else {
                    no_score_room();
                    break;
                };
                let pair = Pair::of(rows[row], columns[column]);
                let full = self.walked.unscored.borrow().len() >= rename::LISTED_MAX;
                if full && !handed && !self.listing.get() && !lfs[column] && !affordable(&pair) {
                    handed = true;
                    // Every pair after it is as large, so the worker finds them
                    // itself. Only a frame weighs an LFS pair, so those stay.
                    let mut held = std::mem::take(&mut grid);
                    if lfs.contains(&true) {
                        grid = held.clone();
                        grid.take_columns(|column| !lfs[column]);
                        held.take_columns(|column| lfs[column]);
                    }
                    let len = held.left().min(rest_room());
                    if len < held.left() {
                        self.walked.pairs_unlisted.set(true);
                    }
                    if len > 0 {
                        let mut rest = self.walked.rest.borrow_mut();
                        let rest = rest.get_or_insert_with(rename::Rest::default);
                        let removed = rows
                            .iter()
                            .map(|&(at, _, stamp)| {
                                (stamp, rest.side(self.removed_source(&changes[at], homes())))
                            })
                            .collect();
                        let added = columns
                            .iter()
                            .map(|&(at, _, stamp)| {
                                (stamp, rest.side(self.added_source(&changes[at], homes())))
                            })
                            .collect();
                        rest.hold_grid(held, len, removed, added);
                    }
                    continue;
                }
                grid.take(row, column);
                match weigh(&pair) {
                    Weighed::Scored(score) => scores[row].push((column, score)),
                    Weighed::Later => {
                        later += 1;
                        if later == rename::LATER_MAX {
                            grid.take_columns(|column| lfs[column]);
                        }
                    }
                    Weighed::Unscored => {}
                }
            }

            // Each side's file name, and its version's place in the grid. A side
            // git does not score was not measured, and has none.
            let place = |at: usize, of: &rename::Places| {
                let (_, _, stamp) = measured.borrow().get(&at).copied().flatten()?;
                of.get(&stamp).copied()
            };
            let (from, to) = (left(&every_removed), left(&added));
            let sources: Vec<_> = from
                .iter()
                .map(|&at| (name(at), place(at, &row_of)))
                .collect();
            let targets: Vec<_> = to
                .iter()
                .map(|&at| (name(at), place(at, &column_of)))
                .collect();
            renames.extend(
                rename::best_pairs(&sources, &targets, &scores)
                    .into_iter()
                    .map(|(source, target)| (from[source], to[target])),
            );
        }
        renamed(changes, &renames)
    }

    /// Where a removal's side of a candidate pair is read from, raw, with no
    /// file touched to say so. One that is an LFS pointer is under 1 KiB and
    /// pairs only with a side as small, which the frame always scores itself.
    fn removed_source(
        &self,
        change: &FileChange,
        (git_dir, store): &(PathBuf, PathBuf),
    ) -> Option<Source> {
        change.before.map(|id| Source::Blob {
            git_dir: git_dir.clone(),
            id,
            store: store.clone(),
        })
    }

    /// The same for an addition's side.
    fn added_source(
        &self,
        change: &FileChange,
        (git_dir, store): &(PathBuf, PathBuf),
    ) -> Option<Source> {
        match change.after? {
            Side::Blob(id) => Some(Source::Blob {
                git_dir: git_dir.clone(),
                id,
                store: store.clone(),
            }),
            Side::Worktree => Some(Source::File(change.disk_path(&self.workdir))),
        }
    }

    /// `walk` on the listing's budgets, for a caller with no worker.
    pub(crate) fn whole<T>(&self, walk: impl FnOnce() -> T) -> T {
        let listing = self.listing.replace(true);
        let walked = walk();
        self.listing.set(listing);
        walked
    }

    /// `frame`, or the listing's budget in the listing's walk.
    fn walk_budget(&self, frame: u64) -> u64 {
        if self.listing.get() {
            rename::LISTING_BUDGET
        } else {
            frame
        }
    }

    /// A fresh scoring budget, and room in a full record, for the frame about
    /// to walk.
    pub(crate) fn renew_pair_budget(&self) {
        // Scores for files long gone would fill the record and refuse every
        // new pair.
        let last = self.pair_frame.get();
        self.pair_frame.set(last + 1);
        self.stale_keys.borrow_mut().take();
        let mut scores = self.pair_scores.borrow_mut();
        let asked = self.pairs_asked.take();
        debug_assert_eq!(
            asked,
            scores.values().filter(|dated| dated.frame == last).count()
        );
        if scores.len() >= self.pairs_kept.get() && asked < scores.len() {
            scores.retain(|_, kept| kept.frame == last);
            self.pair_epoch.update(|v| v + 1);
        }
        // A score made without its object goes once the object lands, or once
        // no walk asks for it. Each object is looked for once.
        let mut landed: HashMap<PathBuf, bool> = HashMap::new();
        self.lfs_unfetched.borrow_mut().retain(|key, missing| {
            let asked = scores.get(key).is_some_and(|kept| kept.frame == last);
            let landed = *landed
                .entry(missing.clone())
                .or_insert_with(|| missing.is_file());
            if landed || !asked {
                scores.remove(key);
                return false;
            }
            true
        });
        drop(scores);
        self.walked.renew(self.walk_budget(rename::FRAME_BUDGET));
    }

    /// Whether this frame's walks left a side unweighed for want of budget.
    pub(crate) fn sides_left(&self) -> bool {
        self.walked.sides_left.get()
    }

    /// Whether a pair waits for room that the next frame makes, by dropping
    /// a score this frame did not ask for. Short of full, the room comes with
    /// the worker's answers instead.
    pub(crate) fn room_coming(&self) -> bool {
        let scores = self.pair_scores.borrow();
        self.walked.room_wanted.get()
            && scores.len() >= self.pairs_kept.get()
            && self.pairs_asked.get() < scores.len()
    }

    /// Date a score by the frame that asks for it.
    fn ask(&self, dated: &mut DatedScore) {
        if dated.frame != self.pair_frame.get() {
            dated.frame = self.pair_frame.get();
            self.pairs_asked.update(|v| v + 1);
        }
    }

    /// Whether this frame's walks had more pairs for the worker than they listed.
    pub(crate) fn pairs_unlisted(&self) -> bool {
        self.walked.pairs_unlisted.get()
    }

    /// The pairs the last walks could not afford to score.
    pub(crate) fn unscored_pairs(&self) -> Vec<rename::Candidate> {
        self.walked.unscored.borrow().clone()
    }

    pub(crate) fn take_unscored(&self) -> Vec<rename::Candidate> {
        let scores = self.pair_scores.borrow();
        let mut listed = self.walked.unscored.borrow_mut();
        listed
            .drain(..)
            .filter(|candidate| !scores.contains_key(&candidate.key))
            .collect()
    }

    pub(crate) fn take_rest(&self) -> Option<rename::Rest> {
        let mut rest = self.walked.rest.take()?;
        let scores = self.pair_scores.borrow();
        let filed = self.walked.filed.take().into_iter();
        rest.leave_out(filed.filter(|key| scores.contains_key(key)).collect());
        Some(rest)
    }

    /// Whether a walk leaves the large files it cannot answer for to the worker,
    /// for whoever takes [`Self::take_met`].
    pub(crate) fn compare_aside(&self, on: bool) {
        self.compare_aside.set(on);
    }

    /// What the last walk of the working tree left unread, and when the files read
    /// too early settle. Once per walk.
    pub(crate) fn take_met(&self) -> (Vec<Unread>, Option<SystemTime>) {
        let Some(comparing) = self.comparing.take() else {
            return (Vec::new(), None);
        };
        let met = comparing.take();
        self.verdicts.replace(Arc::new(met.verdicts));
        (met.unread, met.settles)
    }

    /// File what the worker read, for the next walk.
    pub(crate) fn learn_compared(&self, found: Vec<Compared>) {
        let mut verdicts = self.verdicts.borrow_mut();
        for Compared { unread, verdict } in found {
            if let Some(verdict) = verdict {
                Arc::make_mut(&mut verdicts).insert(unread.key, verdict);
            }
        }
    }

    /// Read the version `unread` names and compare it as git would store it, or
    /// `None` when the file is no longer that version or cannot be read.
    pub(crate) fn compare(&self, unread: &Unread) -> Option<Verdict> {
        let version = unread.version;
        let rela = git::path_of(&unread.key)?;
        let path = self.workdir.join(rela);
        let stands = || fingerprint(&path) == Some(version.print);
        let started = SystemTime::now();
        let mut filter = Filter::new(&self.status.borrow()).ok()?;
        let stored = filter.storing(rela).ok()?;
        // Opened first: one that opens and does not convert has changed, as git
        // lists it, and one that does not open says nothing.
        std::fs::File::open(&path).ok()?;
        let id = filter.object_id(rela, &path);
        let read = Version { stored, ..version };
        stands().then(|| Verdict::new(read, id != Some(version.id), started))
    }

    pub(crate) fn hand_sides(&self, on: bool) {
        self.sides_handed.set(on);
    }

    /// File the sizes the worker read; whether any was new.
    pub(crate) fn learn_sides(&self, found: rename::SideSizes) -> bool {
        let blobs = keep_sides(&self.blob_sizes, found.blobs);
        let pointers = keep_sides(&self.worktree_pointers, found.pointers);
        blobs || pointers
    }

    /// File a score the picture worker found.
    pub(crate) fn learn_pair(&self, key: rename::PairKey, score: u64) {
        if self.walked.rest.borrow().is_some() {
            self.walked.filed.borrow_mut().push(key);
        }
        self.keep_score(key, score);
    }

    /// Keep a pair's score, bounded by the record's size: a full record makes
    /// room by dropping a score this frame has not asked for, and drops the new
    /// one when there is none.
    fn keep_score(&self, key: rename::PairKey, score: u64) {
        let mut scores = self.pair_scores.borrow_mut();
        let frame = self.pair_frame.get();
        if scores.len() >= self.pairs_kept.get() && !scores.contains_key(&key) {
            // Found once a frame, since a score only goes stale at a renew.
            let mut stale_keys = self.stale_keys.borrow_mut();
            let stale_keys = stale_keys.get_or_insert_with(|| {
                scores
                    .iter()
                    .filter(|(_, dated)| dated.frame < frame)
                    .map(|(&stale, _)| stale)
                    .collect()
            });
            let still = |stale: &rename::PairKey| {
                scores.get(stale).is_some_and(|dated| dated.frame < frame)
            };
            let Some(stale) = std::iter::from_fn(|| stale_keys.pop()).find(still) else {
                return;
            };
            scores.remove(&stale);
            self.pair_epoch.update(|v| v + 1);
        }
        let known = scores.insert(key, DatedScore { score, frame });
        if known.is_none_or(|dated| dated.frame != frame) {
            self.pairs_asked.update(|v| v + 1);
        }
    }

    /// Hold at most `kept` rename scores, so a test can fill the record with
    /// a fixture of a few dozen files. A test seam.
    #[doc(hidden)]
    pub fn keep_pairs(&self, kept: usize) {
        self.pairs_kept.set(kept);
    }

    /// The most scores the record holds.
    pub(crate) fn pairs_kept(&self) -> usize {
        self.pairs_kept.get()
    }

    /// How many times the record dropped scores.
    pub(crate) fn pair_epoch(&self) -> u64 {
        self.pair_epoch.get()
    }

    /// Candidate bytes scored so far.
    pub(crate) fn pair_bytes(&self) -> u64 {
        self.pair_bytes.get()
    }

    /// Pairs scored so far.
    pub(crate) fn pairs_scored(&self) -> u64 {
        self.pairs_scored.get()
    }

    /// Rename sides read so far.
    pub(crate) fn side_reads(&self) -> u64 {
        self.side_reads.get()
    }

    /// The commit this branch left the one it tracks, and what to call it.
    ///
    /// The name matters as much as the id: a reader is thinking `main`, not a
    /// hash, so the header draws the branch and the diff uses the merge-base
    /// behind it. Resolved through the branch's own upstream first, then the
    /// remote's default, then the two names a repository with neither is
    /// overwhelmingly likely to use.
    ///
    /// # Errors
    ///
    /// There is no other branch to measure from, or no commit in common with it.
    pub fn branch_point(&self) -> Result<(gix::ObjectId, String)> {
        self.point_and_tip().map(|(at, named, _, _)| (at, named))
    }

    /// Commits on the branch point's ref and not on HEAD, up to one past
    /// [`crate::AHEAD_CAP`]. Can walk the whole history: not for the frame
    /// thread.
    ///
    /// # Errors
    ///
    /// As [`Worktree::branch_point`], or a history with a commit missing or
    /// unreadable, so a count is never short.
    pub fn point_ahead(&self) -> Result<u32> {
        let (_, _, tip, head) = self.point_and_tip()?;
        let (ahead, _) = git::ahead_behind(&self.repo(), tip, head).map_err(Error::Standing)?;
        Ok(crate::others::capped(ahead))
    }

    /// The branch point, the ref it was found on, that ref's commit, and HEAD.
    fn point_and_tip(&self) -> Result<(gix::ObjectId, String, gix::ObjectId, gix::ObjectId)> {
        let repo = self.repo();
        let head = git::head(&repo).map_err(Error::Standing)?;
        for (reference, named) in self.candidates() {
            let Some(other) = git::peeled(&repo, &reference) else {
                continue;
            };
            // A branch that is its own upstream has no point to measure from:
            // the merge-base is HEAD and the run would be empty for a reason
            // nothing on screen explains.
            if other == head {
                continue;
            }
            if let Some(base) = git::merge_base(&repo, head, other) {
                return Ok((base, named, other, head));
            }
        }
        Err(Error::NoBranchPoint)
    }

    /// The references `branch_point` tries, in order, with the name each would
    /// put in the header.
    fn candidates(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        out.extend(git::upstream(&self.repo()));
        for name in ["main", "master"] {
            out.push((format!("refs/heads/{name}"), name.to_owned()));
            out.push((
                format!("refs/remotes/origin/{name}"),
                format!("origin/{name}"),
            ));
        }
        out
    }

    /// `want` commits in `git log`'s order, from HEAD or from the one after
    /// `after`.
    ///
    /// The walk is kept between pages, so a page that resumes the last one costs a
    /// page. A first page leaves it in place while HEAD is where it started, or
    /// fewer than a page of commits straight on top of it: the list asks for one on every
    /// write, and a reader deep in the history would otherwise pay for the whole walk
    /// back on the next page. Any other `after` walks again from HEAD up to it, or,
    /// once the walk is older than `after`, from `after` itself.
    ///
    /// # Errors
    ///
    /// HEAD is unborn, or the walk fails, which is [`Error::History`].
    pub fn commits_from(&self, after: Option<gix::ObjectId>, want: usize) -> Result<Page> {
        self.paged(after, want).map(|(page, _)| page)
    }

    /// The first `want` commits from HEAD, and whether the kept walk started again
    /// with them.
    ///
    /// It starts again unless HEAD is where the walk began or fewer than a page of
    /// commits straight on top of it. A list holding later pages then holds another
    /// walk's rows, and resuming from them would skip what the new HEAD reaches.
    ///
    /// # Errors
    ///
    /// As [`Worktree::commits_from`].
    pub fn head_page(&self, want: usize) -> Result<HeadPage> {
        self.paged(None, want)
            .map(|(page, restarted)| HeadPage { page, restarted })
    }

    /// Drop the walk [`Worktree::commits_from`] keeps, and the memory it holds.
    #[doc(hidden)]
    pub fn drop_history(&self) {
        *self.history.borrow_mut() = None;
    }

    /// [`Worktree::commits_from`], and whether a page from HEAD replaced the kept
    /// walk.
    fn paged(&self, after: Option<gix::ObjectId>, want: usize) -> Result<(Page, bool)> {
        let paged = self.walk_page(after, want);
        // A page that failed part way leaves the walk past rows nobody was given.
        if paged.is_err() {
            self.drop_history();
        }
        paged
    }

    fn walk_page(&self, after: Option<gix::ObjectId>, want: usize) -> Result<(Page, bool)> {
        let repo = self.repo();
        let mut kept = self.history.borrow_mut();
        let mut page = Page::default();
        let resumed = after.is_some() && kept.as_ref().is_some_and(|walk| walk.last == after);
        let mut fresh = None;
        if !resumed {
            let head = git::head(&repo).map_err(Error::History)?;
            let mut walk = git::History::from(&repo, head).map_err(Error::History)?;
            if let Some(after) = after {
                // Past `after`'s time, HEAD's walk cannot reach it: commits come
                // newest first.
                let at = git::History::time_of(&repo, after).map_err(Error::History)?;
                while walk.last != Some(after) && walk.next_time().is_some_and(|time| time >= at) {
                    let Some(next) = walk.next(&repo) else {
                        break;
                    };
                    next.map_err(Error::History)?;
                    page.visited += 1;
                }
                if walk.last != Some(after) {
                    walk = git::History::from(&repo, after).map_err(Error::History)?;
                    walk.next(&repo).transpose().map_err(Error::History)?;
                    page.visited += 1;
                }
            }
            fresh = Some(walk);
        }
        // Resumed only when a walk is kept, so one of the two is there.
        let Some(walk) = fresh.as_mut().or(kept.as_mut()) else {
            return Ok((page, false));
        };
        while page.commits.len() < want {
            let Some(next) = walk.next(&repo) else {
                break;
            };
            let walked = next.map_err(Error::History)?;
            page.visited += 1;
            page.commits.push(Landmark {
                id: walked.id,
                parents: walked.parents,
                named: walked.id.to_hex_with_len(SHORT_ID).to_string(),
                subject: walked.subject,
                when: walked.time,
            });
        }
        page.more = walk.more();
        let mut restarted = false;
        if let Some(fresh) = fresh {
            let on_top = after.is_none()
                && kept.as_ref().is_some_and(|walk| {
                    git::straight_to(&repo, fresh.tip, walk.tip, want.saturating_sub(1))
                });
            match kept.as_mut() {
                Some(walk) if on_top => walk.tip = fresh.tip,
                _ => {
                    restarted = after.is_none();
                    *kept = Some(fresh);
                }
            }
        }
        Ok((page, restarted))
    }

    /// The run this standing names, which for `Current` is the pane's own walk.
    ///
    /// It pairs moved files within the budget [`Worktree::changes_of`] names.
    ///
    /// # Errors
    ///
    /// The walk fails, which is a failure of the whole comparison.
    #[doc(hidden)]
    pub fn changes_at<'h>(
        &self,
        standing: &Standing,
        options: ChangeOptions<'h>,
    ) -> Result<Changes<'h>> {
        self.whole(|| {
            self.renew_pair_budget();
            self.walk_at(standing, options)
        })
    }

    /// [`Worktree::changes_at`] on the budget already set, for a frame's walks.
    pub(crate) fn walk_at<'h>(
        &self,
        standing: &Standing,
        options: ChangeOptions<'h>,
    ) -> Result<Changes<'h>> {
        let collected = match standing {
            Standing::Current => return self.walk_of(Origin::Unstaged, options),
            Standing::Since { at, .. } => {
                let tree = git::tree(&self.repo(), *at).map_err(Error::Standing)?.id;
                self.since(tree, options)?
            }
            Standing::From { at, .. } => {
                let tree = {
                    let repo = self.repo();
                    let (_, before) = Self::commit_tree(&repo, *at)?;
                    before.map_or_else(|| git::empty_tree(&repo), |tree| tree.id)
                };
                self.since(tree, options)?
            }
            Standing::Only { at, .. } => self.only(*at, options)?,
        };
        Ok(Changes::over(
            Inner::Collected(collected.into_iter()),
            options.hide,
        ))
    }

    /// One commit alone: its first parent's tree against its own.
    ///
    /// The first parent and not a merge of all of them, which is what `git show`
    /// does: a merge's other parents are the branch it took in, and drawing them
    /// would report work this commit did not do as work it did. A root commit has
    /// no parent and is measured against the empty tree, so the commit that
    /// created the repository reads as the additions it made.
    ///
    /// Nothing here touches the working tree, and that is the whole of what makes
    /// this reading a still picture: both ends are trees the object database
    /// already holds, so a write while the pane is parked changes nothing under
    /// it.
    ///
    /// # Errors
    ///
    /// The commit, either tree, or the diff between them cannot be read.
    fn only(&self, at: gix::ObjectId, options: ChangeOptions<'_>) -> Result<Vec<FileChange>> {
        let repo = self.repo();
        let (tree, before) = Self::commit_tree(&repo, at)?;

        let rewrites = options.track_renames.then(git::exact_rewrites);
        let changes: Vec<FileChange> = git::tree_changes(&repo, before.as_ref(), &tree, rewrites)
            .map_err(Error::Comparison)?
            .iter()
            .filter_map(committed_change)
            .collect();
        Ok(if options.track_renames {
            self.paired(changes)
        } else {
            changes
        })
    }

    /// The tree of commit `at` and its first parent, which a root commit and a
    /// shallow clone's oldest commits do not have, as in `git show`.
    ///
    /// # Errors
    ///
    /// [`Error::Standing`] where the commit cannot be read, so nobody can stand
    /// there, and [`Error::Comparison`] for the rest, which leaves the reader
    /// where they are.
    fn commit_tree<'r>(
        repo: &'r gix::Repository,
        at: gix::ObjectId,
    ) -> Result<(gix::Tree<'r>, Option<gix::Tree<'r>>)> {
        let (tree, parent) = git::commit_tree(repo, at).map_err(Error::Standing)?;
        let cut = git::is_cut(repo, at).map_err(Error::Comparison)?;
        let before = parent
            .filter(|_| !cut)
            .map(|parent| git::tree(repo, parent).map_err(Error::Comparison))
            .transpose()?;
        Ok((tree, before))
    }

    /// Everything since `tree`, against the working tree.
    ///
    /// Two walks, because `gix` offers tree-against-index and
    /// index-against-worktree and the working tree is not a tree. The path set is
    /// their union, and **each path's before side is the base tree's**, which is
    /// what makes this one diff against `tree` rather than two diffs printed
    /// together: a file changed on both sides of the index would otherwise show
    /// its index blob as the thing it changed from, which is a state the reader
    /// never asked about.
    ///
    /// A path that cancels by *existence* is not a row at all, and [`compose`]
    /// says why. A path that cancels by *content* is one: detecting that it came
    /// back to the base bytes is a read per path, and spec §3's I4 says a
    /// walk does not read content, so the diff under it draws zero hunks and says
    /// so, which is the cheaper honesty.
    ///
    /// # Errors
    ///
    /// Either walk fails, which is a failure of the whole comparison.
    fn since(&self, tree: gix::ObjectId, options: ChangeOptions<'_>) -> Result<Vec<FileChange>> {
        // Neither half filters: `changes_at` wraps the union in one [`Changes`],
        // and a filter inside a half drops its own hidden count on the floor,
        // which is a number the header owes the reader.
        let unfiltered = ChangeOptions {
            hide: None,
            ..options
        };
        let from_base = self.against_index(tree, unfiltered)?;
        let mut unstaged = Vec::new();
        for change in self.walk_of(Origin::Unstaged, unfiltered)? {
            unstaged.push(change?);
        }

        // Indexed by path rather than owned by a map: the union wants one pass
        // over each walk, and the pane draws the order the walk found them in,
        // which a `HashMap` gives back differently every process.
        let mut at: HashMap<PathKey, usize> = from_base
            .iter()
            .enumerate()
            .map(|(i, change)| (Box::from(change.key()), i))
            .collect();
        let mut from_base: Vec<Option<FileChange>> = from_base.into_iter().map(Some).collect();

        let mut out = Vec::with_capacity(from_base.len() + unstaged.len());
        for mut change in unstaged {
            // Under its own name, then under the name a *rename* came from: a path
            // the branch renamed and the working tree renamed again is in the two
            // walks under two different names, and pairing only on the first leaves
            // the middle name as a row for a file that is not on disk. A copy is
            // not that case and must not take the fallback, because its source is
            // still there and still owns whatever the branch did to it.
            let vacated = match &change.kind {
                ChangeKind::Renamed { .. } => change.source_key(),
                _ => None,
            };
            let based = at
                .remove(change.key())
                .or_else(|| vacated.and_then(|from| at.remove(from)))
                .and_then(|i| from_base[i].take());
            if let Some(based) = based {
                // The path moved on both sides of the index. What it changed from
                // is the base tree's blob, and what it is now is on disk.
                let Some(kind) = compose(&based.kind, &change.kind) else {
                    continue;
                };
                change.before = based.before;
                change.kind = kind;
            }
            change.origin = Origin::Unstaged;
            out.push(change);
        }
        // Whatever the working tree did not touch is the base-to-index change
        // whole, and its index blob is what the file holds. In the order that walk
        // reported them, which is the order the pane draws.
        out.extend(from_base.into_iter().flatten().map(|mut change| {
            change.origin = Origin::Unstaged;
            change
        }));
        Ok(out)
    }

    /// Start watching this working tree for change.
    ///
    /// # Errors
    ///
    /// The filesystem watcher cannot be armed on this worktree.
    pub fn watch(&self, options: WatchOptions) -> Result<Watcher<'_>> {
        Watcher::new(
            &self.repo(),
            &self.filter_sources[0],
            self.loaded_config.get(),
            &self.workdir,
            options,
        )
    }

    /// Start a frame over this working tree.
    pub fn frame(&self) -> Frame<'_> {
        Frame::new(self)
    }

    /// Compute the line-level diff for one change.
    ///
    /// # Errors
    ///
    /// Either side cannot be read: the working-tree file is unreadable, or the index names an
    /// object the database does not hold.
    ///
    /// Asked about one file, so it reports that file's failure to the caller who
    /// asked. [`Frame::diff`](crate::Frame::diff) draws the same failure instead,
    /// because a frame serving a screen cannot lose the entries beside it.
    #[doc(hidden)]
    pub fn diff(&self, change: &FileChange) -> Result<FileDiff> {
        self.diff_counted(change, true, &mut 0)
    }

    /// [`Worktree::diff`], reporting the type probes it spent. `svg` says
    /// whether a changed SVG is drawn rather than diffed as text.
    pub(crate) fn diff_counted(
        &self,
        change: &FileChange,
        svg: bool,
        probes: &mut u64,
    ) -> Result<FileDiff> {
        self.lfs_missing.borrow_mut().clear();
        if !change.is_diffable() {
            // A conflict and a type change are states rather than diffs, and this
            // method deliberately reads nothing for them.
            return Ok(FileDiff::without_hunks(change.path.clone(), None));
        }

        let diff = self.diff_attribute(change)?;
        if let Some((mut picture, cost)) = self.drawn_vector(change, svg, diff) {
            let mut drawn = hunk::compute(change.path.clone(), &[], &[], Text::BINARY);
            drawn.bytes = cost;
            self.stamp(change, &mut picture);
            drawn.picture = Some(picture);
            return Ok(drawn);
        }
        if let Some(window) = self.early_binary(change, diff) {
            let mut binary = hunk::compute(change.path.clone(), &[], &[], Text::BINARY);
            binary.bytes = window.len() as u64;
            // Nothing was sniffed when the attribute decided.
            let sniffed = (!diff.unset()).then_some(window.as_slice());
            binary.picture = self.early_picture(change, sniffed, &mut binary.bytes);
            if let Some(picture) = binary.picture.as_mut() {
                self.stamp(change, picture);
            }
            return Ok(binary);
        }
        let (before, after) = self.sides(change, probes)?;
        let mut diff = hunk::compute(change.path.clone(), &before, &after, diff);
        if diff.binary {
            diff.picture = self.held_picture(change, &before, &after, &mut diff.bytes);
            if let Some(picture) = diff.picture.as_mut() {
                self.stamp(change, picture);
            }
        }
        Ok(diff)
    }

    /// The picture of a change whose sides are both in memory.
    fn held_picture(
        &self,
        change: &FileChange,
        before: &[u8],
        after: &[u8],
        cost: &mut u64,
    ) -> Option<Picture> {
        let named = Format::named(&change.path);
        let before = change.before.map(|_| self.held_side(before, named, cost));
        let after = change.after.map(|_| self.held_side(after, named, cost));
        Picture::of(before, after)
    }

    /// The picture of a change found binary before its sides were read. The new
    /// side goes first, and the old side is read only when the new one is an
    /// image, so a binary that is not one costs its sniff `window` alone.
    fn early_picture(
        &self,
        change: &FileChange,
        window: Option<&[u8]>,
        cost: &mut u64,
    ) -> Option<Picture> {
        let named = Format::named(&change.path);
        let after = match change.after {
            Some(Side::Worktree) if window.is_some_and(|head| !picture::may_be(head, named)) => {
                return None;
            }
            Some(Side::Worktree) => {
                let path = change.disk_path(&self.workdir);
                // A link's bytes are its target, and a fifo blocks whoever opens it.
                if change.maybe_symlink
                    && !std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file())
                {
                    return None;
                }
                Some(self.file_side(&path, true, named, cost))
            }
            Some(Side::Blob(id)) => Some(self.blob_side(id, &change.path, named, cost)),
            None => None,
        };
        if after == Some(None) {
            return None;
        }
        let before = change
            .before
            .map(|id| self.blob_side(id, &change.path, named, cost));
        Picture::of(before, after)
    }

    /// The picture of a changed SVG or PDF, and the bytes read to learn it:
    /// none when an attribute makes it binary or the new path's attribute says
    /// how to diff it, or a side gives no size.
    fn drawn_vector(&self, change: &FileChange, svg: bool, diff: Text) -> Option<(Picture, u64)> {
        if !svg || diff.unset() || diff.after.is_some() {
            return None;
        }
        let mut cost = 0;
        let picture = if picture::svg_named(&change.path) {
            self.svg_picture(change, &mut cost)
        } else if picture::pdf_named(&change.path) {
            self.pdf_picture(change, &mut cost)
        } else {
            return None;
        };
        picture.map(|picture| (picture, cost))
    }

    /// The picture of a changed PDF when every side it has gives a size. Each
    /// side is read whole, up to [`picture::PDF_LIMIT`].
    fn pdf_picture(&self, change: &FileChange, cost: &mut u64) -> Option<Picture> {
        use std::io::Read;
        let blob = |id: gix::ObjectId, cost: &mut u64| {
            // Its size from the object's header, without inflating it.
            let length = git::object_size(&self.repo(), id)?;
            if length > picture::PDF_LIMIT {
                return None;
            }
            if length > picture::PDF_SIZED_HERE {
                return Some(picture::pdf_unsized(length));
            }
            let held = self.blob(id, &change.path).ok()?;
            *cost += held.len() as u64;
            picture::pdf_side(held)
        };
        let after = match change.after {
            Some(Side::Worktree) => {
                let path = change.disk_path(&self.workdir);
                let meta = std::fs::symlink_metadata(&path).ok()?;
                // A link's bytes are its target, and a fifo blocks whoever opens it.
                if !meta.is_file() || meta.len() > picture::PDF_LIMIT {
                    return None;
                }
                if meta.len() > picture::PDF_SIZED_HERE {
                    // Only its header here; the worker reads the rest.
                    let mut head = Vec::new();
                    std::fs::File::open(&path)
                        .ok()?
                        .take(picture::PDF_HEAD as u64)
                        .read_to_end(&mut head)
                        .ok()?;
                    *cost += head.len() as u64;
                    Some(picture::pdf_headed(&head).then(|| picture::pdf_unsized(meta.len())))
                } else {
                    let bytes = std::fs::read(&path).ok()?;
                    *cost += bytes.len() as u64;
                    Some(picture::pdf_side(bytes))
                }
            }
            Some(Side::Blob(id)) => Some(blob(id, cost)),
            None => None,
        };
        let before = change.before.map(|id| blob(id, cost));
        Picture::of(before, after)
    }

    /// The picture of a changed SVG when every side it has gives a size. Reads
    /// the start of a worktree side only, and a blob whole.
    fn svg_picture(&self, change: &FileChange, cost: &mut u64) -> Option<Picture> {
        use std::io::Read;
        let blob = |id, cost: &mut u64| {
            let held = self.blob(id, &change.path).ok()?;
            *cost += held.len() as u64;
            picture::svg_side(&held, held.len() as u64)
        };
        let after = match change.after {
            Some(Side::Worktree) => {
                let path = change.disk_path(&self.workdir);
                let meta = std::fs::symlink_metadata(&path).ok()?;
                // A link's bytes are its target, and a fifo blocks whoever opens it.
                if !meta.is_file() {
                    return None;
                }
                let mut head = Vec::new();
                std::fs::File::open(&path)
                    .ok()?
                    .take(picture::SVG_HEAD)
                    .read_to_end(&mut head)
                    .ok()?;
                *cost += head.len() as u64;
                Some(picture::svg_side(&head, meta.len()))
            }
            Some(Side::Blob(id)) => Some(blob(id, cost)),
            None => None,
        };
        let before = change.before.map(|id| blob(id, cost));
        Picture::of(before, after)
    }

    /// A blob's side, read whole because the object database has no partial read.
    /// A blob that cannot be read only costs the size line, never the diff.
    fn blob_side(
        &self,
        id: gix::ObjectId,
        path: &str,
        named: Option<Format>,
        cost: &mut u64,
    ) -> Option<ImageSide> {
        let held = self.blob(id, path).ok()?;
        *cost += held.len() as u64;
        self.held_side(&held, named, cost)
    }

    /// One side already in memory, or the LFS object it points at.
    fn held_side(&self, bytes: &[u8], named: Option<Format>, cost: &mut u64) -> Option<ImageSide> {
        match picture::lfs_oid(bytes) {
            Some(oid) => self.lfs_side(oid, named, cost),
            None => {
                picture::side_of(std::io::Cursor::new(bytes), bytes.len() as u64, named).flatten()
            }
        }
    }

    /// The object an LFS pointer names, from this repository's local store.
    fn lfs_side(&self, oid: &str, named: Option<Format>, cost: &mut u64) -> Option<ImageSide> {
        let path = match self.lfs_path(oid) {
            Ok(path) => path,
            Err(missing) => {
                self.lfs_missing.borrow_mut().push(missing);
                return None;
            }
        };
        self.file_side(&path, false, named, cost)
    }

    /// The LFS objects the last [`Self::diff_counted`] found missing.
    pub(crate) fn take_lfs_missing(&self) -> Vec<PathBuf> {
        std::mem::take(&mut self.lfs_missing.borrow_mut())
    }

    /// Where the LFS object `oid` is stored, when it is a file there, and where it
    /// would be otherwise. Followed, so a store reached through a link reads, and
    /// a fifo is never opened.
    fn lfs_path(&self, oid: &str) -> std::result::Result<PathBuf, PathBuf> {
        let path = picture::lfs_object(&self.lfs_store(), oid);
        if std::fs::metadata(&path).is_ok_and(|meta| meta.is_file()) {
            Ok(path)
        } else {
            Err(path)
        }
    }

    fn lfs_store(&self) -> PathBuf {
        lfs_store_of(&self.repo())
    }

    /// Where both sides of a changed image can be read from on another thread.
    /// Nothing is read here but a short worktree file that may be an LFS pointer.
    #[doc(hidden)]
    pub fn image_sources(&self, change: &FileChange) -> Sources {
        let blob = |id| Source::Blob {
            git_dir: self.repo().git_dir().to_owned(),
            id,
            store: self.lfs_store(),
        };
        let after = match change.after {
            Some(Side::Blob(id)) => Some(blob(id)),
            Some(Side::Worktree) => {
                let path = change.disk_path(&self.workdir);
                let pointer = std::fs::metadata(&path)
                    .ok()
                    .filter(|meta| meta.len() < picture::POINTER_MAX as u64)
                    .and_then(|_| std::fs::read(&path).ok())
                    .and_then(|head| {
                        picture::lfs_oid(&head).and_then(|oid| self.lfs_path(oid).ok())
                    });
                Some(Source::File(pointer.unwrap_or(path)))
            }
            None => None,
        };
        Sources {
            before: change.before.map(blob),
            after,
        }
    }

    /// Fill each side's stamp: the blob's id, or the worktree file's path and
    /// `stat`.
    fn stamp(&self, change: &FileChange, picture: &mut Picture) {
        if let (Some(side), Some(id)) = (picture.before.as_mut(), change.before) {
            side.stamp = picture::blob_stamp(&id);
        }
        if let Some(side) = picture.after.as_mut() {
            side.stamp = match change.after {
                Some(Side::Blob(id)) => picture::blob_stamp(&id),
                _ => std::fs::metadata(change.disk_path(&self.workdir)).map_or_else(
                    |_| picture::unread_stamp(&change.path),
                    |meta| picture::path_stamp(&change.path, &meta),
                ),
            };
        }
    }

    /// A file's side, read through its header in the steps of
    /// [`picture::HEAD_LIMITS`], so at most their sum is read. A pointer is followed to its LFS object when
    /// `follow` is set, and an object is never followed.
    fn file_side(
        &self,
        path: &Path,
        follow: bool,
        named: Option<Format>,
        cost: &mut u64,
    ) -> Option<ImageSide> {
        use std::io::{Read, Seek};
        let file = std::fs::File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() {
            return None;
        }
        let length = meta.len();
        if length < picture::POINTER_MAX as u64 {
            let mut head = Vec::new();
            let read = (&file)
                .take(picture::POINTER_MAX as u64)
                .read_to_end(&mut head);
            *cost += head.len() as u64;
            read.ok()?;
            return match picture::lfs_oid(&head) {
                Some(oid) if follow => self.lfs_side(oid, named, cost),
                Some(_) => None,
                None => picture::side_of(std::io::Cursor::new(&head), length, named).flatten(),
            };
        }
        // Small, because every seek drops the buffer and the refill is read again.
        let mut reader = std::io::BufReader::with_capacity(512, picture::Capped::new(file, 0));
        let mut side = None;
        for limit in picture::HEAD_LIMITS {
            *cost += reader.get_mut().restart(limit);
            if reader.rewind().is_err() {
                break;
            }
            let Some(read) = picture::side_of(&mut reader, length, named) else {
                break;
            };
            side = read;
            // A file within the limit was read whole, so a larger one cannot help.
            if side.is_some() || reader.get_ref().total < limit || length <= limit {
                break;
            }
        }
        *cost += reader.get_ref().total;
        side
    }

    /// How tall one change's diff is, without building any of it.
    ///
    /// # Errors
    ///
    /// Either side cannot be read, as [`Worktree::diff`].
    #[doc(hidden)]
    pub fn measure(&self, change: &FileChange) -> Result<hunk::FileSpan> {
        self.measure_counted(change, true, None, false, &mut 0)
            .map(|outline| outline.span)
    }

    /// [`Worktree::measure`] with how wide each row is and an image's picture,
    /// where a `gauge` asks for them, reporting the type probes it spent. With
    /// `aside`, an image's picture is left for [`Self::picture_of`]: its old side
    /// is read whole.
    pub(crate) fn measure_counted(
        &self,
        change: &FileChange,
        svg: bool,
        gauge: Option<Gauge>,
        aside: bool,
        probes: &mut u64,
    ) -> Result<hunk::Outline> {
        if !change.is_diffable() {
            return Ok(hunk::Outline::default());
        }
        self.lfs_missing.borrow_mut().clear();

        let diff = self.diff_attribute(change)?;
        let stamped = |mut picture: Picture| {
            self.stamp(change, &mut picture);
            picture
        };
        if let Some((picture, cost)) = self.drawn_vector(change, svg, diff) {
            let mut drawn = hunk::measure(&[], &[], Text::BINARY, None);
            drawn.span.bytes = cost;
            drawn.picture = gauge.map(|_| stamped(picture));
            return Ok(drawn);
        }
        if let Some(window) = self.early_binary(change, diff) {
            let mut binary = hunk::measure(&[], &[], Text::BINARY, None);
            binary.span.bytes = window.len() as u64;
            if gauge.is_some() {
                let sniffed = (!diff.unset()).then_some(window.as_slice());
                if aside {
                    let named = Format::named(&change.path);
                    binary.unsized_image =
                        sniffed.map_or(named.is_some(), |head| picture::may_be(head, named));
                } else {
                    binary.picture = self
                        .early_picture(change, sniffed, &mut binary.span.bytes)
                        .map(stamped);
                }
            }
            return Ok(binary);
        }
        let (before, after) = self.sides(change, probes)?;
        let mut outline = hunk::measure(&before, &after, diff, gauge);
        if outline.span.binary && gauge.is_some() {
            if aside {
                outline.unsized_image = true;
                return Ok(outline);
            }
            let cost = &mut outline.span.bytes;
            outline.picture = self
                .held_picture(change, &before, &after, cost)
                .map(stamped);
        }
        Ok(outline)
    }

    /// The picture a count of `change` left unread.
    pub(crate) fn picture_of(
        &self,
        change: &FileChange,
        svg: bool,
        gauge: Gauge,
    ) -> Option<Picture> {
        self.measure_counted(change, svg, Some(gauge), false, &mut 0)
            .ok()?
            .picture
    }

    /// The bytes read to learn a change is binary before reading all of it, or
    /// `None` when that takes the whole change: the attribute unsets `diff`, and
    /// nothing is read, or the working-tree side's first sniff window holds a NUL.
    fn early_binary(&self, change: &FileChange, diff: Text) -> Option<Vec<u8>> {
        use std::io::Read;
        if diff.unset() {
            return Some(Vec::new());
        }
        // The working-tree side is text by its attribute, so its bytes decide nothing.
        if diff.after.is_some() {
            return None;
        }
        // A symlink's bytes are its target, which `read_worktree` handles.
        if change.after != Some(Side::Worktree) || change.maybe_symlink {
            return None;
        }
        let file = std::fs::File::open(change.disk_path(&self.workdir)).ok()?;
        let mut window = Vec::with_capacity(hunk::BINARY_SNIFF_LEN);
        file.take(hunk::BINARY_SNIFF_LEN as u64)
            .read_to_end(&mut window)
            .ok()?;
        hunk::is_binary(&window).then_some(window)
    }

    /// What `.gitattributes` says about diffing each side of `change`, read at
    /// that side's own path as git reads it: as text, never as text, or nothing.
    /// See [`Filter::diff_attribute`].
    fn diff_attribute(&self, change: &FileChange) -> Result<Text> {
        let (diff, cleaned) = self.with_filter(|filter| filter.diff_attribute(&change.path))?;
        // A stored pointer against the content it stands for does not diff. Git
        // runs no clean filter on a symlink.
        let pointer = change.before.is_some() && change.after == Some(Side::Worktree);
        if cleaned && pointer && !change.maybe_symlink {
            return Ok(Text::BINARY);
        }
        let after = self.verdict(diff, &change.path);
        let before = match change.kind.source() {
            Some(source) => {
                let (from, _) = self.with_filter(|filter| filter.diff_attribute(source))?;
                self.verdict(from, source)
            }
            None => after,
        };
        Ok(Text { before, after })
    }

    /// What one path's `diff` attribute says about its side: as text, never as
    /// text, or nothing, which leaves it to the bytes.
    fn verdict(&self, diff: Option<git::filter::Diff>, path: &str) -> Option<bool> {
        use git::filter::Diff;
        match diff? {
            Diff::Unset => Some(false),
            Diff::Set => Some(true),
            // As ruled before drivers were read: a PDF's driver is no attribute,
            // and an SVG's asks for its text diff, not its pictures.
            Diff::Driver(_) if picture::pdf_path(path) => None,
            Diff::Driver(_) if picture::svg_named(path) => Some(true),
            Diff::Driver(name) => self.driver_text(&name),
        }
    }

    /// What git makes of a side under the diff driver `name`, or `None` for the bytes.
    fn driver_text(&self, name: &str) -> Option<bool> {
        let repo = self.repo();
        // `git diff` draws the converted text whatever `binary` says; this
        // diffs the raw bytes as text.
        if git::config_has(&repo, &format!("diff.{name}.textconv")) {
            return Some(true);
        }
        git::config_bool(&repo, &format!("diff.{name}.binary")).map(|binary| !binary)
    }

    /// Run `f` on the filter, building it on first use.
    fn with_filter<T>(&self, f: impl FnOnce(&mut Filter) -> Result<T>) -> Result<T> {
        let mut filter = self.filter.borrow_mut();
        let filter = match filter.as_mut() {
            Some(filter) => filter,
            None => filter.insert(Filter::new(&self.repo())?),
        };
        f(filter)
    }

    /// Both sides of one change's diff, in the bytes git would compare.
    fn sides(&self, change: &FileChange, probes: &mut u64) -> Result<(Vec<u8>, Vec<u8>)> {
        let before = match change.before {
            Some(id) => {
                let blob = self.blob(id, &change.path)?;
                // Already read: one that is no pointer spares later walks the
                // attribute. Only a walk prunes the record, so a worktree that
                // takes none, the worker's, keeps nothing.
                let walks = self.status_walks.get() > 0;
                if walks && self.lfs.get() && change.after == Some(Side::Worktree) {
                    let found = owned_pointer(&blob);
                    self.lfs_pointers.borrow_mut().insert(id, found);
                }
                blob
            }
            None => Vec::new(),
        };
        let after = match change.after {
            Some(Side::Worktree) => self.read_worktree(change, probes)?,
            Some(Side::Blob(id)) => self.blob(id, &change.path)?,
            // A removal, on either side. Nothing is read, which is the same
            // early answer this had before there was a second comparison.
            None => Vec::new(),
        };
        Ok((before, after))
    }

    /// Blob `id`'s bytes, or [`Error::MissingBlob`] naming `path`.
    fn blob(&self, id: gix::ObjectId, path: &str) -> Result<Vec<u8>> {
        let missing = || Error::MissingBlob {
            path: path.to_owned(),
        };
        git::blob_bytes(&self.repo(), id).ok_or_else(missing)
    }

    /// What the files under the git dir that shape the clean filter look like now.
    pub(crate) fn filter_prints(&self) -> [Option<Fingerprint>; 2] {
        let [config, attributes] = &self.filter_sources;
        // Followed, as gix follows a linked config when it reads it.
        [followed_print(config), followed_print(attributes)]
    }

    pub(crate) fn trusts_listings(&self) -> bool {
        git::config_bool(&self.repo(), "core.fsCache").unwrap_or(true)
    }

    /// Reload the repository's configuration when `now` differs from the config
    /// it last loaded. A reload that fails, as one mid-write does, is tried again
    /// on the next tick.
    pub(crate) fn follow_config(&self, now: Option<Fingerprint>) {
        if !config_moved(now, self.loaded_config.get()) {
            return;
        }
        // A borrow still held is a reader mid-call, and the next tick retries.
        let (Ok(mut repo), Ok(mut status)) =
            (self.live.try_borrow_mut(), self.status.try_borrow_mut())
        else {
            return;
        };
        // `reload` replaces the repository only once the open succeeds, and the
        // walk's copy only once its drivers are gone.
        if git::reload(&mut repo).is_ok() {
            // A copy that cannot be stripped keeps the last one, which has no
            // drivers either.
            if let Ok(bare) = git::without_drivers(&repo) {
                *status = bare;
            }
            self.lfs.set(lfs_configured(&repo));
            self.loaded_config.set(now);
            self.reloads.update(|v| v + 1);
            // The configuration says how a file is stored, `core.autocrlf` for one.
            self.hashes.take();
            self.invalidate_filter();
        }
    }

    /// Read the configuration and the attributes again if they moved, as a walk
    /// does, for a reader with no walk of its own.
    pub(crate) fn follow_sources(&self) {
        let [config, _] = self.filter_prints();
        self.follow_config(config);
        self.invalidate_filter();
    }

    fn known_size(&self, id: gix::ObjectId) -> Option<u64> {
        self.blob_sizes.borrow().get(&id).copied()
    }

    /// Read a blob's size from its header, and keep it.
    fn blob_size(&self, id: gix::ObjectId) -> Option<u64> {
        let size = git::object_size(&self.repo(), id)?;
        let mut sizes = self.blob_sizes.borrow_mut();
        if sizes.len() >= SIDES_KEPT {
            sizes.clear();
            self.size_clears.update(|v| v + 1);
        }
        sizes.insert(id, size);
        Some(size)
    }

    /// Whether diffing `change` reads more than `limit` bytes, both sides added.
    /// A binary the first bytes give away does not, whatever its size.
    pub(crate) fn reads_past(&self, change: &FileChange, limit: u64) -> bool {
        if !change.is_diffable() {
            return false;
        }
        let blob = |id| {
            self.known_size(id)
                .or_else(|| self.blob_size(id))
                .unwrap_or(0)
        };
        let before = change.before.map_or(0, blob);
        let after = match change.after {
            Some(Side::Blob(id)) => blob(id),
            Some(Side::Worktree) => std::fs::symlink_metadata(change.disk_path(&self.workdir))
                .map_or(0, |meta| meta.len()),
            None => 0,
        };
        if before.saturating_add(after) <= limit {
            return false;
        }
        let diff = self.diff_attribute(change).unwrap_or_default();
        self.early_binary(change, diff).is_none()
    }

    /// When the last walk's undecided LFS files can be decided, if any are.
    pub(crate) fn lfs_wait(&self) -> Option<std::time::SystemTime> {
        self.lfs_wait.get()
    }

    /// Hold the next walk to `until` at the latest.
    fn lfs_wait_until(&self, until: std::time::SystemTime) {
        let wait = self.lfs_wait.get().map_or(until, |at| at.min(until));
        self.lfs_wait.set(Some(wait));
    }

    /// How many stored blobs this worktree has read to learn whether they are
    /// LFS pointers.
    #[doc(hidden)]
    pub fn lfs_blob_reads(&self) -> u64 {
        self.lfs_blob_reads.get()
    }

    /// How many stored blobs had their size read to learn whether they could be.
    /// A test seam.
    #[doc(hidden)]
    pub fn lfs_size_reads(&self) -> u64 {
        self.lfs_size_reads.get()
    }

    /// How many times a path was asked whether LFS cleans it. A test seam.
    #[doc(hidden)]
    pub fn lfs_asks(&self) -> u64 {
        self.lfs_asks.get()
    }

    /// How many LFS verdicts this worktree holds.
    #[doc(hidden)]
    pub fn lfs_cached(&self) -> usize {
        self.lfs_verdicts.borrow().len()
    }

    /// How many LFS files this worktree has compared with their local object.
    #[doc(hidden)]
    pub fn lfs_compares(&self) -> u64 {
        self.lfs_compares.get()
    }

    /// How many index-against-worktree status walks this worktree has taken. A
    /// test seam.
    #[doc(hidden)]
    pub fn status_walks(&self) -> u64 {
        self.status_walks.get()
    }

    /// How many untracked files were read for their id. A test seam.
    #[doc(hidden)]
    #[must_use]
    pub fn files_hashed(&self) -> u64 {
        self.files_hashed.get()
    }

    /// How many untracked files' ids are kept. A test seam.
    #[doc(hidden)]
    #[must_use]
    pub fn hashes_kept(&self) -> usize {
        self.hashes.borrow().len()
    }

    /// How many times a walk's unlisted folders were searched for. A test seam.
    #[doc(hidden)]
    #[must_use]
    pub fn listing_searches(&self) -> u64 {
        self.listing_searches.get()
    }

    /// Stop the search for unlisted folders after `cap` folders. A test seam.
    #[doc(hidden)]
    pub fn cap_listing_search(&self, cap: usize) {
        self.listing_cap.set(cap);
    }

    pub(crate) fn reloads(&self) -> u64 {
        self.reloads.get()
    }

    /// Drop the cached clean filter, so the next read rebuilds it.
    pub(crate) fn invalidate_filter(&self) {
        *self.filter.borrow_mut() = None;
    }

    /// Read a working-tree file as git would store it.
    fn read_worktree(&self, change: &FileChange, probes: &mut u64) -> Result<Vec<u8>> {
        let rela_path = change.path.as_str();
        let full = change.disk_path(&self.workdir);

        // Counted, and that is what gives this branch a failing test.
        if change.maybe_symlink {
            *probes += 1;
            if let Ok(kind) = std::fs::symlink_metadata(&full).map(|meta| meta.file_type()) {
                if kind.is_symlink() {
                    return Self::link_target(&full, rela_path);
                }
                // A directory, a fifo, a socket or a device node: git tracks none
                // of them, so there are no bytes to compare. It has to stop the
                // read rather than tidy up after one, because opening a fifo with
                // no writer blocks until it has one, on the thread the pane draws
                // from. The error a directory returns could not be matched on
                // anyway, being `IsADirectory` on unix and `PermissionDenied` on
                // Windows, which is also what a file nobody may read returns.
                if !kind.is_file() {
                    return Ok(Vec::new());
                }
            }
        }

        let raw = match std::fs::read(&full) {
            Ok(data) => data,
            // The agent in the other pane can delete a file between the moment
            // status named it and the moment we read it. That is ordinary, not
            // a failure: report it as empty and let the next frame correct us.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => return Err(Error::read(rela_path, source)),
        };

        self.with_filter(|filter| filter.convert_to_git(rela_path, raw))
    }

    /// The bytes git stores for a symlink: its target path, and nothing else.
    fn link_target(full: &Path, rela_path: &str) -> Result<Vec<u8>> {
        let target = match std::fs::read_link(full) {
            Ok(target) => target,
            // A link can go the same way a file can, in the same window.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => return Err(Error::read(rela_path, source)),
        };

        Ok(git_separators(target.into_os_string().into_encoded_bytes()))
    }
}

/// A link target spelled the way git stores it, whatever this platform hands
/// back.
fn git_separators(mut bytes: Vec<u8>) -> Vec<u8> {
    if cfg!(windows) {
        for byte in &mut bytes {
            if *byte == b'\\' {
                *byte = b'/';
            }
        }
    }
    bytes
}

/// What a comparison holds: what a reader would see, and what the pattern took.
///
/// Both, from one walk, because a caller with only the first cannot tell an empty
/// comparison from one the reader hid every path in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counted {
    /// Changes this comparison would draw.
    pub shown: usize,
    /// Changes the pattern kept out of it.
    pub hidden: usize,
}

/// How many hex digits a commit row spells of an id.
///
/// Fixed rather than `gix`'s own `short_id`, which is however many digits
/// disambiguate the commit in *this* object database: the same commit would draw a
/// different width on a clone with more objects in it, and a column whose width
/// moves between machines is worse than one that is occasionally ambiguous.
pub const SHORT_ID: usize = 6;

/// One commit a row of the position list names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landmark {
    /// The commit itself, which is what a position measures from.
    pub id: gix::ObjectId,
    /// Its parents, the first one first. None past a shallow clone's end.
    pub parents: Vec<gix::ObjectId>,
    /// The abbreviation a row draws, [`SHORT_ID`] digits of the id.
    pub named: String,
    /// The commit message's first line.
    pub subject: String,
    /// Seconds since the epoch, spelled as an age by whoever draws it: how long
    /// ago this was depends on when the question is asked, and the engine has no
    /// business answering that twice.
    pub when: i64,
}

/// A page of history, and what the walk spent taking it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Page {
    /// The commits, newest first.
    pub commits: Vec<Landmark>,
    /// Whether there is history behind the last of them.
    pub more: bool,
    /// Commits the walk stepped over, counted at the walk and not in the loop over it.
    ///
    /// It is here so a gate can watch the walk stop. It equals `commits.len()` while the
    /// walk is lazy and becomes the whole history the moment anything drains the
    /// iterator first, which is the one way this starts costing what I4 forbids.
    #[doc(hidden)]
    pub visited: usize,
}

/// A first page from HEAD, from [`Worktree::head_page`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct HeadPage {
    /// The page.
    pub page: Page,
    /// Whether the walk started again from HEAD, so rows held from later pages
    /// belong to a walk that is gone.
    pub restarted: bool,
}

/// Iterator over one comparison's changes, less the ones the reader hid.
#[doc(hidden)]
pub struct Changes<'h> {
    inner: Inner,
    hide: Option<&'h Hidden>,
    hidden: usize,
}

/// How many times in a row a walk is taken while its worktree is emptied under
/// it. More than two only for one that is removed and made again meanwhile.
const EMPTIED_TAKES: u32 = 4;

/// `walk(true)`, or `walk(false)` and why when the first fails. A second failure
/// is the walk's error: the repository itself is broken. So is a worktree emptied
/// under the walk, which says nothing of its untracked files.
fn fall_back<T>(
    mut walk: impl FnMut(bool) -> Result<T>,
) -> (Result<T>, Option<std::sync::Arc<str>>) {
    match walk(true) {
        Ok(found) => (Ok(found), None),
        Err(failed) if git::emptied(&failed) => (Err(failed), None),
        Err(failed) => match walk(false) {
            Ok(found) => (Ok(found), Some(failed.to_string().into())),
            Err(again) => (Err(again), None),
        },
    }
}

/// Folders as they are shown.
fn shown_names(folders: &[BString]) -> Vec<String> {
    folders
        .iter()
        .map(|f| f.to_str_lossy().into_owned())
        .collect()
}

/// What a walk leaves out: folders it cannot enter, as the pathspec takes them
/// and as they are shown, and folders whose attributes file cannot be read.
#[derive(Default)]
struct LeftOut {
    folders: Vec<BString>,
    names: Vec<String>,
    attributes_folders: Vec<BString>,
}

impl LeftOut {
    fn new(folders: Vec<BString>, attributes_folders: Vec<BString>) -> Self {
        Self {
            names: shown_names(&folders),
            folders,
            attributes_folders,
        }
    }

    fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.attributes_folders.is_empty()
    }

    /// Every folder the walk leaves out.
    fn all(&self) -> impl Iterator<Item = &BString> {
        self.folders.iter().chain(&self.attributes_folders)
    }

    /// The names: the folders left out and the folders the walk could not list.
    fn name_unlisted(&mut self, unlisted: Vec<String>) {
        let mut names: Vec<String> = shown_names(&self.folders)
            .into_iter()
            .chain(unlisted)
            .collect();
        names.sort_unstable();
        names.dedup();
        self.names = names;
    }
}

/// Folders a walk could not list: gix's count when last searched, and those
/// the search named.
#[derive(Debug, Default)]
struct Unlisted {
    count: u32,
    folders: Vec<String>,
    /// The count past those named here and the folders left out.
    more: usize,
}

/// Folders [`Worktree::unlistable`] reads before it stops: about what one walk
/// of a large tree reads.
const LISTING_SEARCH: usize = 100_000;

/// Folders the index names past which [`Worktree::unenterable`] and the rule
/// file search stop looking.
const UNENTERABLE_SEARCH: usize = 100_000;

/// Each folder the index names, sorted as bytes so a folder comes before every
/// folder inside it, with the folder's own child on the way to an entry.
/// `None` past [`UNENTERABLE_SEARCH`] folders.
fn index_folders(
    index: &gix::index::State,
) -> Option<std::collections::BTreeMap<&gix::bstr::BStr, &gix::bstr::BStr>> {
    let mut folders = std::collections::BTreeMap::new();
    for entry in index.entries() {
        let path = entry.path(index);
        for at in path.find_iter(b"/") {
            let child = path[at + 1..]
                .find_byte(b'/')
                .map_or(path.len(), |n| at + 1 + n);
            folders
                .entry(path[..at].as_bstr())
                .or_insert(path[..child].as_bstr());
            if folders.len() > UNENTERABLE_SEARCH {
                return None;
            }
        }
    }
    Some(folders)
}

/// What [`Worktree::each_folder`] meets.
enum Met<'a> {
    /// A folder it listed.
    Listed(&'a gix::bstr::BStr),
    /// A folder it could not list.
    Refused(&'a gix::bstr::BStr),
    /// A folder of the skip list that cannot be listed.
    Skipped,
}

/// What an ignore or attributes file the pane cannot read costs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuleCost {
    /// This folder is left out of the list.
    Folder(String),
    /// Untracked files are not listed.
    Untracked,
    /// Nothing is left out for it: the walk fails if it needs the file.
    Denied,
}

/// An ignore or attributes file the pane cannot read, as git names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnreadableRule {
    /// Relative to the worktree, or the path as configured outside it.
    pub name: String,
    /// What the pane leaves out because of it.
    pub cost: RuleCost,
}

/// The ignore and attribute files a failed walk could not read.
#[derive(Clone, Default)]
struct RuleFiles {
    files: Vec<RuleFile>,
    /// The search stopped at its cap, so a file may be left unnamed.
    capped: bool,
}

#[derive(Clone)]
struct RuleFile {
    shown: UnreadableRule,
    /// As opened, since a shown name may have lost bytes that are not UTF-8.
    path: PathBuf,
    kind: RuleKind,
}

#[derive(Clone)]
enum RuleKind {
    /// A `.gitignore` in the worktree, which costs untracked files.
    Ignore,
    /// A `.gitattributes` in this worktree folder, which can be left out.
    Attributes(BString),
    /// At the top or outside the worktree: the walk fails.
    Whole,
}

impl RuleFile {
    fn new(path: PathBuf, name: String, kind: RuleKind) -> Self {
        let cost = RuleCost::Denied;
        Self {
            shown: UnreadableRule { name, cost },
            path,
            kind,
        }
    }

    /// What the walk just taken cost the pane for this file.
    fn cost(&self, walked: &WalkOutcome<'_>) -> RuleCost {
        match &self.kind {
            RuleKind::Attributes(folder) if walked.listed && walked.left_out.contains(folder) => {
                RuleCost::Folder(folder.to_str_lossy().into_owned())
            }
            RuleKind::Ignore if walked.untracked_lost => RuleCost::Untracked,
            _ => RuleCost::Denied,
        }
    }
}

/// What a whole walk did, for the rule files the last search named.
struct WalkOutcome<'a> {
    listed: bool,
    /// The walk searched for rule files.
    searched: bool,
    left_out: &'a [BString],
    untracked_lost: bool,
}

impl RuleFiles {
    /// Whether this answer still holds: every named file is still refused, or
    /// a search stopped at its cap named none.
    fn holds(&self) -> bool {
        if self.files.is_empty() {
            return self.capped;
        }
        self.files.iter().all(|file| denied_open(&file.path))
    }

    /// Each named file's cost after `walked`. A file that opens now costs
    /// nothing; a walk that failed without searching says nothing new.
    fn settle(&mut self, walked: &WalkOutcome<'_>) {
        self.files.retain(|file| denied_open(&file.path));
        if !walked.listed && !walked.searched {
            return;
        }
        for file in &mut self.files {
            file.shown.cost = file.cost(walked);
        }
    }
}

/// Whether opening `path` is refused by its own permissions: it can be
/// seen, which a file inside a folder that cannot be entered cannot.
fn denied_open(path: &std::path::Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
        && std::fs::File::open(path)
            .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
}

/// Whether `failed` came of the system refusing access to a path.
fn denied(failed: &Error) -> bool {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(failed);
    while let Some(error) = cause {
        // gix's own error keeps its io error out of `source`.
        let io = error
            .downcast_ref::<std::io::Error>()
            .or_else(|| git::io_error_in(error));
        if io.is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied) {
            return true;
        }
        cause = error.source();
    }
    false
}

/// Which comparison is being walked.
#[allow(
    clippy::large_enum_variant,
    reason = "the streaming arm is `gix`'s own iterator and is 1.5KB; boxing it \
              would put an allocation and a pointer chase on the walk I4 measures, \
              to shrink a value that exists once per frame"
)]
enum Inner {
    /// The working tree against the index, streamed off the walk's thread.
    Streamed(git::Walking),
    /// A walk that had to be drained before it could be handed on, which is any
    /// comparison against a tree: `Origin` says which one, and a `since` run is
    /// collected the same way while being unstaged.
    Collected(std::vec::IntoIter<FileChange>),
}

impl<'h> Changes<'h> {
    fn over(inner: Inner, hide: Option<&'h Hidden>) -> Self {
        Self {
            inner,
            hide,
            hidden: 0,
        }
    }

    /// How many changes this walk kept from its caller, once it has been drained.
    ///
    /// Counted here because nothing downstream can recover it: a hidden path is
    /// not a file the caller has and declines to draw, it is one the caller never
    /// receives, and the header owes the reader that number.
    #[must_use]
    pub fn hidden(&self) -> usize {
        self.hidden
    }
}

/// A path as the pane shows it, and its bytes when that cannot spell them.
fn names(raw: &gix::bstr::BStr) -> (String, Option<PathKey>) {
    match raw.to_str_lossy() {
        std::borrow::Cow::Borrowed(path) => (path.to_owned(), None),
        std::borrow::Cow::Owned(path) => (path, Some(Box::<[u8]>::from(raw.as_ref()))),
    }
}

/// Whether this item's working-tree side may be a symlink.
fn maybe_symlink(item: &Item, summary: &Summary) -> bool {
    // An intent-to-add entry's mode describes nothing, and trusting it was a live
    // instance of exactly the defect this whole field guards against.
    if matches!(summary, Summary::IntentToAdd) {
        return true;
    }

    // A regular file, executable or not, is the only positive answer taken from
    // an index entry. `SYMLINK` is obviously true.
    let not_a_plain_file =
        |mode: gix::index::entry::Mode| !matches!(mode, gix::index::entry::Mode::FILE);
    let disk_is_not_a_file =
        |kind: Option<gix::dir::entry::Kind>| !matches!(kind, Some(gix::dir::entry::Kind::File));

    match item {
        Item::Modification { entry, .. } => not_a_plain_file(entry.mode),
        Item::DirectoryContents { entry, .. } => disk_is_not_a_file(entry.disk_kind),
        // The walk tracks no renames.
        Item::Rewrite { .. } => true,
    }
}

/// `changes` with each `(removal, addition)` of `pairs` as one rename, listed
/// under its new path.
fn renamed(mut changes: Vec<FileChange>, pairs: &[(usize, usize)]) -> Vec<FileChange> {
    let mut paired = std::collections::HashSet::new();
    for &(from, to) in pairs {
        paired.insert(from);
        let source = changes[from].path.clone();
        let source_raw = changes[from].raw.clone();
        let before = changes[from].before;
        let target = &mut changes[to];
        target.kind = ChangeKind::Renamed { from: source };
        target.raw_from = source_raw;
        target.before = before;
    }
    changes
        .into_iter()
        .enumerate()
        .filter(|(at, _)| !paired.contains(at))
        .map(|(_, change)| change)
        .collect()
}

fn plain_file(mode: gix::index::entry::Mode) -> bool {
    matches!(
        mode,
        gix::index::entry::Mode::FILE | gix::index::entry::Mode::FILE_EXECUTABLE
    )
}

/// Whether this item's side is a regular file: the index's for a removal, the
/// disk's for anything found there.
fn regular(item: &Item, summary: &Summary) -> bool {
    let on_disk =
        |kind: Option<gix::dir::entry::Kind>| matches!(kind, Some(gix::dir::entry::Kind::File));
    match item {
        // Its mode says nothing; sizing reads the disk instead.
        _ if matches!(summary, Summary::IntentToAdd) => true,
        Item::Modification { entry, .. } => plain_file(entry.mode),
        Item::DirectoryContents { entry, .. } => on_disk(entry.disk_kind),
        Item::Rewrite { .. } => false,
    }
}

/// The right-hand side an index-worktree change of this kind has.
pub(crate) fn reads_side(kind: &ChangeKind) -> Option<Side> {
    match kind {
        ChangeKind::Conflict | ChangeKind::TypeChange | ChangeKind::Removed => None,
        _ => Some(Side::Worktree),
    }
}

/// What a path did between the base tree and the working tree, given what it did
/// on each side of the index, or `None` where it did nothing.
///
/// The working tree's own kind decides first where it is one of the two that read
/// no bytes from it, and only then do the endpoints: composing a conflict or a
/// type change into anything diffable leaves a row with no right-hand side.
///
/// Otherwise the endpoints decide it and the middle does not: a file the branch added and
/// the working tree then deleted was never in the base and is not on disk, so
/// nothing happened to it and it is not a row. `git diff <base>` says the same,
/// and a row reading `removed` would claim the reader deleted something the
/// branch point never had.
///
/// A rename survives where the other side did not delete the path. The name it
/// moved from is a fact about the base, so it outranks a plain modification the
/// worktree made on top of it.
fn compose(from_base: &ChangeKind, in_worktree: &ChangeKind) -> Option<ChangeKind> {
    // A conflict and a type change are why a row reads no working-tree bytes
    // ([`reads_side`]), and they describe the end the reader is looking at. Composing
    // one into `Modified` leaves a diffable row with nothing on its right, which
    // draws the whole of the base content as deleted.
    if matches!(in_worktree, ChangeKind::Conflict | ChangeKind::TypeChange) {
        return Some(in_worktree.clone());
    }
    let absent_from_base = matches!(from_base, ChangeKind::Added | ChangeKind::IntentToAdd);
    let gone_from_worktree = matches!(in_worktree, ChangeKind::Removed);
    match (absent_from_base, gone_from_worktree) {
        (true, true) => None,
        (true, false) => Some(ChangeKind::Added),
        (false, true) => Some(ChangeKind::Removed),
        (false, false) => Some(match from_base {
            moved @ (ChangeKind::Renamed { .. } | ChangeKind::Copied { .. }) => moved.clone(),
            _ => ChangeKind::Modified,
        }),
    }
}

/// Whether either side of a tree-index change is a gitlink.
fn touches_gitlink(change: &gix::diff::index::ChangeRef<'_, '_>) -> bool {
    use gix::diff::index::ChangeRef;
    let commit = |mode: &gix::index::entry::Mode| *mode == gix::index::entry::Mode::COMMIT;
    match change {
        ChangeRef::Addition { entry_mode, .. } | ChangeRef::Deletion { entry_mode, .. } => {
            commit(entry_mode)
        }
        ChangeRef::Modification {
            previous_entry_mode,
            entry_mode,
            ..
        } => commit(previous_entry_mode) || commit(entry_mode),
        ChangeRef::Rewrite {
            source_entry_mode,
            entry_mode,
            ..
        } => commit(source_entry_mode) || commit(entry_mode),
    }
}

/// Whether either side of a tree-to-tree change is something this pane can draw.
///
/// A tree diff reports the **directories** whose contents moved as changes in
/// their own right, and `git show --name-status` prints none of them. A gitlink
/// is a commit rather than content, and the index walk drops those already. One
/// predicate answers both, on every side each kind of change has.
fn drawable(change: &gix::diff::tree_with_rewrites::Change) -> bool {
    use gix::diff::tree_with_rewrites::Change;
    let content = git::is_content;
    match change {
        Change::Addition { entry_mode, .. } | Change::Deletion { entry_mode, .. } => {
            content(entry_mode)
        }
        Change::Modification {
            previous_entry_mode,
            entry_mode,
            ..
        } => content(previous_entry_mode) && content(entry_mode),
        Change::Rewrite {
            source_entry_mode,
            entry_mode,
            ..
        } => content(source_entry_mode) && content(entry_mode),
    }
}

/// One tree-to-tree change, as this crate spells changes.
///
/// [`staged_change`]'s shape over a different walk. `Origin::Unstaged` for the
/// reason `since` gives it: the gutter column names which of the two live
/// comparisons found a change, neither found this one, and a run drawn as the
/// pane's own is what a reader standing at a commit asked for.
fn committed_change(change: &gix::diff::tree_with_rewrites::Change) -> Option<FileChange> {
    use gix::diff::tree_with_rewrites::Change;

    if !drawable(change) {
        return None;
    }

    let mut raw_from = None;
    let (kind, before, after) = match change {
        Change::Addition { id, .. } => (ChangeKind::Added, None, Some(Side::Blob(*id))),
        Change::Deletion { id, .. } => (ChangeKind::Removed, Some(*id), None),
        Change::Modification {
            previous_id, id, ..
        } => (
            ChangeKind::Modified,
            Some(*previous_id),
            Some(Side::Blob(*id)),
        ),
        // The *destination* names the change, as it does for both other walks: the
        // row a reader sees is the path the content is at now, and `from` is what
        // it says about where it came from.
        Change::Rewrite {
            source_location,
            source_id,
            id,
            copy,
            ..
        } => {
            let from;
            (from, raw_from) = names(source_location.as_ref());
            let kind = if *copy {
                ChangeKind::Copied { from }
            } else {
                ChangeKind::Renamed { from }
            };
            (kind, Some(*source_id), Some(Side::Blob(*id)))
        }
    };

    let (path, raw) = names(change.location());
    Some(FileChange {
        path,
        kind,
        origin: Origin::Unstaged,
        before,
        after,
        // Both sides are blobs the object database holds, so nothing here reads a
        // link off disk and the answer cannot reach anything.
        maybe_symlink: false,
        regular: change.entry_mode().is_blob(),
        mode_changed: false,
        walked: None,
        raw,
        raw_from,
    })
}

/// One tree-index change, as this crate spells changes.
fn staged_change(change: &gix::diff::index::ChangeRef<'_, '_>) -> Option<FileChange> {
    use gix::diff::index::ChangeRef;

    // A gitlink is dropped, on either side.
    if touches_gitlink(change) {
        return None;
    }

    let mut raw_from = None;
    let (kind, before, after, mode) = match change {
        ChangeRef::Addition { id, entry_mode, .. } => (
            ChangeKind::Added,
            None,
            Some(Side::Blob(id.as_ref().to_owned())),
            *entry_mode,
        ),
        ChangeRef::Deletion { id, entry_mode, .. } => (
            ChangeKind::Removed,
            Some(id.as_ref().to_owned()),
            None,
            *entry_mode,
        ),
        ChangeRef::Modification {
            previous_id,
            id,
            entry_mode,
            ..
        } => (
            ChangeKind::Modified,
            Some(previous_id.as_ref().to_owned()),
            Some(Side::Blob(id.as_ref().to_owned())),
            *entry_mode,
        ),
        // The *destination* names the change, exactly as it does for an
        // index-worktree rewrite: the row a reader sees is the path the content
        // is at now, and `from` is what it says about where it came from.
        ChangeRef::Rewrite {
            source_location,
            source_id,
            id,
            copy,
            entry_mode,
            ..
        } => {
            let from;
            (from, raw_from) = names(source_location.as_ref());
            let kind = if *copy {
                ChangeKind::Copied { from }
            } else {
                ChangeKind::Renamed { from }
            };
            (
                kind,
                Some(source_id.as_ref().to_owned()),
                Some(Side::Blob(id.as_ref().to_owned())),
                *entry_mode,
            )
        }
    };

    let (path, raw) = names(change.location());
    Some(FileChange {
        path,
        kind,
        origin: Origin::Staged,
        before,
        after,
        // Conservative, and it costs nothing here.
        maybe_symlink: true,
        regular: plain_file(mode),
        mode_changed: false,
        walked: None,
        raw,
        raw_from,
    })
}

impl Iterator for Changes<'_> {
    type Item = Result<FileChange>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let change = self.inner.next()?;
            // A failure describes the whole comparison rather than one path, so
            // there is no path to hold a pattern against and nothing to hide.
            let Ok(change) = change else {
                return Some(change);
            };
            match self.hide {
                Some(hide) if hide.is_hidden(&change.path) => self.hidden += 1,
                _ => return Some(Ok(change)),
            }
        }
    }
}

impl Iterator for Inner {
    type Item = Result<FileChange>;

    fn next(&mut self) -> Option<Self::Item> {
        let inner = match self {
            Self::Streamed(iter) => iter,
            Self::Collected(iter) => return iter.next().map(Ok),
        };
        loop {
            let (item, walked) = match inner.next()? {
                Ok(found) => found,
                Err(e) => return Some(Err(e)),
            };

            // `None` means the entry carries no user-visible change: either an
            // index stat refresh, or a dirwalk entry that is tracked and clean.
            let Some(summary) = item.summary() else {
                continue;
            };

            let (path, raw) = names(item.rela_path());

            let (kind, index_blob) = match (&summary, &item) {
                (Summary::Added, _) => (ChangeKind::Added, None),
                (Summary::Removed, Item::Modification { entry, .. }) => {
                    (ChangeKind::Removed, Some(entry.id))
                }
                (Summary::Modified, Item::Modification { entry, .. }) => {
                    (ChangeKind::Modified, Some(entry.id))
                }
                (Summary::TypeChange, Item::Modification { entry, .. }) => {
                    (ChangeKind::TypeChange, Some(entry.id))
                }
                (Summary::IntentToAdd, _) => (ChangeKind::IntentToAdd, None),
                (Summary::Conflict, Item::Modification { entry, .. }) => {
                    (ChangeKind::Conflict, Some(entry.id))
                }
                // gix pairs each summary with a specific item shape; anything
                // else is a version skew we would rather drop than mislabel.
                _ => continue,
            };

            let after = reads_side(&kind);
            return Some(Ok(FileChange {
                path,
                kind,
                origin: Origin::Unstaged,
                before: index_blob,
                // The working tree, unless there is nothing there to read.
                after,
                walked,
                raw,
                raw_from: None,
                maybe_symlink: maybe_symlink(&item, &summary),
                regular: regular(&item, &summary),
                mode_changed: matches!(
                    &item,
                    Item::Modification {
                        status: gix::status::plumbing::index_as_worktree::EntryStatus::Change(
                            gix::status::plumbing::index_as_worktree::Change::Modification {
                                executable_bit_changed: true,
                                ..
                            }
                        ),
                        ..
                    }
                ),
            }));
        }
    }
}

/// Distinct extensions [`indexed_extensions`] will track, at most.
#[doc(hidden)]
pub const INDEXED_EXTENSIONS: usize = 1024;

/// Bytes of a path [`indexed_extensions`] will retain, at most.
const INDEXED_PATH: usize = 4096;

/// Bytes of an extension [`indexed_extensions`] will consider, at most.
#[doc(hidden)]
pub const INDEXED_EXTENSION: usize = 32;

/// One extension the index carries, with how many entries have it and a bounded
/// sample of their paths.
#[derive(Debug, Clone, PartialEq, Eq)]
#[doc(hidden)]
pub struct Indexed {
    /// Lowercased, because a repository holding both `.MD` and `.md` is one
    /// language rather than two.
    pub extension: String,
    /// Index entries carrying it, counted in full.
    pub files: usize,
    /// Working-tree paths that have it, at most `per_extension` of them.
    pub paths: Vec<String>,
}

/// Every extension the index carries, commonest first.
#[doc(hidden)]
pub fn indexed_extensions(root: &Path, per_extension: usize) -> Vec<Indexed> {
    if per_extension == 0 {
        return Vec::new();
    }
    let Ok(repo) = git::discover(root) else {
        return Vec::new();
    };
    let Ok(index) = git::index(&repo) else {
        return Vec::new();
    };

    let mut counts: std::collections::HashMap<String, (usize, Vec<String>)> =
        std::collections::HashMap::new();
    for entry in index.entries() {
        let path = entry.path(&index);
        let Ok(path) = path.to_str() else {
            continue;
        };
        let Some(extension) = Path::new(path).extension().and_then(|e| e.to_str()) else {
            continue;
        };
        // Length first, because it is the cheaper of the two rejections and the
        // one that bounds a single entry. No grammar in the dump registers an
        // extension anywhere near this long.
        if extension.len() > INDEXED_EXTENSION {
            continue;
        }
        let extension = extension.to_ascii_lowercase();
        // A known extension is always counted, however full the tally is: the
        // cap bounds how many distinct ones are *tracked*, and dropping later
        // entries of one already being tracked would make its count wrong, which
        // is the one thing the caller cannot recover from.
        if counts.len() >= INDEXED_EXTENSIONS && !counts.contains_key(&extension) {
            continue;
        }
        let slot = counts
            .entry(extension)
            .or_insert_with(|| (0, Vec::with_capacity(per_extension)));
        // Counted whatever its length, because the count is what the merge ranks on and
        // a path too long to open is still a file of that language.
        slot.0 += 1;
        if slot.1.len() < per_extension && path.len() <= INDEXED_PATH {
            slot.1.push(path.to_owned());
        }
    }

    let mut ranked: Vec<Indexed> = counts
        .into_iter()
        .map(|(extension, (files, paths))| Indexed {
            extension,
            files,
            paths,
        })
        .collect();
    ranked.sort_by(|left, right| {
        right
            .files
            .cmp(&left.files)
            .then_with(|| left.extension.cmp(&right.extension))
    });
    ranked
}

#[cfg(test)]
mod tests {
    use super::RuleFiles;
    #[cfg(unix)]
    use super::{RuleCost, RuleFile, RuleKind, WalkOutcome};
    #[cfg(unix)]
    use std::path::PathBuf;

    #[cfg(unix)]
    fn rule_file(path: PathBuf, kind: RuleKind, cost: RuleCost) -> RuleFile {
        let mut file = RuleFile::new(path, "sub/.gitattributes".to_owned(), kind);
        file.shown.cost = cost;
        file
    }

    /// A folder for one test, and its rule file, refused unless `readable`.
    #[cfg(unix)]
    struct RuleDir(PathBuf);

    #[cfg(unix)]
    impl RuleDir {
        fn new(name: &str, readable: bool) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos());
            let dir = std::env::temp_dir().join(format!("vigia-{name}-{stamp}"));
            std::fs::create_dir_all(&dir).expect("mkdir");
            let file = dir.join(".gitattributes");
            std::fs::write(&file, "*.txt text\n").expect("write");
            if !readable {
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000))
                    .expect("chmod");
            }
            Self(dir)
        }

        fn file(&self) -> PathBuf {
            self.0.join(".gitattributes")
        }

        /// Whether the file is refused, which it is not for root.
        fn refused(&self) -> bool {
            std::fs::read(self.file()).is_err()
        }
    }

    #[cfg(unix)]
    impl Drop for RuleDir {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(self.file(), std::fs::Permissions::from_mode(0o644));
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A walk that failed for another reason, with no search, keeps each
    /// file's cost.
    #[cfg(unix)]
    #[test]
    fn unsearched_failure_keeps_cost() {
        let dir = RuleDir::new("keeps-cost", false);
        if !dir.refused() {
            return;
        }
        let left_out = RuleCost::Folder("sub".to_owned());
        let kind = RuleKind::Attributes("sub".into());
        let mut kept = RuleFiles {
            files: vec![rule_file(dir.file(), kind, left_out.clone())],
            capped: false,
        };
        kept.settle(&WalkOutcome {
            listed: false,
            searched: false,
            left_out: &[],
            untracked_lost: false,
        });
        assert_eq!(
            kept.files[0].shown.cost, left_out,
            "a passing failure changed the cost"
        );
    }

    /// An answer whose every file opened again does not hold, so the next
    /// refusal searches; one capped with nothing named does.
    #[test]
    fn emptied_answer_spent() {
        let empty = |capped| RuleFiles {
            files: Vec::new(),
            capped,
        };
        assert!(
            !empty(false).holds(),
            "an emptied answer blocks the next search"
        );
        assert!(
            empty(true).holds(),
            "a capped search runs again on every walk"
        );
    }

    /// A file that opens now is no longer named.
    #[cfg(unix)]
    #[test]
    fn readable_file_dropped() {
        let dir = RuleDir::new("readable-dropped", true);
        let mut kept = RuleFiles {
            files: vec![rule_file(dir.file(), RuleKind::Ignore, RuleCost::Untracked)],
            capped: false,
        };
        kept.settle(&WalkOutcome {
            listed: true,
            searched: false,
            left_out: &[],
            untracked_lost: true,
        });
        assert!(kept.files.is_empty(), "a readable file is still blamed");
    }

    /// An attributes file whose folder was not left out, in a walk that
    /// listed, claims no folder.
    #[cfg(unix)]
    #[test]
    fn unneeded_attributes_denied() {
        let dir = RuleDir::new("unneeded", false);
        if !dir.refused() {
            return;
        }
        let kind = RuleKind::Attributes("sub".into());
        let mut kept = RuleFiles {
            files: vec![rule_file(
                dir.file(),
                kind,
                RuleCost::Folder("sub".to_owned()),
            )],
            capped: false,
        };
        kept.settle(&WalkOutcome {
            listed: true,
            searched: false,
            left_out: &[],
            untracked_lost: true,
        });
        assert_eq!(
            kept.files[0].shown.cost,
            RuleCost::Denied,
            "a folder not left out is claimed"
        );
    }

    fn failing(why: &str) -> crate::Error {
        crate::Error::Status(why.into())
    }

    /// gix wraps some io errors in its own error type, whose chain hides them
    /// from `source`.
    #[test]
    fn denied_through_gix() {
        use gix::error::ErrorExt;
        let io = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let wrapped = crate::Error::Status(Box::new(io.raise()));
        assert!(super::denied(&wrapped), "a denial gix wrapped is not seen");
        let other = std::io::Error::from(std::io::ErrorKind::NotFound);
        assert!(!super::denied(&crate::Error::Status(Box::new(
            other.raise()
        ))));
    }

    #[test]
    fn fall_back_clean() {
        let mut asked = Vec::new();
        let (found, lost) = super::fall_back(|untracked| {
            asked.push(untracked);
            Ok(1)
        });
        assert_eq!((found.ok(), lost, asked), (Some(1), None, vec![true]));
    }

    #[test]
    fn fall_back_untracked() {
        let mut asked = Vec::new();
        let (found, lost) = super::fall_back(|untracked| {
            asked.push(untracked);
            if untracked {
                Err(failing("bad name"))
            } else {
                Ok(1)
            }
        });
        assert_eq!(
            found.ok(),
            Some(1),
            "the walk without untracked files is not taken"
        );
        assert_eq!(asked, [true, false]);
        assert!(
            lost.is_some_and(|why| why.contains("bad name")),
            "the reason is lost"
        );
    }

    #[test]
    fn fall_back_emptied() {
        let mut asked = Vec::new();
        let (found, lost) = super::fall_back::<u8>(|untracked| {
            asked.push(untracked);
            Err(crate::Error::Status(Box::new(super::git::Emptied)))
        });
        assert!(found.is_err(), "a list without untracked files is drawn");
        assert_eq!(lost, None, "the next walk leaves untracked files out");
        assert_eq!(asked, [true]);
    }

    #[test]
    fn fall_back_broken() {
        let (found, lost) = super::fall_back::<u8>(|untracked| {
            Err(failing(if untracked { "first" } else { "second" }))
        });
        assert!(
            found.is_err_and(|e| e.to_string().contains("second")),
            "a repository that fails both walks is papered over"
        );
        assert_eq!(lost, None);
    }

    use super::{COMPARE_CHUNK, Swapped, Walked, git_separators, same_readers};

    #[test]
    fn count_unwinds_back() {
        // A panic in a count puts the frame's walk state back.
        let frame = Walked::new(7, false);
        frame.sides_left.set(true);
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _count = Swapped::new(&frame, Walked::new(3, true));
            assert_eq!(frame.pair_budget.get(), 3, "the count's state is live");
            panic!("a count that fails");
        }));
        assert!(caught.is_err());
        assert_eq!(frame.pair_budget.get(), 7, "the frame's budget");
        assert!(frame.sides_left.get(), "the frame's sides left");
        assert!(!frame.counting.get(), "the frame left counting");
    }

    /// A reader of `len` zero bytes, with a byte flipped at `flip`, that
    /// counts what it hands out and refuses a read past one chunk.
    struct Counted {
        len: u64,
        flip: Option<u64>,
        at: u64,
        read: std::rc::Rc<std::cell::Cell<u64>>,
    }

    impl std::io::Read for Counted {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            assert!(out.len() <= COMPARE_CHUNK, "a read of {} bytes", out.len());
            let n = out
                .len()
                .min(usize::try_from(self.len - self.at).unwrap_or(usize::MAX));
            for (i, byte) in out[..n].iter_mut().enumerate() {
                *byte = u8::from(self.flip == Some(self.at + i as u64));
            }
            self.at += n as u64;
            self.read.set(self.read.get() + n as u64);
            Ok(n)
        }
    }

    /// Two sides of a 2 GiB compare that differ in the first chunk: no read is
    /// larger than a chunk, and nothing past it is read.
    #[test]
    fn compare_bounded() {
        let len = 2 * 1024 * 1024 * 1024;
        let read = std::rc::Rc::new(std::cell::Cell::new(0));
        let side = |flip| Counted {
            len,
            flip,
            at: 0,
            read: read.clone(),
        };
        assert_eq!(same_readers(side(None), side(Some(10)), len), Some(false));
        assert_eq!(
            read.get(),
            2 * COMPARE_CHUNK as u64,
            "read past the first difference"
        );
        read.set(0);
        let small = 3 * COMPARE_CHUNK as u64 + 5;
        let side = |flip| Counted {
            len: small,
            flip,
            at: 0,
            read: read.clone(),
        };
        assert_eq!(same_readers(side(None), side(None), small), Some(true));
        assert_eq!(read.get(), 2 * small);
    }

    /// The separator rule, on every platform rather than on one.
    #[test]
    fn a_link_target_is_spelled_the_way_git_stores_it() {
        let converted = git_separators(br"dir\other.txt".to_vec());
        if cfg!(windows) {
            assert_eq!(
                converted, b"dir/other.txt",
                "a reparse point's separators reached the diff unconverted, so a \
                 nested link reads as changed here and unchanged everywhere else"
            );
        } else {
            assert_eq!(
                converted, br"dir\other.txt",
                "a backslash is a legal character in a Unix filename, and \
                 converting it corrupts a target that is perfectly valid"
            );
        }
    }

    /// Nothing to convert is left exactly alone, on both platforms.
    #[test]
    fn a_target_with_no_separator_to_fix_is_unchanged() {
        assert_eq!(git_separators(b"dir/other.txt".to_vec()), b"dir/other.txt");
        assert_eq!(git_separators(Vec::new()), b"");
    }

    /// A target that is not UTF-8 loses its separator and nothing else.
    #[test]
    fn a_target_that_is_not_utf8_keeps_every_byte_but_the_separator() {
        let raw = vec![0xff, b'd', 0x5C, 0x80, b'x'];
        let converted = git_separators(raw.clone());
        if cfg!(windows) {
            assert_eq!(
                converted,
                vec![0xff, b'd', b'/', 0x80, b'x'],
                "either the separator did not move, or something moved with it"
            );
        } else {
            assert_eq!(converted, raw);
        }
    }
}

#[cfg(test)]
mod record {
    use super::{DatedScore, Worktree};

    fn git(dir: &std::path::Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("run git");
        assert!(out.status.success(), "git {args:?}");
    }

    /// A new empty repository.
    fn repository(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "vigia-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos())
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        git(&dir, &["init", "-q"]);
        dir
    }

    /// A walk that lists no untracked files keeps the ids of those it lost, and
    /// the next whole walk checks each file against its id again.
    #[test]
    fn hashes_outlive_lost_walk() {
        let dir = repository("lost-walk");
        std::fs::write(dir.join("gone.txt"), "gone\n").expect("write");
        git(&dir, &["add", "gone.txt"]);
        std::fs::remove_file(dir.join("gone.txt")).expect("remove");
        for name in ["still.txt", "edited.txt"] {
            std::fs::write(dir.join(name), "one\n").expect("write");
        }
        std::thread::sleep(crate::frame::SETTLE_MARGIN + std::time::Duration::from_millis(200));
        let worktree = Worktree::discover(&dir).expect("discover");
        let walk = || worktree.changes().expect("walk").count();
        let whole = walk();
        assert_eq!((worktree.files_hashed(), worktree.hashes_kept()), (2, 2));

        *worktree.untracked_lost.borrow_mut() = Some("a name gix cannot read".into());
        assert_eq!(walk(), whole - 2, "the walk listed the untracked files");
        assert_eq!(
            worktree.hashes_kept(),
            2,
            "files still there lost their ids"
        );

        std::fs::write(dir.join("edited.txt"), "two\n").expect("write");
        worktree.retry_untracked();
        assert_eq!(walk(), whole);
        assert_eq!(worktree.files_hashed(), 3, "not the edited file alone");
        drop(worktree);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A full record's stale list, found at the first answer past it, skips a
    /// score a walk asked for since: that score stays, and the answer goes.
    #[test]
    fn stale_list_rechecked() {
        let dir = repository("stale-list");
        let worktree = Worktree::discover(&dir).expect("discover");
        worktree.keep_pairs(4);
        {
            let mut scores = worktree.pair_scores.borrow_mut();
            for n in 0..4u64 {
                scores.insert((n, n), DatedScore { score: 0, frame: 0 });
            }
        }
        worktree.pair_frame.set(1);
        worktree.keep_score((10, 10), 0);
        assert_eq!(worktree.pair_epoch(), 1, "the first answer made no room");
        // Every score left is asked for again, as a walk between answers asks.
        for dated in worktree.pair_scores.borrow_mut().values_mut() {
            dated.frame = 1;
        }
        worktree.keep_score((11, 11), 0);
        assert_eq!(
            worktree.pair_epoch(),
            1,
            "an answer evicted a score a walk had just asked for"
        );
        assert!(!worktree.pair_scores.borrow().contains_key(&(11, 11)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod reading {
    /// Nothing `only` reaches past the position's own object reads as a working
    /// tree failing.
    ///
    /// `Error::Standing` takes the reader home and `Error::Status` says *working
    /// tree* on the footer, and a commit against a commit has neither a position
    /// that is gone nor a working tree in it. The source rather than a fixture,
    /// because two of these mappings need an object database broken in a way no
    /// test can arrange: a tree whose entries are there and whose diff still will
    /// not walk.
    #[test]
    fn only_maps_every_failure_past_the_commit_to_the_comparison() {
        let source = include_str!("worktree.rs");
        let body = |opening: &str| {
            let body = source.split(opening).nth(1).expect("a reading is gone");
            let close = body.find("\n    }\n").expect("it never closes");
            &body[..close]
        };
        let (position, parent) = body("fn commit_tree<'r>(")
            .split_once("let cut =")
            .expect("the parent is no longer read after the commit");
        let (_, diff) = body("fn only(&self, at: gix::ObjectId")
            .split_once("Self::commit_tree(")
            .expect("`only` no longer reads its commit first");
        let comparison = format!("{parent}{diff}");

        // Which kinds each half names, never how many times: how many reads a
        // helper makes changes nothing about where a failure sends the reader.
        assert!(
            position.contains("map_err(Error::Standing"),
            "nothing before the parent brings a reader home, so a commit that              cannot be read leaves them standing at it:{position}"
        );
        assert!(
            comparison.contains("map_err(Error::Comparison"),
            "nothing past the commit reads as the comparison, so this gate has              lost the half it is about:{comparison}"
        );
        assert!(
            !comparison.contains("Error::Standing"),
            "a failure past the commit brings the reader home, so one object the              object database could not read empties a pane that is fine:{comparison}"
        );
        assert!(
            !comparison.contains("Error::Status"),
            "a failure past the commit says the working tree could not be read,              and neither end of this comparison is one:{comparison}"
        );
    }
}

#[cfg(test)]
mod composing {
    use super::{ChangeKind, compose};

    /// The kinds a walk can hand the composition, and what it must make of them.
    ///
    /// A unit test because one arm of this table is reachable from the outside on
    /// one platform only: a type change needs a stored symlink, and the tree walk
    /// does not report an unmerged path at all, so `crates/vigia-core/tests/
    /// standing.rs` can drive every other arm and not these two.
    #[test]
    fn the_working_trees_own_kind_outranks_the_composition() {
        for undiffable in [ChangeKind::Conflict, ChangeKind::TypeChange] {
            for from_base in [
                ChangeKind::Modified,
                ChangeKind::Added,
                ChangeKind::Renamed {
                    from: "old".to_owned(),
                },
            ] {
                assert_eq!(
                    compose(&from_base, &undiffable),
                    Some(undiffable.clone()),
                    "{from_base:?} then {undiffable:?} composed to something diffable, \
                     and a row with no right-hand side to read draws the whole \
                     of the base content as deleted"
                );
            }
        }
    }

    /// The rest of the table, which the integration gates drive as well.
    #[test]
    fn the_endpoints_decide_and_the_middle_does_not() {
        let renamed = ChangeKind::Renamed {
            from: "old".to_owned(),
        };
        for (from_base, in_worktree, want) in [
            (ChangeKind::Added, ChangeKind::Removed, None),
            (ChangeKind::IntentToAdd, ChangeKind::Removed, None),
            (
                ChangeKind::Added,
                ChangeKind::Modified,
                Some(ChangeKind::Added),
            ),
            (
                ChangeKind::Modified,
                ChangeKind::Removed,
                Some(ChangeKind::Removed),
            ),
            (
                ChangeKind::Modified,
                ChangeKind::Modified,
                Some(ChangeKind::Modified),
            ),
            (renamed.clone(), ChangeKind::Modified, Some(renamed.clone())),
            (
                renamed.clone(),
                ChangeKind::Removed,
                Some(ChangeKind::Removed),
            ),
        ] {
            assert_eq!(
                compose(&from_base, &in_worktree),
                want,
                "{from_base:?} then {in_worktree:?}"
            );
        }
    }
}

/// What an LFS verdict holds for: the worktree file's fingerprint and its
/// stored blob.
type LfsKey = (Fingerprint, gix::ObjectId);

/// What [`Worktree::lfs_score`] found.
enum LfsScore {
    /// Decided in this walk.
    Scored(u64),
    /// Past the walk's compare budget, for the worker to compare: the score
    /// when the bytes are not the object.
    Worker(u64),
    /// The object, at the path given, is not fetched, so the bytes could not
    /// be compared.
    Unfetched(u64, PathBuf),
}

/// An oid no LFS object has, being no hex, for a pointer whose object is not
/// the one compared.
const NO_OID: &str = "----------------------------------------------------------------";

/// Bytes one status walk may compare between LFS files and their objects.
const LFS_COMPARE_MAX: u64 = 16 * 1024 * 1024;

/// The most rename scores kept: git's whole matrix to about 360 by 360. Past
/// it a pair shows as removed and added.
const PAIRS_KEPT: usize = 131_072;

/// The most blob sizes kept, one per side rather than per pair.
const SIDES_KEPT: usize = 4096;

/// File `found` in `cache`, cleared whole first when they will not fit: the
/// next walk sizes again what it held, within the room its own sides need.
/// Whether any was new.
fn keep_sides<K: Eq + std::hash::Hash, V>(
    cache: &RefCell<HashMap<K, V>>,
    found: Vec<(K, V)>,
) -> bool {
    let mut cache = cache.borrow_mut();
    if cache.len() + found.len() > SIDES_KEPT {
        cache.clear();
    }
    let mut new = false;
    for (key, value) in found {
        new |= cache.insert(key, value).is_none();
    }
    new
}

/// The most walks a frame of `files` changes takes to size every side, and
/// to list every pair for the worker, before it goes quiet, when no score
/// pairs anything, since a pairing score walks again. A test seam.
#[doc(hidden)]
pub fn listing_walks(files: usize, kept: usize) -> (u64, u64) {
    // A side costs at most a header, and a walk stops short only once a
    // header no longer fits. The last finds none left.
    let sides =
        (files as u64 * rename::READ_COST).div_ceil(rename::FRAME_BUDGET - rename::READ_COST) + 1;
    // A pair walk follows a listed batch landing, and listing stops once the
    // scores are full. The last finds the record full.
    let pairs = kept.div_ceil(rename::LISTED_MAX) as u64 + 1;
    (sides, pairs)
}

/// The object and size `blob` names when it is an LFS pointer.
fn owned_pointer(blob: &[u8]) -> Option<(String, u64)> {
    picture::lfs_pointer(blob).map(|(oid, size)| (oid.to_owned(), size))
}

/// Whether the configuration names Git LFS as a filter.
fn lfs_configured(repo: &gix::Repository) -> bool {
    git::config_has(repo, "filter.lfs.process") || git::config_has(repo, "filter.lfs.clean")
}

/// Whether two regular files of `len` bytes each hold the same bytes, read side
/// by side and stopped at the first chunk that differs, or `None` when a read
/// failed and nothing is known.
pub(crate) fn same_bytes(a: &Path, b: &Path, len: u64) -> Option<bool> {
    // Checked by path first, so a fifo is never opened.
    let regular = |path: &Path| std::fs::metadata(path).is_ok_and(|meta| meta.is_file());
    if !regular(a) || !regular(b) {
        return Some(false);
    }
    let open = |path: &Path| -> Option<Option<std::fs::File>> {
        let file = std::fs::File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        Some((meta.is_file() && meta.len() == len).then_some(file))
    };
    let (Some(a), Some(b)) = (open(a)?, open(b)?) else {
        return Some(false);
    };
    same_readers(a, b, len)
}

/// The most either side of a byte compare holds at once.
const COMPARE_CHUNK: usize = 64 * 1024;

/// Whether `a` and `b` hold the same `len` bytes, read a chunk at a time and
/// no further than the first that differs.
fn same_readers(mut a: impl std::io::Read, mut b: impl std::io::Read, len: u64) -> Option<bool> {
    let (mut left, mut right) = (vec![0u8; COMPARE_CHUNK], vec![0u8; COMPARE_CHUNK]);
    let mut remaining = len;
    while remaining > 0 {
        let chunk = COMPARE_CHUNK.min(usize::try_from(remaining).unwrap_or(usize::MAX));
        a.read_exact(&mut left[..chunk]).ok()?;
        b.read_exact(&mut right[..chunk]).ok()?;
        if left[..chunk] != right[..chunk] {
            return Some(false);
        }
        remaining -= chunk as u64;
    }
    Some(true)
}

/// `repo`'s LFS store: `lfs.storage`, or `lfs` under the common git directory.
pub(crate) fn lfs_store_of(repo: &gix::Repository) -> PathBuf {
    let common = repo.common_dir();
    match git::config_path(repo, "lfs.storage") {
        Some(path) => common.join(path),
        None => common.join("lfs"),
    }
}

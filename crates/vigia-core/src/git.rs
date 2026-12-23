//! Every call `vigia-core` makes into `gix`. Each function, here and in
//! [`filter`], states what this crate depends on in the call, and each budget
//! gate states what it asserts of `gix`, so a `gix` upgrade is read against
//! this module and those gates. The paths an open repository holds (its git
//! dir, common dir and workdir), the values these functions return (an index's
//! entries, a diff's hunks), and a clone of a repository handle are used where
//! they are needed.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};

use gix::bstr::{BString, ByteSlice};
use gix::status::plumbing::index_as_worktree::traits::{CompareBlobs, FastEq, ReadData};
use gix::status::plumbing::index_as_worktree::{Change, EntryStatus};
use gix::status::plumbing::index_as_worktree_with_renames::{Entry, VisitEntry};

use crate::change::{ChangeKind, FileChange};
use crate::error::{Error, Result};
use crate::frame::WalkStat;
use crate::others::Head;

pub(crate) mod filter;
use filter::Filter;

/// Which status walk to take over the working tree.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Walk {
    /// As the threads finish, so the first change arrives first.
    Streamed,
    /// Buffered and in path order.
    Sorted,
}

/// `repo` opened again from disk, replaced only once the open succeeds.
///
/// Depends on: a failed reload leaving `repo` as it was.
pub(crate) fn reload(repo: &mut gix::Repository) -> gix::Result<&mut gix::Repository> {
    repo.reload()
}

/// The repository holding `path`, searched upward as git does.
///
/// Depends on: a linked worktree opening with its own git dir and the shared
/// common dir, as `git rev-parse` reports them.
pub(crate) fn discover(path: impl AsRef<Path>) -> gix::Result<gix::Repository> {
    gix::discover(path)
}

/// The repository at `git_dir`, for a thread that holds no handle of its own.
///
/// Depends on: a common dir or a linked worktree's git dir opening as the
/// repository it belongs to.
pub(crate) fn open(git_dir: impl Into<std::path::PathBuf>) -> gix::Result<gix::Repository> {
    gix::open(git_dir)
}

/// The object format of the repository at `workdir`, SHA-1 when it cannot be
/// opened.
///
/// Depends on: every worktree of one repository sharing its object format.
pub(crate) fn object_hash_at(workdir: &Path) -> gix::hash::Kind {
    gix::open(workdir).map_or(gix::hash::Kind::Sha1, |repo| repo.object_hash())
}

/// One worktree of a repository, as its git dir describes it.
pub(crate) struct Checkout {
    /// Its working tree, `None` when the `gitdir` file naming it cannot be read.
    pub tree: Option<PathBuf>,
    pub git_dir: PathBuf,
    pub head: Head,
    /// The lock's reason, empty when it gives none; `None` when not locked.
    pub locked: Option<String>,
    /// Whether it is the worktree the repository was opened from.
    pub own: bool,
    /// Whether it is a linked worktree, not the main one.
    pub linked: bool,
}

/// The main worktree and every linked one of `workdir`'s repository, `workdir`
/// itself included and marked, none left out for being missing, locked or
/// unreadable. Empty when it cannot be opened.
///
/// Depends on: `main_repo` opening the main worktree from a linked one,
/// `worktrees` listing the linked ones with a `gitdir` file from either, and a
/// worktree's `HEAD` reading through
/// `into_repo_with_possibly_inaccessible_worktree` when its tree is gone.
pub(crate) fn worktrees_of(workdir: &Path) -> Vec<Checkout> {
    let Ok(repo) = gix::open(workdir) else {
        return Vec::new();
    };
    let own = |git_dir: &Path| same_dir(git_dir, repo.git_dir());
    let mut found = Vec::new();
    if let Ok(main) = repo.main_repo()
        && let Some(tree) = main.workdir()
    {
        found.push(Checkout {
            tree: Some(tree.to_path_buf()),
            own: own(main.git_dir()),
            git_dir: main.git_dir().to_path_buf(),
            head: head_of(&main),
            locked: None,
            linked: false,
        });
    }
    for proxy in repo.worktrees().unwrap_or_default() {
        let git_dir = proxy.git_dir().to_path_buf();
        let locked = proxy
            .lock_reason()
            .map(|reason| reason.to_str_lossy().into_owned());
        let tree = proxy.base().ok();
        let head = proxy
            .into_repo_with_possibly_inaccessible_worktree()
            .map_or(Head::Unknown, |repo| head_of(&repo));
        found.push(Checkout {
            tree,
            own: own(&git_dir),
            git_dir,
            head,
            locked,
            linked: true,
        });
    }
    found
}

/// Whether `a` and `b` are one folder, however each is spelled.
pub(crate) fn same_dir(a: &Path, b: &Path) -> bool {
    a == b
        || a.canonicalize()
            .ok()
            .is_some_and(|a| b.canonicalize().ok() == Some(a))
}

/// What `repo`'s `HEAD` names.
///
/// Depends on: `head_name` answering `None` for a detached HEAD, and `shorten`
/// dropping `refs/heads/`.
fn head_of(repo: &gix::Repository) -> Head {
    match repo.head_name() {
        Ok(Some(name)) => Head::Branch(name.shorten().to_string()),
        Ok(None) => Head::Detached,
        Err(_) => Head::Unknown,
    }
}

/// The working tree against the index: the status walk the frame streams.
///
/// Depends on: untracked files listed one by one, not collapsed to a folder;
/// `Sorting::ByPathCaseSensitive` giving path order; an `exclude,literal` pathspec keeping a path out of the walk
/// without failing it; the comparer seeing a file only once removal, type,
/// executable bit and stat are decided, and seeing a failed conversion as an
/// `Err` from `stream_worktree_file`; and the walk checking `should_interrupt`
/// between entries.
pub(crate) fn status_walk<'a>(
    status: &gix::Repository,
    walk: Walk,
    untracked: bool,
    folders: impl IntoIterator<Item = &'a BString>,
) -> Result<Walking> {
    use gix::status::plumbing::index_as_worktree_with_renames::Sorting;
    let status_err = |e: gix::Error| Error::Status(Box::new(e));
    let mut options = None;
    status
        .status(gix::progress::Discard)
        .map_err(status_err)?
        // Collapsed would report a changed directory as one entry. A
        // monitor has to name the file that changed.
        .untracked_files(if untracked {
            gix::status::UntrackedFiles::Files
        } else {
            gix::status::UntrackedFiles::None
        })
        .index_worktree_rewrites(None)
        .index_worktree_options_mut(|o| {
            if walk == Walk::Sorted {
                o.sorting = Some(Sorting::ByPathCaseSensitive);
            }
            options = Some(*o);
        });
    let options = options.expect("the closure runs");
    let index = status.index_or_empty().map_err(status_err)?;
    let repo = status.clone().into_sync();
    let submodule = gix::status::index_worktree::BuiltinSubmoduleStatus::new(
        repo.clone(),
        gix::status::Submodule::default(),
    )
    .map_err(status_err)?;
    // From the root, not the folder the pane started in, and literal, so a
    // folder named `*` or `a[b]` is only itself.
    let patterns: Vec<BString> = folders
        .into_iter()
        .map(|path| {
            let mut spec = BString::from(":(top,exclude,literal)");
            spec.extend_from_slice(path);
            spec
        })
        .collect();
    let compare = Aliased {
        workdir: status.workdir().map(Path::to_owned).unwrap_or_default(),
        repo: repo.clone(),
        index: index.clone(),
        filter: None,
    };
    Walking::spawn(move |send, stop| {
        crate::armed(crate::Stage::Walk);
        let repo = repo.to_thread_local();
        let out = repo
            .index_worktree_status(
                &index,
                patterns,
                &mut Collect(send),
                compare,
                submodule,
                &mut gix::progress::Discard,
                stop,
                options,
            )
            .map_err(status_err)?;
        Ok(out.dirwalk.map_or(0, |dirwalk| dirwalk.read_dir_errors))
    })
}

type Item = gix::status::index_worktree::Item;

/// One entry of the walk, and the walk's own `stat` of it where there is one.
type Found = (Item, Option<WalkStat>);

/// Walks in flight, counted from spawn until the thread ends.
static LIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many status walk threads are running, including abandoned ones that
/// have not yet seen their stop flag.
#[doc(hidden)]
#[must_use]
pub fn live_walks() -> usize {
    LIVE.load(Ordering::SeqCst)
}

#[expect(
    clippy::large_enum_variant,
    reason = "nearly every message is an item, so a box would cost one per change"
)]
enum Sent {
    Item(Found),
    /// Last: how many folders the walk could not list, or why it failed.
    Done(Result<u32>),
}

/// Why a walk failed whose worktree was removed while it ran.
#[derive(Debug)]
pub(crate) struct Emptied;

impl std::fmt::Display for Emptied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the worktree was emptied while it was read")
    }
}

impl std::error::Error for Emptied {}

/// Whether `failed` is a walk whose worktree was removed while it ran.
pub(crate) fn emptied(failed: &Error) -> bool {
    matches!(failed, Error::Status(why) if why.is::<Emptied>())
}

/// A status walk running on its own thread. Dropping it stops the walk at
/// its next interrupt check and does not wait for it.
pub(crate) struct Walking {
    rx: Receiver<Sent>,
    stop: Arc<AtomicBool>,
    read_dir_errors: u32,
    finished: bool,
}

impl Walking {
    fn spawn(
        run: impl FnOnce(Sender<Sent>, &AtomicBool) -> Result<u32> + Send + 'static,
    ) -> Result<Self> {
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        LIVE.fetch_add(1, Ordering::SeqCst);
        let spawned = std::thread::Builder::new()
            .name("vigia-status".into())
            .spawn(move || {
                let _live = LiveGuard;
                let done = tx.clone();
                let out = crate::catch::joined(|| run(tx, &flag))
                    .unwrap_or_else(|| Err(Error::Status(Box::new(Emptied))));
                done.send(Sent::Done(out)).ok();
            });
        if let Err(e) = spawned {
            LIVE.fetch_sub(1, Ordering::SeqCst);
            return Err(Error::Status(Box::new(e)));
        }
        Ok(Self {
            rx,
            stop,
            read_dir_errors: 0,
            finished: false,
        })
    }

    /// How many folders the drained walk could not list.
    ///
    /// Depends on: `read_dir_errors` counting each folder the dirwalk skipped.
    pub(crate) fn read_dir_errors(&self) -> u32 {
        self.read_dir_errors
    }
}

impl Iterator for Walking {
    type Item = Result<Found>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.finished {
            return None;
        }
        let Ok(sent) = self.rx.recv() else {
            // Done is sent last, so its sender dropping first means a panic.
            panic!("the status walk's thread panicked");
        };
        match sent {
            Sent::Item(item) => Some(Ok(item)),
            Sent::Done(Ok(errors)) => {
                self.finished = true;
                self.read_dir_errors = errors;
                None
            }
            Sent::Done(Err(e)) => {
                self.finished = true;
                Some(Err(e))
            }
        }
    }
}

impl Drop for Walking {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Decrements [`LIVE`] when the walk thread ends, by return or by panic.
struct LiveGuard;

impl Drop for LiveGuard {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Hands each change to the receiving side.
struct Collect(Sender<Sent>);

impl<'index> VisitEntry<'index> for Collect {
    type ContentChange = Compared;
    type SubmoduleStatus = gix::submodule::Status;

    fn visit_entry(&mut self, entry: Entry<'index, Compared, gix::submodule::Status>) {
        if let Some(found) = found(entry) {
            // A closed receiver has set the stop flag, which ends the walk.
            self.0.send(Sent::Item(found)).ok();
        }
    }
}

/// `entry` as the walk's caller takes it, or `None` for a file that did not
/// change.
///
/// Depends on: `NeedsUpdate` coming only from a comparison that answered
/// `None`, which [`Aliased`] gives for a changed file, and holding the `stat`
/// that comparison was made under.
fn found(entry: Entry<'_, Compared, gix::submodule::Status>) -> Option<Found> {
    let (entry, entry_index, rela_path, status) = match entry {
        Entry::Modification {
            entry,
            entry_index,
            rela_path,
            status,
            ..
        } => (entry, entry_index, rela_path, status),
        Entry::DirectoryContents {
            entry,
            collapsed_directory_status,
        } => {
            let item = Item::DirectoryContents {
                entry,
                collapsed_directory_status,
            };
            return Some((item, None));
        }
        // The walk tracks no renames.
        Entry::Rewrite { .. } => return None,
    };
    let modified = |executable_bit_changed, content| {
        EntryStatus::Change(Change::Modification {
            executable_bit_changed,
            content_change: content,
            set_entry_stat_size_zero: false,
        })
    };
    let mut walked = None;
    let status = match status {
        EntryStatus::NeedsUpdate(stat) => {
            walked = Some(WalkStat::new(
                stat.size,
                stat.mtime.into(),
                stat.ctime.into(),
            ));
            modified(false, Some(()))
        }
        EntryStatus::Change(Change::Modification {
            executable_bit_changed,
            content_change,
            ..
        }) => match content_change {
            Some(Compared::Same) if executable_bit_changed => modified(true, None),
            Some(Compared::Same) => return None,
            Some(Compared::Long) | None => modified(executable_bit_changed, Some(())),
        },
        EntryStatus::Change(Change::Removed) => EntryStatus::Change(Change::Removed),
        EntryStatus::Change(Change::Type { worktree_mode }) => {
            EntryStatus::Change(Change::Type { worktree_mode })
        }
        EntryStatus::Change(Change::SubmoduleModification(status)) => {
            EntryStatus::Change(Change::SubmoduleModification(status))
        }
        EntryStatus::Conflict { summary, entries } => EntryStatus::Conflict { summary, entries },
        EntryStatus::IntentToAdd => EntryStatus::IntentToAdd,
    };
    let item = Item::Modification {
        entry: entry.clone(),
        entry_index,
        rela_path: rela_path.to_owned(),
        status,
    };
    Some((item, walked))
}

/// What [`Aliased`] tells `gix` of a file it compared. `gix` hands on its `stat`
/// only for a comparison that found nothing, so a changed file is the one it
/// says nothing about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Compared {
    /// The file holds what the index does.
    Same,
    /// It changed, and is too long for the 32 bits a `stat` gives its length.
    Long,
}

/// `gix`'s own comparison, except for a file whose `working-tree-encoding`
/// label `gix` cannot resolve: that file is converted by [`Filter`], which
/// knows v1.2.3's aliases, and listed as changed when it cannot be.
struct Aliased {
    repo: gix::ThreadSafeRepository,
    workdir: PathBuf,
    index: gix::worktree::Index,
    /// Built on the first unresolved label, once per worker, and `None`
    /// inside when it could not be.
    filter: Option<Option<Filter>>,
}

impl Clone for Aliased {
    fn clone(&self) -> Self {
        Self {
            repo: self.repo.clone(),
            workdir: self.workdir.clone(),
            index: self.index.clone(),
            filter: None,
        }
    }
}

impl CompareBlobs for Aliased {
    type Output = Compared;

    fn compare_blobs<'a, 'b>(
        &mut self,
        entry: &gix::index::Entry,
        worktree_blob_size: u64,
        data: impl ReadData<'a>,
        buf: &mut Vec<u8>,
    ) -> gix::Result<Option<Compared>> {
        let changed = self.changed(entry, worktree_blob_size, data, buf)?;
        Ok(match changed {
            None => Some(Compared::Same),
            Some(()) if u32::try_from(worktree_blob_size).is_err() => Some(Compared::Long),
            Some(()) => None,
        })
    }
}

impl Aliased {
    /// `Some` when the file is not what the index holds.
    fn changed<'a>(
        &mut self,
        entry: &gix::index::Entry,
        worktree_blob_size: u64,
        data: impl ReadData<'a>,
        buf: &mut Vec<u8>,
    ) -> gix::Result<Option<()>> {
        let failed = match FastEq.compare_blobs(entry, worktree_blob_size, data, buf) {
            Err(failed) => failed,
            compared => return compared,
        };
        let Aliased {
            repo,
            workdir,
            index,
            filter,
        } = self;
        let rela = entry.path(index);
        if failed.downcast_any_ref::<std::io::Error>().is_some() {
            // The chain also carries reads of attributes and objects, so the
            // file itself is opened to see whether it is the one that failed.
            let opened = gix::path::from_bstr(rela)
                .map_err(std::io::Error::other)
                .and_then(|relative| std::fs::File::open(workdir.join(relative)).map(drop));
            return unread(failed, opened);
        }
        let Some(filter) = filter
            .get_or_insert_with(|| Filter::new(&repo.to_thread_local()).ok())
            .as_mut()
        else {
            return Err(failed);
        };
        if !filter.unresolved_at(rela, entry.mode) {
            return Err(failed);
        }
        let same = path_of(rela).and_then(|path| filter.object_id(path, &workdir.join(path)))
            == Some(entry.id);
        Ok((!same).then_some(()))
    }
}

/// A file that cannot be opened lists as changed, as git lists it, and its
/// diff names the error. A file gone since the walk saw it, or one that opens,
/// leaves `failed` to fail the walk, which is then taken again.
fn unread(failed: gix::Error, opened: std::io::Result<()>) -> gix::Result<Option<()>> {
    match opened {
        Err(open) if open.kind() != std::io::ErrorKind::NotFound => Ok(Some(())),
        _ => Err(failed),
    }
}

/// The tree `tree` against `index`: the staged run's walk.
///
/// Depends on: no pathspec meaning the whole index, the callback seeing each
/// change once, and `TrackRenames::Given` using exactly the rewrites passed.
pub(crate) fn tree_index_status(
    repo: &gix::Repository,
    tree: &gix::oid,
    index: &gix::index::State,
    renames: gix::status::tree_index::TrackRenames,
    cb: impl FnMut(
        gix::diff::index::ChangeRef<'_, '_>,
        &gix::index::State,
        &gix::index::State,
    ) -> gix::Result<gix::diff::index::Action>,
) -> gix::Result<gix::status::tree_index::Outcome> {
    repo.tree_index_status(tree, index, None, renames, cb)
}

/// `gix`'s rename tracking for identical content only, so that git's rule, in
/// [`crate::rename`], scores every other pair.
///
/// Depends on: `percentage: None` pairing identical content only, and the
/// default leaving copies untracked.
pub(crate) fn exact_rewrites() -> gix::diff::Rewrites {
    gix::diff::Rewrites {
        percentage: None,
        ..gix::diff::Rewrites::default()
    }
}

/// One side [`exact_pairs`] weighs: a removal or an untracked file.
#[derive(Clone)]
pub(crate) struct ExactSide<'c> {
    /// Its place in the caller's list.
    at: usize,
    id: gix::ObjectId,
    change: &'c FileChange,
}

impl<'c> ExactSide<'c> {
    pub(crate) fn new(at: usize, id: gix::ObjectId, change: &'c FileChange) -> Self {
        Self { at, id, change }
    }
}

impl gix::diff::rewrites::tracker::Change for ExactSide<'_> {
    fn id(&self) -> Option<&gix::oid> {
        Some(&self.id)
    }

    fn kind(&self) -> gix::diff::rewrites::tracker::ChangeKind {
        use gix::diff::rewrites::tracker::ChangeKind as Tracked;
        if self.change.kind == ChangeKind::Removed {
            Tracked::Deletion
        } else {
            Tracked::Addition
        }
    }

    fn entry_mode(&self) -> gix::objs::tree::EntryMode {
        use gix::objs::tree::EntryKind;
        // A removed submodule is called a link too; no link has a commit's id.
        if self.change.regular {
            EntryKind::Blob
        } else {
            EntryKind::Link
        }
        .into()
    }
}

/// Each removal and addition of one id, as their places, paired as `gix` pairs
/// them: the same file name first.
///
/// Depends on: `Tracker` reading no content with [`exact_rewrites`], pairing a
/// file only with a file and a link only with a link, and never an empty one.
pub(crate) fn exact_pairs<'c>(
    repo: &gix::Repository,
    sides: impl Iterator<Item = ExactSide<'c>>,
) -> Gix<Vec<(usize, usize)>> {
    let mut tracker = gix::diff::rewrites::Tracker::new(exact_rewrites());
    for side in sides {
        let path = side.change.key().as_bstr();
        // Handed back only for a folder or a modification.
        let _ = tracker.try_push_change(side, path);
    }
    let mut pairs = Vec::new();
    tracker.emit(
        |to, from| {
            if let Some(from) = from {
                pairs.push((from.change.at, to.change.at));
            }
            std::ops::ControlFlow::Continue(())
        },
        &mut repo.diff_resource_cache_for_tree_diff()?,
        &repo.objects,
        |_| Ok::<_, std::convert::Infallible>(()),
        gix::diff::rewrites::tracker::Context::default(),
    )?;
    Ok(pairs)
}

/// The id of a blob holding `bytes`.
pub(crate) fn blob_id(hash: gix::hash::Kind, bytes: &[u8]) -> Option<gix::ObjectId> {
    gix::objs::compute_hash(hash, gix::object::Kind::Blob, bytes).ok()
}

/// `repo` with every `filter` section removed from its configuration.
///
/// Depends on: an edit to the clone's configuration leaving `repo`'s alone, and
/// a status walk on the clone running no filter driver.
pub(crate) fn without_drivers(repo: &gix::Repository) -> Result<gix::Repository> {
    let mut bare = repo.clone();
    let mut config = bare.config_snapshot_mut();
    let names: Vec<BString> = config
        .sections_by_name("filter")
        .into_iter()
        .flatten()
        .filter_map(|section| section.header().subsection_name().map(ToOwned::to_owned))
        .collect();
    for name in names {
        while config
            .remove_section("filter", Some(name.as_ref()))
            .is_some()
        {}
    }
    config.commit().map_err(Error::filter_setup)?;
    Ok(bare)
}

/// A `gix` result, its failure kept whole for the caller's own error.
pub(crate) type Gix<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// The size of object `id`, read from its header.
///
/// Depends on: `find_header` reading the size without inflating the object.
pub(crate) fn object_size(repo: &gix::Repository, id: gix::ObjectId) -> Option<u64> {
    Some(repo.find_header(id).ok()?.size())
}

/// The bytes of blob `id`, or `None` when it is missing or not a blob.
///
/// Depends on: `try_into_blob` failing on another kind of object, where
/// `into_blob` panics.
pub(crate) fn blob_bytes(repo: &gix::Repository, id: gix::ObjectId) -> Option<Vec<u8>> {
    Some(repo.find_object(id).ok()?.try_into_blob().ok()?.take_data())
}

/// The tree of the commit `id` names, a tag peeled to it, and its first parent.
///
/// Depends on: `peel_to_commit` following a tag to the commit it names, and the
/// first of `parent_ids` being git's first parent.
pub(crate) fn commit_tree(
    repo: &gix::Repository,
    id: gix::ObjectId,
) -> Gix<(gix::Tree<'_>, Option<gix::ObjectId>)> {
    let commit = repo.find_object(id)?.peel_to_commit()?;
    let parent = commit.parent_ids().next().map(gix::Id::detach);
    Ok((commit.tree()?, parent))
}

/// Whether `id` is one of a shallow clone's oldest commits, whose parents it
/// does not hold.
///
/// Depends on: `shallow_commits` naming those commits.
pub(crate) fn is_cut(repo: &gix::Repository, id: gix::ObjectId) -> Gix<bool> {
    let shallow = repo.shallow_commits()?;
    Ok(shallow.is_some_and(|commits| commits.iter().any(|oldest| *oldest == id)))
}

/// The tree that holds nothing.
pub(crate) fn empty_tree(repo: &gix::Repository) -> gix::ObjectId {
    repo.empty_tree().id().detach()
}

/// The tree `id` names, a commit or tag peeled to it.
///
/// Depends on: `peel_to_tree` following a commit to its tree.
pub(crate) fn tree(repo: &gix::Repository, id: gix::ObjectId) -> Gix<gix::Tree<'_>> {
    Ok(repo.find_object(id)?.peel_to_tree()?)
}

/// What changed from `before`, or from nothing, to `after`.
///
/// Depends on: `rewrites: None` turning rename tracking off, and
/// [`exact_rewrites`] pairing a deletion with an addition only when their blobs
/// are the same.
pub(crate) fn tree_changes(
    repo: &gix::Repository,
    before: Option<&gix::Tree<'_>>,
    after: &gix::Tree<'_>,
    rewrites: Option<gix::diff::Rewrites>,
) -> Gix<Vec<gix::object::tree::diff::ChangeDetached>> {
    Ok(repo.diff_tree_to_tree(
        before,
        Some(after),
        gix::diff::Options::default().with_rewrites(rewrites),
    )?)
}

/// `info/exclude` in the common dir, and the file `core.excludesFile` names or,
/// unset, the default gix falls back to.
///
/// Depends on: `trusted_path` reading `core.excludesFile` from trusted config
/// only, and gix falling back, when it is unset, to the same file as this does.
pub(crate) fn rule_files_of(repo: &gix::Repository) -> [Option<PathBuf>; 2] {
    let excludes_file =
        config_path(repo, "core.excludesFile").or_else(|| user_config_file("ignore"));
    [
        Some(repo.common_dir().join("info").join("exclude")),
        excludes_file,
    ]
}

/// The ignore rules the repository's config and index name, detached from it.
///
/// Depends on: the stack reading each folder's `.gitignore` as a path below it
/// is asked about, and reading it from the index only for an entry git skips in
/// a sparse checkout, as git does.
pub(crate) fn excludes_of(repo: &gix::Repository) -> Result<gix::worktree::Stack> {
    let index = repo
        .index_or_empty()
        .map_err(|e| Error::Watch(Box::new(e)))?;
    Ok(repo
        .excludes(
            &index,
            None,
            gix::worktree::stack::state::ignore::Source::WorktreeThenIdMappingIfNotSkipped,
        )
        .map_err(|e| Error::Watch(Box::new(e)))?
        .detach())
}

/// Whether `excludes` ignores `rela`, a path of `mode`. `false` when the rules
/// cannot be read: a wasted sweep is cheaper than a change the monitor never
/// showed.
///
/// Depends on: `at_entry` reading the `.gitignore` of each folder on the way to
/// `rela`, and `is_excluded` answering as `git check-ignore` does for a path of
/// `mode`.
pub(crate) fn excluded(
    excludes: &mut gix::worktree::Stack,
    repo: &gix::Repository,
    rela: &gix::bstr::BStr,
    mode: gix::index::entry::Mode,
) -> bool {
    excludes
        .at_entry(rela, Some(mode), &repo.objects)
        .is_ok_and(|platform| platform.is_excluded())
}

/// [`excluded`] for a path as the filesystem names it.
///
/// Depends on: `at_path` matching `at_entry` for the same path.
pub(crate) fn excluded_path(
    excludes: &mut gix::worktree::Stack,
    repo: &gix::Repository,
    rela: &Path,
    mode: gix::index::entry::Mode,
) -> bool {
    excludes
        .at_path(rela, Some(mode), &repo.objects)
        .is_ok_and(|platform| platform.is_excluded())
}

/// The branch HEAD names, shortened, or `None` when HEAD is detached or
/// cannot be read.
pub(crate) fn branch_name(repo: &gix::Repository) -> Option<String> {
    match head_of(repo) {
        Head::Branch(name) => Some(name),
        Head::Detached | Head::Unknown => None,
    }
}

/// The commit HEAD points at.
///
/// Depends on: `head_id` failing for an unborn HEAD.
pub(crate) fn head(repo: &gix::Repository) -> Gix<gix::ObjectId> {
    Ok(repo.head_id()?.detach())
}

/// HEAD's tree, or the empty tree when HEAD is unborn or cannot be read.
///
/// Depends on: `empty_tree` naming the empty tree whether or not it is stored.
pub(crate) fn head_tree(repo: &gix::Repository) -> gix::ObjectId {
    match repo.head_tree_id() {
        Ok(id) => id.detach(),
        Err(_) => empty_tree(repo),
    }
}

/// The commit the reference `name` points at, past any tags, or `None`.
///
/// Depends on: `into_fully_peeled_id` following annotated tags to the object
/// they name.
pub(crate) fn peeled(repo: &gix::Repository, name: &str) -> Option<gix::ObjectId> {
    let reference = repo.find_reference(name).ok()?;
    Some(reference.into_fully_peeled_id().ok()?.detach())
}

/// The best common ancestor of `one` and `two`, or `None`.
///
/// Depends on: `merge_base` choosing the same base as `git merge-base`.
pub(crate) fn merge_base(
    repo: &gix::Repository,
    one: gix::ObjectId,
    two: gix::ObjectId,
) -> Option<gix::ObjectId> {
    Some(repo.merge_base(one, two).ok()??.detach())
}

/// An id no object has.
pub(crate) fn null_id() -> gix::ObjectId {
    gix::ObjectId::null(gix::hash::Kind::Sha1)
}

/// Whether some history is missing, so counts can change with no ref moving.
///
/// Depends on: `is_shallow` reading the `shallow` file each time it is asked.
pub(crate) fn is_shallow(repo: &gix::Repository) -> bool {
    repo.is_shallow().unwrap_or(false)
}

/// The object database, noting when it is asked for an object it does not hold.
struct Noted<'r> {
    repo: &'r gix::Repository,
    missing: &'r Cell<bool>,
}

impl gix::objs::Find for Noted<'_> {
    fn try_find<'a>(
        &self,
        id: &gix::oid,
        buffer: &'a mut Vec<u8>,
    ) -> gix::Result<Option<gix::objs::Data<'a>>> {
        let found = self.repo.objects.try_find(id, buffer)?;
        if found.is_none() {
            self.missing.set(true);
        }
        Ok(found)
    }
}

/// Commits on `head` and not on `upstream`, and the reverse.
///
/// Depends on: as [`ahead_behind_each`].
pub(crate) fn ahead_behind(
    repo: &gix::Repository,
    head: gix::ObjectId,
    upstream: gix::ObjectId,
) -> Gix<(u32, u32)> {
    ahead_behind_each(repo, &[head], upstream)?.remove(0)
}

/// Commits on each of `heads` and not on `base`, and the reverse, in order. The
/// commits read for one are kept for the next, so the history is read once.
///
/// Depends on: `ahead_behind_counts` matching `git rev-list --left-right
/// --count`, commit dates out of order included. Without a commit-graph it may
/// visit every ancestor. It takes a missing commit for the end of the history,
/// where git fails, so that is an error here. In a shallow clone, or with
/// replaced objects, it reads the history itself and a missing commit is not
/// noticed.
pub(crate) fn ahead_behind_each(
    repo: &gix::Repository,
    heads: &[gix::ObjectId],
    base: gix::ObjectId,
) -> Gix<Vec<Gix<(u32, u32)>>> {
    let cache = repo.commit_graph_if_enabled()?;
    let missing = &Cell::new(false);
    let mut graph = gix::revwalk::Graph::new(Noted { repo, missing }, cache.as_ref());
    let narrow = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
    let mut count = |head: gix::ObjectId| -> Gix<(u32, u32)> {
        missing.set(false);
        let counts = repo.ahead_behind_counts_with_graph(head, base, &mut graph)?;
        if missing.get() {
            return Err("a commit is missing".into());
        }
        Ok((narrow(counts.ahead), narrow(counts.behind)))
    };
    Ok(heads.iter().map(|&head| count(head)).collect())
}

/// The branch HEAD's branch tracks, in full and shortened as a reader would
/// type it (`origin/main`), or `None`.
///
/// Depends on: `remote_tracking_ref_name` reading `branch.<name>.remote` and
/// `branch.<name>.merge` as `git rev-parse @{upstream}` does, except where the
/// remote is `.`: then the branch tracks a local one, `gix` maps it to nothing,
/// and `branch_remote_ref_name` names it. With several `merge` values git takes
/// the first and `gix` the last, so the first is set over the last in a copy.
pub(crate) fn upstream(repo: &gix::Repository) -> Option<(String, String)> {
    let branch = repo.head_name().ok()??;
    let mut merges =
        repo.config_snapshot()
            .plumbing()
            .strings_by("branch", Some(branch.shorten()), "merge")?;
    if merges.len() == 1 {
        return tracked(repo);
    }
    // Setting a value asks for a full name, where reading one takes `main` too.
    let mut first = merges.swap_remove(0);
    if !first.starts_with(b"refs/") {
        first = format!("refs/heads/{first}").into();
    }
    let mut repo = repo.clone();
    let mut config = repo.config_snapshot_mut();
    let merge = &gix::config::tree::Branch::MERGE;
    config
        .set_subsection_value(merge, branch.shorten(), first)
        .ok()?;
    config.commit().ok()?;
    tracked(&repo)
}

/// [`upstream`] as `gix` reads it.
fn tracked(repo: &gix::Repository) -> Option<(String, String)> {
    let fetch = gix::remote::Direction::Fetch;
    let head = repo.head_ref().ok()??;
    let local = repo
        .branch_remote_name(head.name().shorten(), fetch)
        .is_some_and(|remote| remote.as_bstr() == ".");
    let upstream = if local {
        repo.branch_remote_ref_name(head.name(), fetch)?.ok()?
    } else {
        head.remote_tracking_ref_name(fetch)?.ok()?
    };
    Some((
        upstream.as_bstr().to_string(),
        upstream.shorten().to_string(),
    ))
}

/// The index, or an empty one when the repository has none yet.
///
/// Depends on: `index_or_empty` reading a missing index file as empty, which is
/// what an unborn repository has.
pub(crate) fn index(repo: &gix::Repository) -> Gix<gix::worktree::Index> {
    Ok(repo.index_or_empty()?)
}

/// Where the index file is, and the hash its ids use.
///
/// Depends on: `index_path` naming a linked worktree's own index, in its git
/// dir rather than the common dir.
pub(crate) fn index_location(repo: &gix::Repository) -> (PathBuf, gix::hash::Kind) {
    (repo.index_path(), repo.object_hash())
}

/// The index file at `path`, read without checking its trailing checksum.
///
/// Depends on: `skip_hash` reading the entries and keeping the stored checksum
/// without hashing the file.
pub(crate) fn index_at(path: &Path, hash: gix::hash::Kind) -> Option<gix::index::File> {
    gix::index::File::at(path, hash, true, Default::default()).ok()
}

/// Whether the repository's configuration sets `key`.
///
/// Depends on: the snapshot reading every file `git config --get` reads.
pub(crate) fn config_has(repo: &gix::Repository, key: &str) -> bool {
    repo.config_snapshot().string(key).is_some()
}

/// `key`'s value as a boolean.
///
/// Depends on: the snapshot reading a boolean as `git config --type=bool` does.
pub(crate) fn config_bool(repo: &gix::Repository, key: &str) -> Option<bool> {
    repo.config_snapshot().boolean(key)
}

/// `key`'s value as a path, read from trusted configuration only.
///
/// Depends on: `trusted_path` expanding `~` and ignoring a value from a file
/// this user does not own.
pub(crate) fn config_path(repo: &gix::Repository, key: &str) -> Option<PathBuf> {
    repo.config_snapshot().trusted_path(key).ok().flatten()
}

/// Whether file names are precomposed to NFC, as git does on macOS.
///
/// Depends on: `filesystem_options` reading `core.precomposeUnicode`.
pub(crate) fn precomposes(repo: &gix::Repository) -> bool {
    repo.filesystem_options()
        .is_ok_and(|fs| fs.precompose_unicode)
}

/// `name` precomposed to NFC.
///
/// Depends on: `precompose_os_string` composing as git's `precompose_utf8`.
pub(crate) fn precomposed(name: &std::ffi::OsStr) -> std::borrow::Cow<'_, std::ffi::OsStr> {
    gix::utils::str::precompose_os_string(name.into())
}

/// The path git's bytes name, or `None` where the platform needs UTF-8.
///
/// Depends on: `from_byte_slice` taking any bytes on Unix and only UTF-8 on
/// Windows.
pub(crate) fn path_of(bytes: &[u8]) -> Option<&Path> {
    gix::path::from_byte_slice(bytes).ok()
}

/// The bytes git would store for `name`, or `None` where the platform needs
/// UTF-8.
///
/// Depends on: `os_str_into_bstr` taking any name on Unix and only UTF-8 on
/// Windows.
pub(crate) fn bytes_of(name: &std::ffi::OsStr) -> Option<&gix::bstr::BStr> {
    gix::path::os_str_into_bstr(name).ok()
}

/// `dir` with its `..` parts resolved against itself, or `None`.
///
/// Depends on: `normalize` resolving `..` without touching the filesystem.
pub(crate) fn normalized(dir: &Path) -> Option<std::borrow::Cow<'_, Path>> {
    gix::path::normalize(dir.into(), dir)
}

/// The user's home folder, as git finds it.
///
/// Depends on: `home_dir` reading `HOME`, then falling back to `std`'s answer.
fn home_dir() -> Option<PathBuf> {
    gix::path::env::home_dir()
}

/// `git/<name>` under `$XDG_CONFIG_HOME`, else under `~/.config`: git's
/// default place for the user's ignore and attributes files.
pub(crate) fn user_config_file(name: &str) -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join(".config")))
        .map(|config| config.join("git").join(name))
}

/// The installation and system attributes files git reads.
///
/// Depends on: `storage_location` naming the files git reads for each source.
pub(crate) fn system_attributes_files() -> impl Iterator<Item = PathBuf> {
    [
        gix::attrs::Source::GitInstallation,
        gix::attrs::Source::System,
    ]
    .into_iter()
    .filter_map(|source| source.storage_location(&mut |name: &str| std::env::var_os(name)))
}

/// The io error inside a `gix` error, which keeps it out of `source`.
///
/// Depends on: `downcast_any_ref` finding an io error anywhere in the chain
/// `gix::Error` holds.
pub(crate) fn io_error_in<'a>(
    error: &'a (dyn std::error::Error + 'static),
) -> Option<&'a std::io::Error> {
    error
        .downcast_ref::<gix::Error>()
        .and_then(gix::Error::downcast_any_ref::<std::io::Error>)
}

/// The user's attributes file when `core.attributesFile` is unset.
///
/// Depends on: `storage_location` finding it as git does.
pub(crate) fn default_attributes_file() -> Option<PathBuf> {
    gix::attrs::Source::Git.storage_location(&mut |name: &str| std::env::var_os(name))
}

/// Whether a tree entry of `mode` holds content: a file or a link, not a
/// folder or a submodule.
///
/// Depends on: `is_blob_or_symlink` counting executable files as blobs.
pub(crate) fn is_content(mode: &gix::object::tree::EntryMode) -> bool {
    mode.is_blob_or_symlink()
}

/// Whether the index holds sparse folder entries.
///
/// Depends on: `is_sparse` answering before a walk, which reports a sparse
/// index only as a message.
pub(crate) fn is_sparse(index: &gix::index::File) -> bool {
    index.is_sparse()
}

/// The lines of `before` and `after`, interned for [`line_diff`].
pub(crate) type Lines<'a> = gix::diff::blob::InternedInput<&'a [u8]>;

/// `before` and `after` split into lines, and the diff between them.
///
/// Depends on: the histogram algorithm with slider heuristics, whose hunk
/// boundaries matched `git diff -U3`'s when measured.
pub(crate) fn line_diff<'a>(
    before: &'a [u8],
    after: &'a [u8],
) -> (Lines<'a>, gix::diff::blob::Diff) {
    use gix::diff::blob::{Algorithm, InternedInput, diff_with_slider_heuristics};
    let input = InternedInput::new(before, after);
    let diff = diff_with_slider_heuristics(Algorithm::Histogram, &input);
    (input, diff)
}

/// The SHA-1 of `bytes`, in hex.
///
/// Depends on: `try_finalize` failing only on a detected collision attack.
pub(crate) fn sha1_hex(bytes: &[u8]) -> Gix<String> {
    let mut hasher = gix::hash::hasher(gix::hash::Kind::Sha1);
    hasher.update(bytes);
    Ok(hasher.try_finalize()?.to_hex().to_string())
}

/// A walk through history in `git log`'s order, kept between pages.
///
/// The newest commit still queued comes next, and of two at the same time the
/// one queued first, as git's own walk does. Kept rather than walked again from
/// the last commit shown: after a merge, the queue holds the other parent's
/// commits, and a walk from one commit cannot reach them. Not `gix`'s
/// `ByCommitTime` walk, whose queue orders commits at the same time arbitrarily.
pub(crate) struct History {
    queue: std::collections::BinaryHeap<Queued>,
    seen: std::collections::HashSet<gix::ObjectId>,
    queued: u64,
    /// A shallow clone's boundary commits, whose parents it does not hold.
    shallow: Vec<gix::ObjectId>,
    /// The commit the walk started from.
    pub(crate) tip: gix::ObjectId,
    /// The commit handed out last, which a resumed page names.
    pub(crate) last: Option<gix::ObjectId>,
}

/// Whether `from` reaches `to` within `steps` commits, each with one parent.
///
/// Depends on: `parent_ids` listing every parent.
pub(crate) fn straight_to(
    repo: &gix::Repository,
    from: gix::ObjectId,
    to: gix::ObjectId,
    steps: usize,
) -> bool {
    let mut at = from;
    for _ in 0..steps {
        if at == to {
            return true;
        }
        let Ok(commit) = repo.find_commit(at) else {
            return false;
        };
        let mut parents = commit.parent_ids();
        match (parents.next(), parents.next()) {
            (Some(parent), None) => at = parent.detach(),
            _ => return false,
        }
    }
    at == to
}

/// One queued commit, ordered newest first, then first queued.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Queued {
    time: i64,
    order: std::cmp::Reverse<u64>,
    id: gix::ObjectId,
}

/// One commit [`History`] handed out.
pub(crate) struct Listed {
    pub(crate) id: gix::ObjectId,
    pub(crate) parents: Vec<gix::ObjectId>,
    pub(crate) subject: String,
    pub(crate) time: i64,
}

/// A failure reading history, kept whole for the caller's own error.
pub(crate) type Failure = Box<dyn std::error::Error + Send + Sync>;

impl History {
    /// A walk from `tip`, which comes first.
    ///
    /// Depends on: `time` being the committer's time, which is what git sorts by,
    /// and `shallow_commits` naming the commits whose parents a shallow clone lacks.
    pub(crate) fn from(
        repo: &gix::Repository,
        tip: gix::ObjectId,
    ) -> std::result::Result<Self, Failure> {
        let shallow = repo
            .shallow_commits()?
            .map(|commits| commits.iter().copied().collect())
            .unwrap_or_default();
        let mut history = Self {
            queue: std::collections::BinaryHeap::new(),
            seen: std::collections::HashSet::new(),
            queued: 0,
            shallow,
            tip,
            last: None,
        };
        history.push(repo, tip)?;
        Ok(history)
    }

    /// Whether any commit is left to hand out.
    pub(crate) fn more(&self) -> bool {
        !self.queue.is_empty()
    }

    /// The commit time of the next commit, or `None` when none is left.
    pub(crate) fn next_time(&self) -> Option<i64> {
        self.queue.peek().map(|queued| queued.time)
    }

    /// `id`'s commit time.
    pub(crate) fn time_of(
        repo: &gix::Repository,
        id: gix::ObjectId,
    ) -> std::result::Result<i64, Failure> {
        Ok(repo.find_commit(id)?.time()?.seconds)
    }

    fn push(
        &mut self,
        repo: &gix::Repository,
        id: gix::ObjectId,
    ) -> std::result::Result<(), Failure> {
        if !self.seen.insert(id) {
            return Ok(());
        }
        let time = Self::time_of(repo, id)?;
        self.queued += 1;
        self.queue.push(Queued {
            time,
            order: std::cmp::Reverse(self.queued),
            id,
        });
        Ok(())
    }

    /// The next commit, its parents queued in their order.
    ///
    /// Depends on: `parent_ids` listing the first parent first, and `summary`
    /// taking the subject as `git log --format=%s` does.
    pub(crate) fn next(
        &mut self,
        repo: &gix::Repository,
    ) -> Option<std::result::Result<Listed, Failure>> {
        let Queued { id, time, .. } = self.queue.pop()?;
        self.last = Some(id);
        Some(self.list(repo, id, time))
    }

    fn list(
        &mut self,
        repo: &gix::Repository,
        id: gix::ObjectId,
        time: i64,
    ) -> std::result::Result<Listed, Failure> {
        let commit = repo.find_commit(id)?;
        let subject = commit.message()?.summary().to_string();
        let mut parents = Vec::new();
        if !self.shallow.contains(&id) {
            parents.extend(commit.parent_ids().map(gix::Id::detach));
        }
        for parent in &parents {
            self.push(repo, *parent)?;
        }
        Ok(Listed {
            id,
            parents,
            subject,
            time,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Error, ErrorKind};

    use gix::error::ErrorExt;

    use super::unread;

    /// A `stat` counts a length in 32 bits, so a longer file keeps none, or it
    /// would never match the length its reader found.
    #[cfg(unix)]
    #[test]
    fn long_file_has_no_stat() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let dir = std::env::temp_dir().join(format!("vigia-long-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(args)
                .output()
                .expect("run git");
            assert!(out.status.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        for name in ["long", "short"] {
            std::fs::write(dir.join(name), "one\n").expect("write");
        }
        git(&["add", "-A"]);
        for (name, len) in [("long", (1 << 32) + 9), ("short", 9)] {
            // Sparse, and listed by its length alone, so no byte is read.
            std::fs::File::create(dir.join(name))
                .and_then(|file| file.set_len(len))
                .expect("grow");
        }
        let worktree = crate::Worktree::discover(&dir).expect("open");
        let found: Vec<(String, bool)> = worktree
            .changes()
            .expect("walk")
            .map(|change| change.expect("change"))
            .map(|change| (change.path.clone(), change.walked.is_some()))
            .collect();
        let expected = [("long".to_owned(), false), ("short".to_owned(), true)];
        std::fs::remove_dir_all(&dir).expect("remove");
        assert_eq!(found, expected);
    }

    #[test]
    fn read_errors() {
        let failed = || gix::error::message("the walk's read failed").raise();
        let mut changed = vec![
            Error::from(ErrorKind::PermissionDenied),
            Error::from(ErrorKind::InvalidData),
        ];
        // What Windows gives a file another process holds open without sharing.
        if cfg!(windows) {
            changed.push(Error::from_raw_os_error(32));
        }
        for open in changed {
            let kind = open.kind();
            assert_eq!(
                unread(failed(), Err(open)).ok(),
                Some(Some(())),
                "a file failing to open with {kind:?} does not list as changed"
            );
        }
        assert!(
            unread(failed(), Err(Error::from(ErrorKind::NotFound))).is_err(),
            "a file gone since the walk saw it lists as changed"
        );
        assert!(
            unread(failed(), Ok(())).is_err(),
            "a file that opens lists as changed for a failure elsewhere"
        );
    }
}

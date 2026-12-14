//! Every call `vigia-core` makes into `gix` for opening a repository, walking
//! its status, reading objects, and reading ignore rules and attributes. Each
//! function, here and in [`filter`], states what this crate depends on in the
//! call, so a `gix` upgrade is read against this module.

use std::path::{Path, PathBuf};

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};

use gix::bstr::{BString, ByteSlice};
use gix::status::plumbing::index_as_worktree::traits::{CompareBlobs, FastEq, ReadData};
use gix::status::plumbing::index_as_worktree_with_renames::{Entry, VisitEntry};

use crate::error::{Error, Result};

pub(crate) mod filter;
use filter::Filter;

/// Which status walk to take over the working tree.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Walk {
    /// As the threads finish, so the first change arrives first.
    Streamed,
    /// Buffered and in path order, without rename tracking.
    Sorted,
    /// With rename tracking, which sorts as well.
    Renames,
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

/// The working tree against the index: the status walk the frame streams.
///
/// Depends on: untracked files listed one by one, not collapsed to a folder;
/// `Sorting::ByPathCaseSensitive` giving path order, and rename tracking
/// sorting too; an `exclude,literal` pathspec keeping a path out of the walk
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
        // Sorts too, which is what makes `Sorted` the same order.
        .index_worktree_rewrites((walk == Walk::Renames).then(exact_rewrites))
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

/// Walks in flight, counted from spawn until the thread ends.
static LIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many status walk threads are running, including abandoned ones that
/// have not yet seen their stop flag.
#[doc(hidden)]
#[must_use]
pub fn live_walks() -> usize {
    LIVE.load(Ordering::SeqCst)
}

enum Sent {
    Item(Item),
    /// Last: how many folders the walk could not list, or why it failed.
    Done(Result<u32>),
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
                // Not caught: a panic here ends the process through the base hook.
                let out = run(tx, &flag);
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
    type Item = Result<Item>;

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
    type ContentChange = ();
    type SubmoduleStatus = gix::submodule::Status;

    fn visit_entry(&mut self, entry: Entry<'index, (), gix::submodule::Status>) {
        // A closed receiver has set the stop flag, which ends the walk.
        self.0.send(Sent::Item(entry.into())).ok();
    }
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
    type Output = ();

    fn compare_blobs<'a, 'b>(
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
        let stored = rela.to_str().ok().and_then(|name| {
            let content = std::fs::read(workdir.join(name)).ok()?;
            filter.convert_to_git(name, content).ok()
        });
        let same = stored.and_then(|stored| {
            gix::objs::compute_hash(entry.id.kind(), gix::object::Kind::Blob, &stored).ok()
        }) == Some(entry.id);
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
    let excludes_file = repo
        .config_snapshot()
        .trusted_path("core.excludesFile")
        .ok()
        .flatten()
        .or_else(|| {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| gix::path::env::home_dir().map(|home| home.join(".config")))
                .map(|config| config.join("git").join("ignore"))
        });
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
        if !self.shallow.contains(&id) {
            for parent in commit.parent_ids() {
                self.push(repo, parent.detach())?;
            }
        }
        Ok(Listed { id, subject, time })
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Error, ErrorKind};

    use gix::error::ErrorExt;

    use super::unread;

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

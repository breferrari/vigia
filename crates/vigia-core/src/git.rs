//! Every call `vigia-core` makes into `gix` for opening a repository and
//! walking its status. Each function states what this crate depends on in the
//! call, so a `gix` upgrade is read against this file.

use std::path::Path;

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};

use gix::bstr::BString;
use gix::status::plumbing::index_as_worktree::traits::{CompareBlobs, FastEq, ReadData};
use gix::status::plumbing::index_as_worktree_with_renames::{Entry, VisitEntry};

use crate::error::{Error, Result};
use crate::filter::Filter;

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
pub(crate) fn status_walk(
    status: &gix::Repository,
    walk: Walk,
    untracked: bool,
    folders: &[BString],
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
        .index_worktree_options_mut(|o| {
            o.sorting = (walk == Walk::Sorted).then_some(Sorting::ByPathCaseSensitive);
        })
        // Sorts too, which is what makes `Sorted` the same order.
        .index_worktree_rewrites((walk == Walk::Renames).then(exact_rewrites))
        .index_worktree_options_mut(|o| options = Some(*o));
    let options = options.expect("the closure runs");
    let index = status.index_or_empty().map_err(status_err)?;
    let submodule = gix::status::index_worktree::BuiltinSubmoduleStatus::new(
        status.clone().into_sync(),
        gix::status::Submodule::default(),
    )
    .map_err(status_err)?;
    // From the root, not the folder the pane started in, and literal, so a
    // folder named `*` or `a[b]` is only itself.
    let patterns: Vec<BString> = folders
        .iter()
        .map(|path| {
            let mut spec = BString::from(":(top,exclude,literal)");
            spec.extend_from_slice(path);
            spec
        })
        .collect();
    let compare = Aliased {
        repo: status.clone().into_sync(),
        index: index.clone(),
        filter: None,
    };
    let repo = status.clone().into_sync();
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
                let _live = Live;
                let done = tx.clone();
                let out = std::panic::catch_unwind(AssertUnwindSafe(|| run(tx, &flag)))
                    .unwrap_or_else(|panic| Err(Error::Status(panicked(&*panic).into())));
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
        match self.rx.recv().ok()? {
            Sent::Item(item) => Some(Ok(item)),
            Sent::Done(Ok(errors)) => {
                self.read_dir_errors = errors;
                None
            }
            Sent::Done(Err(e)) => Some(Err(e)),
        }
    }
}

impl Drop for Walking {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Decrements [`LIVE`] when the walk thread ends, by return or by panic.
struct Live;

impl Drop for Live {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

fn panicked(panic: &(dyn std::any::Any + Send)) -> String {
    let message = panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no message");
    format!("the status walk panicked: {message}")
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
    index: gix::worktree::Index,
    /// Built on the first unresolved label, once per worker.
    filter: Option<Filter>,
}

impl Clone for Aliased {
    fn clone(&self) -> Self {
        Self {
            repo: self.repo.clone(),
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
        let index = self.index.clone();
        let rela = entry.path(&index);
        let Some(workdir) = self.repo.work_dir().map(Path::to_owned) else {
            return Err(failed);
        };
        let Some(filter) = self.filter() else {
            return Err(failed);
        };
        if !filter.unresolved_at(rela, entry.mode) {
            return Err(failed);
        }
        let content = gix::path::from_bstr(rela)
            .ok()
            .and_then(|relative| std::fs::read(workdir.join(relative)).ok());
        let stored: Option<Vec<u8>> =
            content.and_then(|content| filter.convert_to_git(&rela.to_string(), content).ok());
        let same = stored.and_then(|stored| {
            gix::objs::compute_hash(entry.id.kind(), gix::object::Kind::Blob, &stored).ok()
        }) == Some(entry.id);
        Ok((!same).then_some(()))
    }
}

impl Aliased {
    fn filter(&mut self) -> Option<&mut Filter> {
        if self.filter.is_none() {
            self.filter = Filter::new(&self.repo.to_thread_local()).ok();
        }
        self.filter.as_mut()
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

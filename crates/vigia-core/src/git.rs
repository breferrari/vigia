//! Every call `vigia-core` makes into `gix` for opening a repository and
//! walking its status. Each function states what this crate depends on in the
//! call, so a `gix` upgrade is read against this file.

use std::path::Path;

use gix::bstr::BString;

use crate::error::{Error, Result};
use crate::worktree::Walk;

/// The repository holding `path`, searched upward as git does.
///
/// Depends on: a linked worktree opening with its own git dir and the shared
/// common dir, as `git rev-parse` reports them.
pub(crate) fn discover(path: impl AsRef<Path>) -> gix::Result<gix::Repository> {
    gix::discover(path)
}

/// The repository at `git_dir`, for a thread that holds no handle of its own.
///
/// Depends on: opening being cheap enough to do once per read off the frame.
pub(crate) fn open(git_dir: impl Into<std::path::PathBuf>) -> gix::Result<gix::Repository> {
    gix::open(git_dir)
}

/// The working tree against the index: the status walk the frame streams.
///
/// Depends on: untracked files listed one by one, not collapsed to a folder;
/// `Sorting::ByPathCaseSensitive` giving path order; exact rewrites pairing
/// only identical content; an `exclude,literal` pathspec keeping a path out of
/// the walk without failing it; and the iterator ending its walk when dropped.
pub(crate) fn status_walk(
    status: &gix::Repository,
    walk: Walk,
    untracked: bool,
    folders: &[BString],
    files: &[&BString],
) -> Result<gix::status::index_worktree::Iter> {
    use gix::status::plumbing::index_as_worktree_with_renames::Sorting;
    status
        .status(gix::progress::Discard)
        .map_err(|e| Error::Status(Box::new(e)))?
        // Collapsed would report a changed directory as one entry. A
        // monitor has to name the file that changed.
        .untracked_files(if untracked {
            gix::status::UntrackedFiles::Files
        } else {
            gix::status::UntrackedFiles::None
        })
        .index_worktree_options_mut(|options| {
            options.sorting = (walk == Walk::Sorted).then_some(Sorting::ByPathCaseSensitive);
        })
        // Sorts too, which is what makes `Sorted` the same order.
        .index_worktree_rewrites((walk == Walk::Renames).then(exact_rewrites))
        // From the root, not the folder the pane started in, and literal, so a
        // folder named `*` or `a[b]` is only itself.
        .into_index_worktree_iter(folders.iter().chain(files.iter().copied()).map(|path| {
            let mut spec = BString::from(":(top,exclude,literal)");
            spec.extend_from_slice(path);
            spec
        }))
        .map_err(|e| Error::Status(Box::new(e)))
}

/// How many folders the drained walk `iter` could not list.
///
/// Depends on: `read_dir_errors` counting each folder the dirwalk skipped,
/// available once the iterator is drained.
pub(crate) fn read_dir_errors(iter: &mut gix::status::index_worktree::Iter) -> u32 {
    iter.outcome_mut()
        .and_then(|out| out.index_worktree.dirwalk.as_ref())
        .map_or(0, |dirwalk| dirwalk.read_dir_errors)
}

/// The tree `tree` against `index`: the staged run's walk.
///
/// Depends on: the callback seeing each change once, and `TrackRenames::Given`
/// using exactly the rewrites passed.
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
pub(crate) fn exact_rewrites() -> gix::diff::Rewrites {
    gix::diff::Rewrites {
        percentage: None,
        ..gix::diff::Rewrites::default()
    }
}

/// `repo` with every `filter` section removed from its configuration.
///
/// Depends on: a status walk on this clone never running a filter driver, as
/// SPEC §6 rules them out.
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

//! How far a branch and its upstream have moved apart.

use crate::git;
use crate::worktree::Worktree;

/// The checked-out branch against its upstream, as `git rev-list --left-right
/// --count @{upstream}...HEAD` counts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drift {
    /// The branch, as [`Worktree::branch`] names it.
    pub branch: String,
    /// The commit `HEAD` pointed at.
    pub head: gix::ObjectId,
    /// The commit the upstream pointed at.
    pub upstream: gix::ObjectId,
    /// Commits on the branch and not on its upstream.
    pub ahead: u32,
    /// Commits on the upstream and not on the branch.
    pub behind: u32,
}

impl Drift {
    /// Counts with no commits behind them, for a test that only draws them.
    #[doc(hidden)]
    #[must_use]
    pub fn counted(branch: &str, ahead: u32, behind: u32) -> Self {
        Self {
            branch: branch.to_owned(),
            head: git::null_id(),
            upstream: git::null_id(),
            ahead,
            behind,
        }
    }

    /// Whether neither side has a commit the other lacks.
    #[must_use]
    pub const fn is_level(&self) -> bool {
        self.ahead == 0 && self.behind == 0
    }
}

impl Worktree {
    /// The commit the checked-out branch's upstream points at, as last fetched.
    /// `None` with no branch, no upstream, or an upstream that is gone. The
    /// repository's config is read again first when it changed.
    #[must_use]
    pub fn upstream_id(&self) -> Option<gix::ObjectId> {
        let [config, _] = self.filter_prints();
        self.follow_config(config);
        let repo = self.repo();
        let (name, _) = git::upstream(&repo)?;
        git::peeled(&repo, &name)
    }

    /// The checked-out branch against its upstream, or `None` where
    /// [`Worktree::upstream_id`] is. `last`'s counts are used again when neither
    /// commit moved. Can walk the whole history: not for the frame thread.
    #[must_use]
    pub fn drift(&self, last: Option<&Drift>) -> Option<Drift> {
        let branch = self.branch()?;
        let head = self.head_id()?;
        let upstream = self.upstream_id()?;
        let (ahead, behind) =
            match last.filter(|last| last.head == head && last.upstream == upstream) {
                Some(last) => (last.ahead, last.behind),
                None => git::ahead_behind(&self.repo(), head, upstream)?,
            };
        Some(Drift {
            branch,
            head,
            upstream,
            ahead,
            behind,
        })
    }
}

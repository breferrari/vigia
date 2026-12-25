//! How far a branch and its upstream have moved apart.

use crate::git;
use crate::others::capped;
use crate::worktree::Worktree;

/// The checked-out branch against its upstream, as `git rev-list --left-right
/// --count @{upstream}...HEAD` counts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drift {
    /// The branch, as [`Worktree::branch`] names it.
    #[doc(hidden)]
    pub branch: String,
    /// The commit `HEAD` pointed at.
    #[doc(hidden)]
    pub head: gix::ObjectId,
    /// The commit the upstream pointed at.
    #[doc(hidden)]
    pub upstream: gix::ObjectId,
    /// Commits on the branch and not on its upstream.
    pub ahead: u32,
    /// Commits on the upstream and not on the branch.
    pub behind: u32,
    shallow: bool,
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
            shallow: false,
        }
    }

    /// What the marks draw of it, `None` when it is level: the branch, then the
    /// commits ahead and behind, each up to one past [`crate::AHEAD_CAP`].
    #[must_use]
    pub fn drawn(&self) -> Option<(&str, u32, u32)> {
        (!self.is_level()).then(|| {
            (
                self.branch.as_str(),
                capped(self.ahead),
                capped(self.behind),
            )
        })
    }

    /// Whether it was counted on `branch`. A checkout moves the name on screen
    /// first, and a count taken before it is not that branch's.
    #[must_use]
    pub fn is_on(&self, branch: Option<&str>) -> bool {
        branch == Some(self.branch.as_str())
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
    pub(crate) fn upstream_id(&self) -> Option<gix::ObjectId> {
        let [config, _] = self.filter_prints();
        self.follow_config(config);
        let repo = self.repo();
        let (name, _) = git::upstream(&repo)?;
        git::peeled(&repo, &name)
    }

    /// The checked-out branch against its upstream, or `None` where
    /// `Worktree::upstream_id` is. `last`'s counts are used again when neither
    /// commit moved, except in a shallow clone, whose history can deepen under
    /// them. Can walk the whole history: not for the frame thread.
    #[must_use]
    pub fn drift(&self, last: Option<&Drift>) -> Option<Drift> {
        let branch = self.branch()?;
        let head = self.head_id()?;
        let upstream = self.upstream_id()?;
        let shallow = git::is_shallow(&self.repo());
        let same = |last: &&Drift| last.head == head && last.upstream == upstream;
        let whole = |last: &&Drift| !last.shallow && !shallow;
        let (ahead, behind) = match last.filter(same).filter(whole) {
            Some(last) => (last.ahead, last.behind),
            None => git::ahead_behind(&self.repo(), head, upstream).ok()?,
        };
        Some(Drift {
            branch,
            head,
            upstream,
            ahead,
            behind,
            shallow,
        })
    }
}

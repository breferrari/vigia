//! The worktree menu: the repository's worktrees, dropped from the header's name.
//! Its keys and presses take the history list's route.

/// The menu as one frame draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeMenu {
    /// Where the reader is inside it.
    pub caret: crate::positions::Caret,
}

//! `⇡2⇣1`: how far a branch is from its upstream.

use ratatui::style::Style;
use vigia_core::{AHEAD_CAP, Drift};

use crate::theme::Theme;

/// Commits the upstream does not have.
const AHEAD: char = '⇡';

/// Commits the branch does not have.
const BEHIND: char = '⇣';

/// The marks for one branch. Either half is empty at none.
pub(super) struct Marks {
    ahead: String,
    behind: String,
}

impl Marks {
    /// Both halves as one string.
    pub(super) fn text(&self) -> String {
        format!("{}{}", self.ahead, self.behind)
    }

    /// Each half with its ink, left to right.
    pub(super) fn parts(&self, theme: &Theme) -> [(&str, Style); 2] {
        [(&self.ahead, theme.added), (&self.behind, theme.kind)]
    }
}

/// The marks for `drift`, or `None` when it is level.
pub(super) fn drift_marks(drift: &Drift) -> Option<Marks> {
    let half = |mark: char, count: u32| match count {
        0 => String::new(),
        _ => format!("{mark}{}", capped(count)),
    };
    (!drift.is_level()).then(|| Marks {
        ahead: half(AHEAD, drift.ahead),
        behind: half(BEHIND, drift.behind),
    })
}

/// A count of commits, `99+` past [`AHEAD_CAP`].
pub(super) fn capped(count: u32) -> String {
    if count > AHEAD_CAP {
        format!("{AHEAD_CAP}+")
    } else {
        count.to_string()
    }
}

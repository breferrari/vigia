//! `⇡2⇣1`: how far a branch is from its upstream.

use ratatui::style::Style;
use vigia_core::{AHEAD_CAP, Drift};

use super::text::width_of;
use crate::theme::Theme;

/// Commits the upstream does not have.
const AHEAD: char = '⇡';

/// Commits the branch does not have.
const BEHIND: char = '⇣';

/// The marks for one branch. Either half is empty at none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Marks {
    ahead: String,
    behind: String,
}

impl Marks {
    /// Both halves as one string, empty where nothing is drawn.
    pub(super) fn text(&self) -> String {
        format!("{}{}", self.ahead, self.behind)
    }

    /// The columns [`Self::text`] takes.
    pub(super) fn width(&self) -> usize {
        width_of(&self.ahead) + width_of(&self.behind)
    }

    /// Each half with its ink, left to right.
    pub(super) fn parts(&self, theme: &Theme) -> [(&str, Style); 2] {
        [(&self.ahead, theme.added), (&self.behind, theme.kind)]
    }
}

/// The marks for `drift`: none when it is level or there is nothing to count.
pub(super) fn drift_marks(drift: Option<&Drift>) -> Marks {
    let half = |mark: char, count: u32| match count {
        0 => String::new(),
        _ => format!("{mark}{}", capped(count)),
    };
    drift.map_or_else(Marks::default, |drift| Marks {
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

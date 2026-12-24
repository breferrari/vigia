//! A file's changes and notes projected onto its length, and the scale the sparklines share.

use vigia_core::{FileDiff, Hunk, LineKind, Note, Rediff, SPARK_GROUPS, Side, Status};

/// Slices a file's length is divided into for the heat strip.
pub const HEAT_BUCKETS: usize = 48;

/// What a drawn sparkline bucket's height is divided by, one figure per rung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Scale(pub [u32; SPARK_GROUPS.len()]);

impl Scale {
    /// One figure at every grouping.
    pub const fn flat(figure: u32) -> Self {
        Self([figure; SPARK_GROUPS.len()])
    }

    /// `figure` scaled by each grouping, saturating.
    pub const fn spread(figure: u32) -> Self {
        let mut figures = [0; SPARK_GROUPS.len()];
        let mut at = 0;
        while at < SPARK_GROUPS.len() {
            figures[at] = figure.saturating_mul(SPARK_GROUPS[at] as u32);
            at += 1;
        }
        Self(figures)
    }

    /// The figure a bucket summing `group` source buckets is measured against.
    pub fn at(self, group: usize) -> u32 {
        SPARK_GROUPS
            .iter()
            .position(|named| *named == group)
            .map_or(self.0[0], |at| self.0[at])
    }
}

/// Changed lines falling in one slice of a file's length.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HeatBucket {
    /// Lines added inside this slice.
    pub added: u16,
    /// Lines removed from inside this slice.
    pub removed: u16,
}

impl HeatBucket {
    /// Changed lines of either kind.
    pub fn total(self) -> u32 {
        u32::from(self.added) + u32::from(self.removed)
    }
}

/// What one file's notes say about it. Ordered weakest to strongest, so
/// [`Self::worse`] is a `max` and the ordering itself is the precedence rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NoteMark {
    /// Drawn only for as long as the note's departure is.
    Resolved,
    /// Written, and the agent has not answered it.
    Waiting,
    /// The one state that waits on the reader rather than the agent.
    Replied,
}

impl NoteMark {
    fn of(note: &Note) -> Self {
        match (note.status, note.reply.is_some()) {
            (Status::Resolved, _) => Self::Resolved,
            (_, true) => Self::Replied,
            (_, false) => Self::Waiting,
        }
    }

    /// What a file holding two of them draws.
    #[must_use]
    pub fn worse(self, other: Self) -> Self {
        self.max(other)
    }
}

/// What the reader's notes on one file put on its row and on its heat strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileNotes {
    /// `None` where the file holds no note at all.
    pub mark: Option<NoteMark>,
    /// Which slices hold an unresolved one; presence and not state, per §11.1.
    pub at: [bool; HEAT_BUCKETS],
}

// By hand, since `Default` stops at arrays of 32.
impl Default for FileNotes {
    fn default() -> Self {
        Self {
            mark: None,
            at: [false; HEAT_BUCKETS],
        }
    }
}

/// What `notes` put on `diff`'s file. The **stored** line is used and not the pane's
/// placement: a line that moved moved by at most `NEAR` rows, one slice at any rung.
pub(super) fn notes_of(diff: &FileDiff, notes: &[&Note]) -> FileNotes {
    let mut held = FileNotes::default();
    for note in notes {
        let mark = NoteMark::of(note);
        held.mark = Some(held.mark.map_or(mark, |worst| worst.worse(mark)));
        // The strip answers where the outstanding conversation is, and this is not.
        if mark != NoteMark::Resolved
            && let Some(at) = slice_of(diff, note)
        {
            held.at[at] = true;
        }
    }
    held
}

/// The slice the line `note` is pinned to falls in. An old-side note is numbered by
/// the index and the strip is the working tree's, so it walks [`heat_of`]'s own.
/// The kind is part of the match: `positions` leaves `old` where it is on an
/// addition, so an addition carries the number of the index line it sits before.
fn slice_of(diff: &FileDiff, note: &Note) -> Option<usize> {
    let line = match note.side {
        Side::New => note.line,
        Side::Old => diff
            .hunks
            .iter()
            .flat_map(Hunk::positions)
            .find(|(old, _, line)| *old == note.line && line.kind == LineKind::Removed)
            .map(|(_, new, _)| new)?,
    };
    bucket_of(line, diff.lines)
}

/// Where a working-tree line sits, as a bucket index.
fn bucket_of(line: u32, lines: u32) -> Option<usize> {
    if lines == 0 {
        return None;
    }
    let zero_based = u64::from(line.saturating_sub(1));
    let index = (zero_based * HEAT_BUCKETS as u64) / u64::from(lines);
    Some((index as usize).min(HEAT_BUCKETS - 1))
}

/// Project a file's changed lines onto [`HEAT_BUCKETS`] slices of its length.
pub(super) fn heat_of(diff: &FileDiff) -> [HeatBucket; HEAT_BUCKETS] {
    let mut buckets = [HeatBucket::default(); HEAT_BUCKETS];
    if diff.lines == 0 {
        return buckets;
    }

    for hunk in &diff.hunks {
        for (_, new, line) in hunk.positions() {
            let Some(at) = bucket_of(new, diff.lines) else {
                continue;
            };
            match line.kind {
                LineKind::Context => {}
                LineKind::Added => buckets[at].added = buckets[at].added.saturating_add(1),
                LineKind::Removed => {
                    buckets[at].removed = buckets[at].removed.saturating_add(1);
                }
            }
        }
    }
    if (diff.lines as usize) < HEAT_BUCKETS {
        return sampled(&buckets, diff.lines as usize);
    }
    buckets
}

/// A worker that diffs the files of `workdir` a paint has no time for, and
/// projects each one's heat strip beside its diff.
#[must_use]
pub fn rediff_in(workdir: std::path::PathBuf, wake: impl Fn() + Send + 'static) -> Rediff {
    Rediff::start(workdir, |diff| Box::new(heat_of(diff)), wake)
}

/// A short file's map, redrawn so every slice shows the line under its middle.
///
/// With fewer lines than slices, placing each line at one slice leaves the
/// slices between two changed lines cool, so a solid change draws as dashes.
/// Spreading a line's count over the slices it covers instead gives some lines
/// two slices and some three, so a uniform change draws as alternating bands.
fn sampled(placed: &[HeatBucket; HEAT_BUCKETS], lines: usize) -> [HeatBucket; HEAT_BUCKETS] {
    // `placed` holds line `l` at the slice `bucket_of` gave it, and no two
    // lines share one while lines < slices.
    let at_line = |line: usize| placed[line * HEAT_BUCKETS / lines];
    std::array::from_fn(|slice| at_line((2 * slice + 1) * lines / (2 * HEAT_BUCKETS)))
}

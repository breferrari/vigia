//! One screenful, and nothing more than one screenful.

mod blocks;
mod collect;
mod heat;
mod list;
mod notes;
mod position;

use std::borrow::Cow;

use vigia_core::{Churn, HISTORY_BUCKETS, LineKind, LineRef, Origin, Recency, Side, Span};

pub use self::blocks::{Measure, block_rows, diff_rows, rows_in, rows_of, span_in};
pub(crate) use self::blocks::{extent, letter};
pub use self::collect::Near;
pub use self::heat::{FileNotes, HEAT_BUCKETS, HeatBucket, NoteMark, Scale, rediff_in};
pub use self::list::{ListRow, Slot, file_at, last_top, list_plan, list_rows_wanted};
pub use self::notes::{BOX_FRAME, BOX_ROWS, BoxPart, Marked, NoteLead, Noted, Placing, note_row};
pub use self::position::{Cut, Position};
pub(crate) use self::position::{rows_between, seek};
use crate::quote::Run;

/// One changed file, as everything a row about it needs to be drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// Repository-relative path.
    pub path: String,
    /// Which run this row belongs to.
    pub origin: Origin,
    /// Where the content came from, for a rename or a copy.
    pub from: Option<String>,
    /// One letter naming what happened.
    pub kind: char,
    /// Lines added and removed, or `None` when there is no line-level diff.
    pub churn: Option<(u32, u32)>,
    /// This file's churn over the glance window, oldest bucket first.
    pub spark: [u32; HISTORY_BUCKETS],
    /// How recently this file changed, which is what dims a settled row.
    pub recency: Recency,
    /// Whether the newest burst named this file, which is what carries the `●`.
    pub newest: bool,
    /// Where in this file the change is, as counts per slice of its length.
    pub heat: [HeatBucket; HEAT_BUCKETS],
    /// What the reader's notes on this file put on its row and its heat strip.
    pub notes: FileNotes,
}

/// What a row of the body is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// A changed file's heading, inside the diff stream.
    File(Box<FileEntry>),
    /// A hunk boundary, drawn as git's `@@ -a,b +c,d @@`.
    Hunk {
        /// First line covered on the index side.
        old_start: u32,
        /// Index-side lines covered.
        old_lines: u32,
        /// First line covered on the working-tree side.
        new_start: u32,
        /// Working-tree-side lines covered.
        new_lines: u32,
    },
    /// One line of content.
    Line {
        /// Added, removed or context.
        kind: LineKind,
        /// Line number on whichever side this line exists.
        number: u32,
        /// The text, already stripped of its line ending by the core.
        text: String,
        /// What each run of `text` means, covering it exactly.
        spans: Vec<Span>,
        /// Byte ranges of `text` that changed within the line, from
        /// [`vigia_core::Line::emph`]: the pair-aligned word-level diff the renderer
        /// draws as the hotter wash.
        emph: Vec<std::ops::Range<u32>>,
    },
    /// The tail of a [`Row::Line`] that did not fit, on the row below it.
    Wrap {
        /// The kind of the line this continues, for the wash, the bar and the
        /// ink on the continuation mark.
        kind: LineKind,
        /// The tail, from the split to the end of the line. Still the whole
        /// tail: past the cap it is the painter that clips it and marks it,
        /// which is `SPEC.md` §11.1's clipping rule reaching the lower row.
        text: String,
        /// [`Row::Line::spans`], re-based onto `text`.
        spans: Vec<Span>,
        /// [`Row::Line::emph`], re-based onto `text` and clipped to it.
        emph: Vec<std::ops::Range<u32>>,
        /// Columns of leading blank before the tail, so nested code keeps its
        /// block shape: Neovim's `'breakindent'`, capped at half the content
        /// width. `render::indent_of` is the rule.
        indent: usize,
    },
    /// Why a file has no lines under it.
    Reason(String),
    /// A changed image's size line, with the pictures hung under it. `SPEC.md`
    /// §11.1.
    Sized {
        /// The line itself.
        line: String,
        /// The file's index in the frame, for reading its sides.
        file: usize,
        /// Both sides, as the core read them.
        picture: vigia_core::Picture,
        /// What names the pictures, shared by all their rows.
        key: std::sync::Arc<crate::pictures::Key>,
        /// The pictures, once the shell has them built.
        ready: Option<crate::pictures::Ready>,
    },
    /// One display row of a changed image's pictures, under its size line. The
    /// scrollbar counts it.
    Picture {
        /// The file's index in the frame, for reading its sides when the line
        /// above is off screen.
        file: usize,
        /// Both sides, as the core read them.
        picture: vigia_core::Picture,
        /// What names the pictures, shared by all their rows.
        key: std::sync::Arc<crate::pictures::Key>,
        /// Which row of the pictures this is, from their top.
        part: u16,
        /// The pictures, once the shell has them built.
        ready: Option<crate::pictures::Ready>,
    },
    /// One display row of a reader's note, under the line it is pinned to or
    /// under the file's heading once that line is gone (`SPEC.md` §11.2 B21).
    /// A display row the scrollbar does not count.
    Note {
        /// The note this row belongs to, by id.
        id: String,
        /// What stands at the content origin.
        lead: NoteLead,
        /// This row's piece of the body or of the reply, already broken at the
        /// content width less the lead.
        text: String,
        /// What each run of `text` means, covering it exactly. Empty is the whole
        /// row in the lead's own ink, which is every answer that quoted nothing.
        runs: Vec<Run>,
        /// [`Row::Wrap`]'s indent, so wrapped code keeps its block shape.
        indent: usize,
        /// The note's state: every row's `▎` takes its ink, the last draws the word.
        state: Cow<'static, str>,
        /// Whether this is that last row.
        last: bool,
        /// Whether the whole row takes the dim weight, which is a note whose
        /// line was edited under it.
        faded: bool,
    },
    /// One display row of the note box, under the line it is being written for.
    Box {
        /// Which row of the box this is.
        part: BoxPart,
    },
    /// The blank row that closes a file's block.
    Gap,
}

impl Row {
    /// Whether this is a display row of the pictures `key` names.
    pub fn pictures(&self, key: &std::sync::Arc<crate::pictures::Key>) -> bool {
        matches!(self, Self::Picture { key: own, .. } if std::sync::Arc::ptr_eq(own, key))
    }

    /// Whether this row continues the line above rather than starting one.
    pub fn is_wrap(&self) -> bool {
        matches!(self, Self::Wrap { .. })
    }

    /// Whether this is no row of the diff's own: a continuation, a note row, a
    /// row of the box or a picture's.
    pub fn is_display(&self) -> bool {
        matches!(
            self,
            Self::Wrap { .. } | Self::Note { .. } | Self::Box { .. } | Self::Picture { .. }
        )
    }

    /// Whether this row carries text of its own: a note's edges draw its frame
    /// and its status word, and a box is a draft that is not a line yet.
    fn owns_text(&self) -> bool {
        !matches!(
            self,
            Self::Note {
                lead: NoteLead::Top | NoteLead::Bottom,
                ..
            } | Self::Box { .. }
        )
    }

    /// A file heading row.
    pub fn file(entry: FileEntry) -> Self {
        Self::File(Box::new(entry))
    }
}

/// Whether `row` is a later piece of the text `above` began. Apart from [`View`]
/// because the layout asks it while it is still building the rows.
fn continues(row: &Row, above: Option<&Row>) -> bool {
    if row.is_wrap() {
        return true;
    }
    // A note continues only itself, and neither field alone cuts the run: two
    // notes share a line, and the answer sits under the words inside one note.
    let (
        Row::Note { id, lead, .. },
        Some(Row::Note {
            id: over,
            lead: before,
            ..
        }),
    ) = (row, above)
    else {
        return false;
    };
    id == over && lead.voice().is_some() && lead.voice() == before.voice()
}

/// Where a note is pinned: what a press read off the row it landed on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchor {
    /// Repository-relative path of the file the line is in.
    pub path: String,
    /// Which side the line is numbered on.
    pub side: Side,
    /// Its number on that side.
    pub line: u32,
    /// Its whole text, which is what finds it again after an edit above moves
    /// the number.
    pub text: String,
    /// The first line, when a drag from the gutter covered more than this one.
    pub first: Option<LineRef>,
    /// The run the row was drawn in. A path in both runs draws the same line
    /// twice, so nothing else says which of them the reader pressed.
    pub origin: Origin,
}

/// Everything [`View::collect`] needs to know about where the screen is looking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Viewport {
    /// Where the diff's top row is, before resolving.
    pub position: Position,
    /// Whether [`Self::position`] was reached by scrolling rather than a jump.
    pub anchored: bool,
    /// Rows the diff region has, from [`crate::render::Body::diff`].
    pub diff_rows: usize,
    /// Columns the diff region's glyphs have, from
    /// [`crate::render::Body::diff`] less the inset and any scrollbar.
    pub width: usize,
    /// Whether a content line too wide for the pane continues on the row below.
    pub wrap: bool,
    /// First file the pinned list shows, before resolving.
    pub list_top: usize,
    /// Rows the pinned list has, from [`crate::render::Body::list`]. Zero on a
    /// pane too short for a region, which draws no list at all.
    pub list_rows: usize,
    /// Whether the list's window should follow the diff, or stay where a reader
    /// put it.
    pub list_follows: bool,
    /// Whether this frame needs the diff's total height.
    pub measured: bool,
    /// Whether [`Self::position`] was placed by follow and still wants its row.
    pub landing: bool,
    /// Whether this frame may parse for colour.
    pub highlight: bool,
    /// Whether the diff is pinned to the one file [`Self::position`] is inside.
    pub single: bool,
    /// The device cell a changed image's pictures are sized at, or `None` where
    /// it draws none.
    pub pictures: Option<crate::pictures::Cell>,
    /// A step up still owed: the top before it, and the steps above that top
    /// to open on. [`Self::position`] is already that many rows higher.
    pub rise: Option<(Position, usize)>,
    /// Rows of the screen a step down still owes below [`Self::position`].
    pub fall: usize,
    /// How the last frame cut the line [`Self::position`] is inside, or the one
    /// [`Self::rise`] left.
    pub cut: Option<Cut>,
    /// The largest line number to make the line-number column for, in place of the
    /// diff's own, where the text on screen is not to move.
    pub numbered: Option<u32>,
}

impl Default for Viewport {
    /// Hand written for one field, and only that field.
    fn default() -> Self {
        Self {
            position: Position::default(),
            anchored: false,
            diff_rows: 0,
            width: 0,
            wrap: false,
            list_top: 0,
            list_rows: 0,
            list_follows: false,
            measured: false,
            landing: false,
            highlight: true,
            single: false,
            pictures: None,
            rise: None,
            fall: 0,
            cut: None,
            numbered: None,
        }
    }
}

/// A screenful of rows, plus what the chrome needs to describe it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    /// A wrapped line's or a note's whole text, by the row its first piece sits on: the
    /// walk emits only the pieces that fit, so the rows cannot say what it was.
    pub whole: Vec<(usize, String)>,
    /// The rows to draw, top to bottom.
    pub rows: Vec<Row>,
    /// Digits reserved for line numbers on every content row, or zero for none.
    pub gutter: Option<usize>,
    /// The pinned file list, top to bottom, at most `Viewport::list_rows` long.
    pub list: Vec<ListRow>,
    /// How many files the pinned list's scrollbar treats as one screenful.
    pub list_span: usize,
    /// Whether this frame shows both runs, and therefore draws the run separators.
    pub grouped: bool,
    /// Which file the pinned list starts at, once the request was resolved
    /// against the files that exist and against where the diff is.
    pub list_top: usize,
    /// Rows the block the diff is inside contributes: heading, content, and the
    /// blank that closes it where one does.
    pub current_span: usize,
    /// Rows the whole diff is, every changed file counted, or zero while
    /// [`Self::counting`].
    pub total_rows: usize,
    /// What the whole run changed, or `None` while a changed file is unmeasured.
    /// On the view, since the chrome is built before this collect.
    pub churn: Option<Churn>,
    /// Whether changed files are still being counted, so there is no total.
    pub counting: bool,
    /// Whether a short count is under way, which the header does not name.
    pub(crate) brief: bool,
    /// What the last whole count gave, while a short one is under way. Drawn, and
    /// never given out as the total.
    pub(crate) held: Option<Whole>,
    /// The largest line number the line-number column was made for, where wrapped
    /// text depends on it.
    pub(crate) numbered: Option<u32>,
    /// Rows of the whole diff above this screen's top row.
    pub rows_above: usize,
    /// Rows of the screen the diff takes past [`Self::total_rows`]: its pictures'
    /// and those its wrapped lines add.
    pub added_total: usize,
    /// The same rows above the screen, beside [`Self::rows_above`].
    pub added_above: usize,
    /// Rows the diff region has.
    pub region: usize,
    /// Whether the region holds the diff whole.
    pub fits: bool,
    /// Changed files in the whole worktree, not just the visible ones.
    pub files: usize,
    /// Changed files the reader's `hide` pattern kept out of the walk. The header
    /// draws it, because a count of what can be seen says nothing about what
    /// cannot.
    pub hidden: usize,
    /// Where the top row actually came from, once the request was resolved
    /// against the files that exist and how tall they are.
    pub top: Position,
    /// See [`Self::steps`].
    steps: Vec<Position>,
    /// How [`Self::top`]'s line was cut.
    pub cut: Cut,
    /// The number of the line the screen opens inside, whose first row is
    /// above it.
    opens_in: Option<u32>,
    /// Where steps down ended in a file whose rows are not known yet.
    late: Option<Position>,
    /// What the scrollbar measured this diff by.
    pub measure: Measure,
    /// Whether this frame resolved the landing [`Viewport::landing`] asked for.
    pub landed: bool,
    /// Whether this frame drew the last row of the diff.
    pub ended: bool,
    /// Files this viewport asked the frame for, drawn or merely crossed.
    pub read: usize,
    /// [`FileEntry`] values built for the record rather than for a row.
    pub recorded: usize,
    /// Note rows built for this screen, which the window bounds: a note taller
    /// than the pane is counted whole and built only where the clamp keeps it.
    pub built: usize,
    /// The busiest bucket any tracked file holds, which every sparkline on this
    /// screen is drawn against.
    pub scale: Scale,
    /// The reader's notes, as this screen placed them.
    pub notes: Noted,
    /// The files on this screen whose diff a worker is still reading, by path
    /// and run. They have the rows of the last diff, or none before the first.
    pub stale: Vec<(String, Origin)>,
    /// The changed images just past this screen, nearest first.
    pub near: Vec<Near>,
}

/// What a whole count gave the header and the diff's bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Whole {
    pub(crate) churn: Churn,
    /// Rows of the screen above the top row, and in all: zero where the bar
    /// measured one file.
    pub(crate) above: usize,
    pub(crate) rows: usize,
}

impl View {
    /// The position of every row of the screen, in order: each is a step.
    pub fn steps(&self) -> &[Position] {
        &self.steps
    }

    /// How many distinct files this screen's diff region draws.
    pub fn shown_files(&self) -> usize {
        if self.rows.is_empty() {
            return 0;
        }
        let headings = self
            .rows
            .iter()
            .filter(|row| matches!(row, Row::File(_)))
            .count();
        if matches!(self.rows.first(), Some(Row::File(_))) {
            headings.max(1)
        } else {
            headings + 1
        }
    }

    /// What a note written from row `offset` would pin to: the line's own row, or the
    /// head of a continuation. `None` off a content row (a heading, a hunk header, a
    /// note row, a blank) and on every row of a screen no note can be written on.
    pub fn anchor_at(&self, offset: usize) -> Option<Anchor> {
        if !self.notes.writable
            || offset >= self.rows.len()
            || matches!(self.rows[offset], Row::Note { .. } | Row::Box { .. })
        {
            return None;
        }
        let head = self.head_of(offset);
        let (kind, number) = match &self.rows[head] {
            Row::Line { kind, number, .. } => (kind, *number),
            // Its first row is above the screen.
            Row::Wrap { kind, .. } => (kind, self.opens_in?),
            _ => return None,
        };
        let (path, origin) = self.notes.segment_at(head)?;
        Some(Anchor {
            path: path.to_owned(),
            side: Side::of(*kind),
            line: number,
            text: self.line_at(head),
            first: None,
            origin,
        })
    }

    /// What a note over rows `from..=to` would pin to, with the row its last line
    /// is on: each end moved inward to the nearest line row, so a drag that ends
    /// on a note's own rows still lands on code. The first line is `None` when
    /// both ends are one line.
    pub fn anchor_over(&self, from: usize, to: usize) -> Option<(usize, Anchor)> {
        let (from, to) = (from.min(to), from.max(to));
        let (last, mut anchor) = (from..=to)
            .rev()
            .find_map(|offset| Some((offset, self.anchor_at(offset)?)))?;
        // The screen may have moved under the drag, so the first line is looked
        // for inside the last line's hunk and never past it.
        let top = self.hunk_rows(last).map_or(last, |(top, _)| top);
        let (first, head) =
            (from.max(top)..=last).find_map(|offset| Some((offset, self.anchor_at(offset)?)))?;
        if self.head_of(first) != self.head_of(last) {
            anchor.first = Some(LineRef {
                side: head.side,
                line: head.line,
                text: head.text,
            });
        }
        Some((last, anchor))
    }

    /// The row `anchor`'s line is drawn on here: where its number still carries
    /// its text, or failing that the first row carrying its text in its file,
    /// since an edit above moves the number. `None` off this screen.
    pub fn offset_of(&self, anchor: &Anchor) -> Option<usize> {
        let same = |at: &Anchor| {
            at.path == anchor.path
                && at.origin == anchor.origin
                && at.side == anchor.side
                && at.text == anchor.text
        };
        let rows =
            || (0..self.rows.len()).filter_map(|offset| Some((offset, self.anchor_at(offset)?)));
        rows()
            .find(|(_, at)| same(at) && at.line == anchor.line)
            .or_else(|| rows().find(|(_, at)| same(at)))
            .map(|(offset, _)| self.head_of(offset))
    }

    /// The rows of the hunk row `offset` is in, from its first row to its last,
    /// or `None` off a hunk's rows. A note's range may not leave them.
    pub fn hunk_rows(&self, offset: usize) -> Option<(usize, usize)> {
        let inside = |row: &Row| matches!(row, Row::Line { .. }) || row.is_display();
        if !self.rows.get(offset).is_some_and(inside) {
            return None;
        }
        let top = (0..offset)
            .rev()
            .find(|&at| !inside(&self.rows[at]))
            .map_or(0, |at| at + 1);
        let bottom = (offset + 1..self.rows.len())
            .find(|&at| !inside(&self.rows[at]))
            .map_or(self.rows.len() - 1, |at| at - 1);
        Some((top, bottom))
    }

    /// The notes marked on the line row `offset` is on, by id.
    pub fn marked_at(&self, offset: usize) -> Vec<&str> {
        if offset >= self.rows.len() {
            return Vec::new();
        }
        let head = self.head_of(offset);
        self.notes
            .marked
            .iter()
            .filter(|mark| mark.row == head)
            .map(|mark| mark.id.as_str())
            .collect()
    }

    /// The note row `offset` is a row of, by id, and `None` on every other row.
    /// Not [`Self::marked_at`], which answers for the line a note hangs under.
    pub fn note_at(&self, offset: usize) -> Option<&str> {
        match self.rows.get(offset)? {
            Row::Note { id, .. } => Some(id.as_str()),
            _ => None,
        }
    }

    /// Whether a worker is still reading the diff of `path` in this run.
    #[must_use]
    pub fn is_stale(&self, path: &str, origin: Origin) -> bool {
        self.stale
            .iter()
            .any(|(held, run)| *run == origin && held == path)
    }

    /// The run's total to draw: its own, or the one held through a short count.
    pub(crate) fn drawn_churn(&self) -> Option<Churn> {
        self.churn.or(self.held.map(|held| held.churn))
    }

    /// The rows of the screen the whole diff takes, which the scrollbar measures:
    /// its own, those its wrapped lines add and its pictures'. The rows of a note
    /// are not counted, so where only they push the diff past the screen, the
    /// total is the region plus one.
    ///
    /// Zero, which draws no bar, while there is no total and none held.
    pub fn bar_total(&self) -> usize {
        if self.counting && self.total_rows == 0 {
            return self.held.map_or(0, |held| held.rows);
        }
        let rows = self.total_rows + self.added_total;
        if self.fits {
            rows.min(self.region)
        } else {
            rows.max(self.region + 1)
        }
    }

    /// [`Self::bar_total`]'s rows above the screen. The bar reaches its end only
    /// where the diff does.
    pub fn bar_above(&self) -> usize {
        if let Some(held) = self.held.filter(|_| self.total_rows == 0) {
            return held.above;
        }
        let travel = self.bar_total().saturating_sub(self.region);
        if self.ended {
            return travel;
        }
        (self.rows_above + self.added_above).min(travel.saturating_sub(1))
    }

    /// Rows of the diff this screen holds, the one it opens inside counted. A
    /// test seam.
    #[doc(hidden)]
    pub fn shown(&self) -> usize {
        let opens_inside = self.rows.first().is_some_and(Row::is_wrap);
        self.rows.iter().filter(|row| !row.is_display()).count() + usize::from(opens_inside)
    }

    /// Whether `span` resolves to any line, which a standing wash asks every frame.
    pub fn resolves(&self, span: (usize, usize)) -> bool {
        let last = self.rows.len().checked_sub(1);
        last.is_some_and(|last| span.0 <= last)
    }

    /// The lines the rows `span` covers, inclusive: §11.2 B20's own strings, so a
    /// clipped line arrives whole and a note spanning rows arrives once.
    pub fn lines_in(&self, span: (usize, usize)) -> Option<Vec<String>> {
        let (from, to) = span;
        let last = self.rows.len().checked_sub(1)?;
        if from > last {
            return None;
        }
        let mut out: Vec<String> = Vec::new();
        let mut taken: Option<usize> = None;
        for at in from..=to.min(last) {
            // The edges carry the frame and the status word, not what the reader
            // wrote. Runs are contiguous, so the last head taken is enough.
            let Some(head) = self.text_head_of(at) else {
                continue;
            };
            if taken == Some(head) {
                continue;
            }
            taken = Some(head);
            out.push(self.line_at(head));
        }
        Some(out)
    }

    /// The row whose text `at` is part of, `None` where it is part of none. Not
    /// [`Self::head_of`], which answers which diff line a row hangs under.
    fn text_head_of(&self, at: usize) -> Option<usize> {
        if !self.rows.get(at)?.owns_text() {
            return None;
        }
        let mut head = at;
        while head > 0 && continues(&self.rows[head], self.rows.get(head - 1)) {
            head -= 1;
        }
        Some(head)
    }

    /// The row a display row belongs to; none only above a scrolled head.
    pub(crate) fn head_of(&self, at: usize) -> usize {
        self.rows[..=at]
            .iter()
            .rposition(|row| !row.is_display())
            .unwrap_or(0)
    }

    /// One logical line: the walk's record where wrapping cut it, the row otherwise.
    fn line_at(&self, head: usize) -> String {
        if let Some((_, whole)) = self.whole.iter().find(|(row, _)| *row == head) {
            return whole.clone();
        }
        match &self.rows[head] {
            Row::Line { text, .. } | Row::Wrap { text, .. } => text.clone(),
            // The path and not the drawn label, which elides.
            Row::File(entry) => entry.path.clone(),
            Row::Hunk {
                old_start,
                old_lines,
                new_start,
                new_lines,
            } => {
                // The painter's own speller, which drops the `,1` git drops: spelled
                // the other way it is a header naming a different line.
                format!(
                    "@@ -{} +{} @@",
                    crate::render::span(*old_start, *old_lines),
                    crate::render::span(*new_start, *new_lines)
                )
            }
            Row::Reason(reason) | Row::Sized { line: reason, .. } => reason.clone(),
            Row::Picture { .. } => String::new(),
            Row::Note { text, .. } => text.clone(),
            // A draft is not a line of anything yet.
            Row::Box { .. } | Row::Gap => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    //! The heat projection, the follow landing and the box's own wrap, tested
    //! as the arithmetic they are.

    use vigia_core::{ChangeKind, FileDiff, Freshness, Hunk, ImageSide, Line, Picture};

    use super::blocks::{file_size, landing_of, size_line};
    use super::heat::heat_of;
    use super::notes::{BoxPin, Pin, answer_of, box_rows, caret_in, prose_pieces};
    use super::*;

    /// A box holding `lines` with the caret at `cursor`, placed on row zero.
    fn boxed(lines: &[&str], cursor: (usize, usize)) -> BoxPin {
        BoxPin {
            row: 0,
            marks: true,
            from: None,
            label: "src/watch.rs:5".to_owned(),
            to: None,
            choice: false,
            enter: crate::notes::Enter::Sends,
            lines: lines.iter().map(|line| (*line).to_owned()).collect(),
            cursor,
        }
    }

    /// The body rows `pin` draws at `content` columns, and which one holds the
    /// caret.
    fn body_of(pin: &BoxPin, content: usize) -> (Vec<String>, Option<usize>) {
        let mut text = Vec::new();
        let mut caret = None;
        for row in box_rows(pin, content).0 {
            if let Row::Box {
                part:
                    BoxPart::Body {
                        text: piece,
                        caret: column,
                    },
            } = row
            {
                if column.is_some() {
                    caret = Some(text.len());
                }
                text.push(piece);
            }
        }
        (text, caret)
    }

    #[test]
    fn the_box_draws_its_cap_and_no_more_wherever_the_caret_sits() {
        // The rows below the caret are what a cap off by one adds, so a caret
        // at the end of the text cannot tell the two apart: there is nothing
        // under it left to draw.
        let lines = ["one", "two", "three", "four", "five", "six"];
        for (cursor, at) in [
            ((0, 0), Some(0)),
            ((2, 0), Some(2)),
            ((5, 3), Some(BOX_ROWS - 1)),
        ] {
            let (body, caret) = body_of(&boxed(&lines, cursor), 40);
            assert_eq!(
                body.len(),
                BOX_ROWS,
                "a caret at {cursor:?} drew {} body rows rather than the cap",
                body.len()
            );
            assert_eq!(
                caret, at,
                "the caret's row moved for a cursor at {cursor:?}"
            );
        }
    }

    #[test]
    fn the_caret_stands_inside_a_row_wherever_a_break_dropped_a_blank() {
        // A break drops the blanks it broke on, so a caret among them belongs
        // to no piece: it takes the head of the next row rather than a column
        // off the end of the row before, where no cell would draw it.
        let content = "aaaa  bbbb";
        let pieces = prose_pieces(content, 4);
        assert_eq!(pieces, vec![0..4, 6..10], "the fixture does not break here");
        assert_eq!(caret_in(content, &pieces, 4, 4), (1, 0));
        assert_eq!(caret_in(content, &pieces, 5, 4), (1, 0));
        assert_eq!(caret_in(content, &pieces, 6, 4), (1, 0));
        // And inside a piece it is where the characters put it.
        assert_eq!(caret_in(content, &pieces, 2, 4), (0, 2));
        assert_eq!(caret_in(content, &pieces, 8, 4), (1, 2));
        // Past the end of a piece that fills its row it takes the row after,
        // which is the row the caller makes when none follows.
        assert_eq!(caret_in("aaaa", &prose_pieces("aaaa", 4), 4, 4), (1, 0));
    }

    fn line(kind: LineKind) -> Line {
        Line {
            kind,
            text: String::new(),
            emph: Vec::new(),
        }
    }

    /// A diff of `lines` total, carrying `hunks`.
    fn diff(lines: u32, hunks: Vec<Hunk>) -> FileDiff {
        FileDiff {
            path: "src/lib.rs".to_owned(),
            binary: false,
            unreadable: None,
            hunks,
            added: 0,
            removed: 0,
            lines,
            first_line: None,
            bytes: 0,
            picture: None,
            freshness: Freshness::Current,
        }
    }

    fn image(format: vigia_core::Format, width: u32, height: u32, bytes: u64) -> ImageSide {
        ImageSide {
            format,
            width,
            height,
            bytes,
            stamp: 0,
        }
    }

    #[test]
    fn size_line_shapes() {
        use vigia_core::Format::{Jpeg, Png};
        let line = |before, after| size_line(&Picture { before, after }).expect("a side");
        let old = image(Png, 1242, 2688, 748_544);
        assert_eq!(
            line(Some(old), Some(image(Png, 1242, 2688, 765_952))),
            "PNG 1242×2688 · 731 KiB → 748 KiB"
        );
        assert_eq!(
            line(Some(old), Some(image(Png, 1179, 2556, 748_544))),
            "PNG 1242×2688 → 1179×2556 · 731 KiB"
        );
        assert_eq!(
            line(Some(old), Some(image(Jpeg, 1242, 2688, 2_200_000))),
            "PNG 1242×2688 → JPEG 1242×2688 · 731 KiB → 2.1 MiB"
        );
        assert_eq!(
            line(None, Some(image(Png, 16, 12, 900))),
            "PNG 16×12 · 900 B"
        );
        assert_eq!(line(Some(old), None), "PNG 1242×2688 · 731 KiB");
        assert_eq!(
            line(Some(old), Some(image(Png, 1242, 2688, 748_600))),
            "PNG 1242×2688 · 748544 B → 748600 B"
        );
    }

    #[test]
    fn file_size_units() {
        assert_eq!(file_size(1023), "1023 B");
        assert_eq!(file_size(1024), "1 KiB");
        assert_eq!(file_size(1_048_000), "1023 KiB");
        assert_eq!(file_size(1_048_100), "1.0 MiB");
        assert_eq!(file_size(2_200_000), "2.1 MiB");
    }

    /// A hunk starting at working-tree line `new_start` with these line kinds.
    fn hunk(new_start: u32, kinds: &[LineKind]) -> Hunk {
        Hunk {
            old_start: 1,
            old_lines: kinds.len() as u32,
            new_start,
            new_lines: kinds.len() as u32,
            lines: kinds.iter().copied().map(line).collect(),
            digested: Default::default(),
        }
    }

    fn touched(buckets: &[HeatBucket; HEAT_BUCKETS]) -> Vec<usize> {
        buckets
            .iter()
            .enumerate()
            .filter(|(_, bucket)| bucket.total() > 0)
            .map(|(at, _)| at)
            .collect()
    }

    /// A hundred and twenty lines over [`HEAT_BUCKETS`] slices puts line 1 in the first
    /// and line 61 exactly halfway, whatever the source resolution is.
    #[test]
    fn a_hunk_lands_in_the_buckets_its_lines_fall_in() {
        let map = heat_of(&diff(
            120,
            vec![
                hunk(1, &[LineKind::Added]),
                hunk(61, &[LineKind::Added, LineKind::Added]),
            ],
        ));

        let middle = HEAT_BUCKETS / 2;
        assert_eq!(touched(&map), vec![0, middle]);
        assert_eq!(map[0].added, 1);
        assert_eq!(map[middle].added, 2);
    }

    /// The last line of the file is the last bucket and never one past it.
    #[test]
    fn a_hunk_at_the_end_of_the_file_lands_in_the_last_bucket_and_not_past_it() {
        let map = heat_of(&diff(120, vec![hunk(120, &[LineKind::Added])]));

        assert_eq!(touched(&map), vec![HEAT_BUCKETS - 1]);
    }

    /// A removal at the very end is numbered one past the last line that still
    /// exists. It happened in the file rather than after it, so it is clamped
    /// into the last bucket rather than dropped.
    #[test]
    fn a_removal_past_the_last_line_is_clamped_into_the_file() {
        let map = heat_of(&diff(120, vec![hunk(121, &[LineKind::Removed])]));

        assert_eq!(touched(&map), vec![HEAT_BUCKETS - 1]);
        assert_eq!(map[HEAT_BUCKETS - 1].removed, 1);
    }

    /// Both kinds in one slice, which is the case `SPEC.md` §5.1 left unruled
    /// and which the renderer draws as [`crate::Heat::Mixed`].
    #[test]
    fn a_bucket_holding_both_kinds_records_both() {
        let map = heat_of(&diff(
            120,
            vec![hunk(1, &[LineKind::Added, LineKind::Removed])],
        ));

        assert_eq!(
            touched(&map),
            vec![0],
            "the two changes did not share a slice"
        );
        assert_eq!(map[0].added, 1);
        assert_eq!(map[0].removed, 1);
    }

    /// A removed line occupies no working-tree row, so the line drawn after it
    /// sits at the same number. Advancing on a removal would drift every mark
    /// after the first deletion in the file.
    #[test]
    fn a_removal_does_not_advance_the_working_tree_position() {
        // One line per bucket, so a drift of one row is a drift of one bucket
        // and is visible.
        let map = heat_of(&diff(
            HEAT_BUCKETS as u32,
            vec![hunk(
                1,
                &[LineKind::Removed, LineKind::Removed, LineKind::Added],
            )],
        ));

        assert_eq!(
            touched(&map),
            vec![0],
            "the addition drifted away from the removals above it"
        );
        assert_eq!(map[0].removed, 2);
        assert_eq!(map[0].added, 1);
    }

    /// Fewer lines than buckets: a wholly changed file fills the strip rather
    /// than drawing at the left edge or as dashes.
    #[test]
    fn a_file_shorter_than_the_bucket_count_still_projects() {
        let map = heat_of(&diff(
            3,
            vec![
                hunk(1, &[LineKind::Added]),
                hunk(2, &[LineKind::Added]),
                hunk(3, &[LineKind::Added]),
            ],
        ));

        assert_eq!(touched(&map), (0..HEAT_BUCKETS).collect::<Vec<_>>());
    }

    /// Swept over every short length and every run in it: changed lines that
    /// touch draw slices that touch.
    #[test]
    fn short_run_stays_solid() {
        for lines in 1..HEAT_BUCKETS as u32 {
            for first in 1..=lines {
                for last in first..=lines {
                    let kinds = vec![LineKind::Added; (last - first + 1) as usize];
                    let at = touched(&heat_of(&diff(lines, vec![hunk(first, &kinds)])));
                    // Each drawn slice's middle lies inside the run, in lines.
                    let (b, l) = (HEAT_BUCKETS, lines as usize);
                    let (first, last) = (first as usize, last as usize);
                    let inside = |s: usize| {
                        (2 * s + 1) * l >= 2 * b * (first - 1) && (2 * s + 1) * l < 2 * b * last
                    };
                    assert!(
                        !at.is_empty()
                            && at.array_windows().all(|[a, b]| *b == a + 1)
                            && at.iter().all(|&s| inside(s)),
                        "lines {first}..={last} of {lines} drew slices {at:?}"
                    );
                }
            }
        }
    }

    /// A uniformly changed short file draws one band, not alternating ones.
    #[test]
    fn short_uniform_one_band() {
        for lines in 1..HEAT_BUCKETS as u32 {
            let kinds = vec![LineKind::Added; lines as usize];
            let map = heat_of(&diff(lines, vec![hunk(1, &kinds)]));
            assert!(
                map.iter().all(|bucket| bucket.total() == map[0].total()),
                "a wholly changed {lines}-line file drew {:?}",
                map.iter().map(|bucket| bucket.total()).collect::<Vec<_>>()
            );
        }
    }

    /// A file with no working-tree side has nowhere to place anything. That is a
    /// removal, a binary file and a conflict, and it must be empty rather than
    /// collapsed into bucket zero.
    #[test]
    fn a_file_with_no_lines_is_all_cool() {
        let map = heat_of(&diff(0, vec![hunk(1, &[LineKind::Removed])]));

        assert!(touched(&map).is_empty());
    }

    #[test]
    fn a_file_with_no_hunks_is_all_cool() {
        assert!(touched(&heat_of(&diff(100, Vec::new()))).is_empty());
    }

    /// Context lines advance the position and are not change. A hunk is mostly
    /// context, so counting it would paint every strip solid.
    #[test]
    fn context_moves_the_position_without_marking_anything() {
        let map = heat_of(&diff(
            120,
            vec![hunk(
                1,
                &[
                    LineKind::Context,
                    LineKind::Context,
                    LineKind::Context,
                    LineKind::Context,
                    LineKind::Context,
                    LineKind::Context,
                    LineKind::Context,
                    LineKind::Context,
                    LineKind::Context,
                    LineKind::Context,
                    LineKind::Added,
                ],
            )],
        ));

        assert_eq!(
            touched(&map),
            vec![HEAT_BUCKETS / 12],
            "the addition is on line 11, which is a twelfth of the way into a \
             120-line file"
        );
    }

    /// Line kinds for a hunk of `context` unchanged lines around `changed`
    /// changed ones, which is the shape every hunk a diff produces has.
    fn kinds(context: usize, changed: usize) -> Vec<LineKind> {
        let mut lines = vec![LineKind::Context; context];
        lines.extend(std::iter::repeat_n(LineKind::Removed, changed));
        lines
    }

    /// A file of three hunks whose middle one is by far the busiest.
    fn three_hunks() -> FileDiff {
        diff(
            400,
            vec![
                hunk(10, &kinds(6, 2)),
                hunk(100, &kinds(6, 10)),
                hunk(300, &kinds(6, 2)),
            ],
        )
    }

    #[test]
    fn the_busiest_hunk_is_where_a_tall_file_lands() {
        assert_eq!(
            landing_of(&ChangeKind::Modified, &three_hunks(), 8, None),
            10,
            "the landing is not the second hunk's header row"
        );
    }

    /// [`three_hunks`] with every line long enough to wrap at a narrow content.
    fn three_hunks_wide() -> FileDiff {
        let mut diff = three_hunks();
        for hunk in &mut diff.hunks {
            for line in &mut hunk.lines {
                line.text = "x".repeat(60);
            }
        }
        diff
    }

    #[test]
    fn a_content_of_nothing_is_not_a_content_of_one() {
        // The floor `View::collect` hands this can saturate to zero, because it is the
        // pane's width less the widest gutter a `u32` line number can need, which is
        // thirteen columns.
        let none = landing_of(&ChangeKind::Modified, &three_hunks_wide(), 8, None);
        assert_eq!(
            landing_of(&ChangeKind::Modified, &three_hunks_wide(), 8, Some(0)),
            none,
            "a pane with no room for text was read as a pane one column wide"
        );
        assert_ne!(
            landing_of(&ChangeKind::Modified, &three_hunks_wide(), 8, Some(1)),
            none,
            "a content of one column gave the same answer as no wrapping at all, \
             so this comparison cannot tell the two apart"
        );
    }

    #[test]
    fn a_wrapped_pane_follows_only_a_change_it_can_show() {
        // The budget is measured, not halved, which is what removing the wrap cap
        // forced: with a cap of two rows a change at logical offset `d` sat at display
        // row at most `2d`, and halving `height` was an exact guarantee for nothing.

        // A file whose lines do not wrap is followed exactly as it is unwrapped.
        // The halving failed this, and it is the common case: `w` is global, so a
        // reader with it on is in this state for every file that fits.
        let plain = landing_of(&ChangeKind::Modified, &three_hunks(), 8, None);
        assert!(
            plain > 0,
            "the fixture declines even unwrapped, so this compares two refusals"
        );
        assert_eq!(
            landing_of(&ChangeKind::Modified, &three_hunks(), 8, Some(200)),
            plain,
            "a file whose lines all fit was followed differently with wrapping on"
        );

        // And a file whose lines do wrap pushes the change further down the pane,
        // so a landing the same height honoured is withdrawn once it cannot be
        // guaranteed drawn.
        assert_eq!(
            landing_of(&ChangeKind::Modified, &three_hunks_wide(), 8, Some(20)),
            0,
            "a pane that cannot guarantee the change is drawn from the landing \
             moved the reader off the heading anyway"
        );

        // The other end of the same rule: a change guaranteed drawn from the heading
        // unwrapped can be below the fold once its lines take three rows each, and then
        // the pane does move to it.
        let tall = 24;
        assert_eq!(
            landing_of(&ChangeKind::Modified, &three_hunks(), tall, None),
            0,
            "the fixture draws its change from the heading at {tall} rows, so the \
             wrapped answer below is not a comparison"
        );
        assert!(
            landing_of(&ChangeKind::Modified, &three_hunks_wide(), tall, Some(20)) > 0,
            "a change drawn from the heading unwrapped is below the fold once \
             every line takes three rows, and the pane did not move to it"
        );
    }

    #[test]
    fn a_hunk_is_measured_by_what_changed_rather_than_by_how_tall_it_is() {
        // A hunk is mostly context, so a rule that counted rows would land on whichever
        // hunk was longest and call a wall of unchanged lines the busiest thing in the
        // file.
        let tall_and_quiet = diff(400, vec![hunk(10, &kinds(40, 1)), hunk(200, &kinds(6, 9))]);

        assert_eq!(
            landing_of(&ChangeKind::Modified, &tall_and_quiet, 8, None),
            43,
            "the landing followed the tallest hunk rather than the busiest"
        );
    }

    #[test]
    fn a_tie_lands_on_the_earlier_hunk() {
        // A reader scrolls forward more readily than back, and an arbitrary
        // winner would move the pane between two frames of one unchanged file.
        let even = diff(
            400,
            vec![
                hunk(10, &kinds(6, 1)),
                hunk(100, &kinds(6, 4)),
                hunk(300, &kinds(6, 4)),
            ],
        );

        assert_eq!(landing_of(&ChangeKind::Modified, &even, 8, None), 9);
    }

    #[test]
    fn a_busiest_hunk_already_on_screen_keeps_the_heading() {
        // Both sides of the edge, because "already drawn" is what decides
        // whether the heading is worth spending and an off-by-one here is a
        // heading lost for nothing.
        let file = three_hunks();

        assert_eq!(landing_of(&ChangeKind::Modified, &file, 18, None), 0);
        assert_eq!(landing_of(&ChangeKind::Modified, &file, 17, None), 10);
    }

    #[test]
    fn a_hunk_header_with_no_content_under_it_is_not_a_change_on_screen() {
        let file = three_hunks();

        for height in 11..=17 {
            assert_eq!(
                landing_of(&ChangeKind::Modified, &file, height, None),
                10,
                "a {height}-row region draws the busiest hunk's header and none \
                 of what it changed, and the heading was kept anyway"
            );
        }
    }

    #[test]
    fn a_pane_too_short_to_draw_the_change_keeps_the_heading() {
        // The second half of the rule: a landing is worth the heading only when the
        // change is drawn *from the landing*.
        let file = three_hunks();

        for height in 1..=7 {
            assert_eq!(
                landing_of(&ChangeKind::Modified, &file, height, None),
                0,
                "a {height}-row region cannot draw the change from the landing, \
                 so the landing costs the heading and buys nothing"
            );
        }
        // And one row further up it is worth it again: the header and its six
        // context lines fit in seven, so the eighth row is the first removal.
        assert_eq!(landing_of(&ChangeKind::Modified, &file, 8, None), 10);
    }

    #[test]
    fn an_addition_counts_the_same_as_a_removal_when_the_busiest_is_picked() {
        // Every other case here is decided by removals, so `!= Context` and
        // `== Removed` are the same rule over this battery and the second one
        // survives. What a reader watches an agent do is mostly *writing*.
        let mut added = vec![LineKind::Context; 3];
        added.extend(std::iter::repeat_n(LineKind::Added, 9));
        let file = diff(400, vec![hunk(10, &kinds(6, 2)), hunk(200, &added)]);

        // At the heights that tell the busiest hunk from the heading.
        assert_eq!(
            landing_of(&ChangeKind::Modified, &file, 14, None),
            10,
            "the busiest hunk is nine additions and the landing went elsewhere"
        );
        assert_eq!(
            landing_of(&ChangeKind::Modified, &file, 15, None),
            0,
            "the ninth addition is drawn from the heading and the heading was \
             spent anyway"
        );
    }

    #[test]
    fn a_note_block_has_no_hunk_to_land_on() {
        // A conflict, a type change and a binary file draw a heading and one
        // line saying why. There is nowhere to land and `span_of` gives them two
        // rows, so a landing computed from hunks would point past the block.
        assert_eq!(
            landing_of(&ChangeKind::Modified, &three_hunks(), 8, None),
            10
        );

        assert_eq!(
            landing_of(&ChangeKind::Conflict, &three_hunks(), 8, None),
            0
        );
        // A real binary diff carries no hunks either, so it reaches the same
        // answer by the ordinary route. Pinned so that stays true.
        let mut binary = three_hunks();
        binary.binary = true;
        binary.hunks.clear();
        assert_eq!(landing_of(&ChangeKind::Modified, &binary, 8, None), 0);
    }

    #[test]
    fn a_file_with_no_hunks_has_nowhere_to_land() {
        assert_eq!(
            landing_of(&ChangeKind::Modified, &diff(400, Vec::new()), 1, None),
            0
        );
    }

    /// Every shape a note draws in: boxed and bar bodies of three lengths,
    /// with and without an answer, resolved and not, and the two answers with
    /// no rows of their own.
    fn every_pin() -> Vec<Pin> {
        let long = "a note long enough to wrap at every width this walks, several \
                    times over, with more words than one row of forty holds";
        let answer = "words before\n```rust\nfn a() {}\nfn b() { let value = 1; }\n```\n\
                      and words after, more than one row of them at forty columns";
        let mut out = Vec::new();
        for resolved in [false, true] {
            for reply in [None, Some(answer), Some(""), Some("```\n```")] {
                for body in ["", "short", long] {
                    out.push(Pin {
                        row: 0,
                        id: "n".to_owned(),
                        path: "src/a.rs".to_owned(),
                        body: body.to_owned(),
                        reply: reply.map(answer_of),
                        word: "sent".into(),
                        faded: false,
                        marks: true,
                        from: None,
                        resolved,
                    });
                }
            }
        }
        out
    }

    #[test]
    fn count_matches_build() {
        for pin in every_pin() {
            for content in [0, 6, 9, 12, 20, 40, 80] {
                let sections = pin.sections(content);
                let built = pin.rows_in(content, &sections, 0, usize::MAX, None);
                let shape = format!(
                    "resolved {} reply {:?} body {:?} at {content} columns",
                    pin.resolved,
                    pin.reply.as_ref().map(|reply| reply.text.as_str()),
                    pin.body
                );
                assert_eq!(
                    pin.count(content),
                    built.len(),
                    "the count and the build disagree: {shape}"
                );
                assert!(!built.is_empty(), "a note drew no row at all: {shape}");
                // And every window of it is the same rows the whole build holds.
                for skip in 0..built.len() {
                    for take in [1, 2, built.len()] {
                        let window = pin.rows_in(content, &sections, skip, take, None);
                        let whole: Vec<Row> = built.iter().skip(skip).take(take).cloned().collect();
                        assert_eq!(window, whole, "window {skip}+{take} differs: {shape}");
                    }
                }
            }
        }
    }
}

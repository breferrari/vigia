//! What a row of the diff is: the line a pointer or a selection is over, and the notes on it.

use vigia_core::{LineRef, Side};

use super::{Anchor, Row, View, continues};

impl View {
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

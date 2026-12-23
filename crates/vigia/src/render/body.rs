//! The diff: file rows, hunks, content lines and pictures.

use std::borrow::Cow;

use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use vigia_core::{Class, HISTORY_BUCKETS, LineKind, Origin, Recency, Span};

use super::Painter;
use super::layout::{SIGIL_GAP, SIGIL_WIDTH, content_span, line_origin, margins_of};
use super::list::{
    Columns, HEAT_SLICE, SPARK_RUNGS, counts_of, counts_width, heat_at, spark_cells, spark_of,
};
use super::notes::{Mark, NOTE_ICON, RESOLVED_ICON};
use super::scrollbar::past;
use super::text::{WRAPPED, elide_head, gutter_width, printable, span, walk_of, width_of};
use crate::input::Hovered;
use crate::view::{FileEntry, FileNotes, HEAT_BUCKETS, HeatBucket, NoteMark, Row, Scale, View};

/// Drawn where a file's counts go while a worker reads its diff.
const REREAD: &str = "…";

/// One file heading's parts, gathered so [`Painter::file_row`] takes a shape
/// rather than seven positional arguments that a caller could transpose.
pub(super) struct Heading<'r> {
    /// Which run this row is in, or `None` where no gutter column exists.
    origin: Option<Origin>,
    kind: char,
    path: &'r str,
    from: Option<&'r str>,
    churn: Option<(u32, u32)>,
    spark: &'r [u32; HISTORY_BUCKETS],
    recency: Recency,
    /// Whether the newest burst named this file, which is what carries the `●`.
    newest: bool,
    heat: &'r [HeatBucket; HEAT_BUCKETS],
    /// What this file's notes put on the row and inside its strip.
    notes: FileNotes,
    /// Whether a worker is still reading this file's diff.
    stale: bool,
}

impl<'r> Heading<'r> {
    /// Borrow a heading from the entry either region holds.
    pub(super) fn of(entry: &'r FileEntry, view: &View) -> Self {
        let grouped = view.grouped;
        Self {
            stale: view.is_stale(&entry.path, entry.origin),
            origin: grouped.then_some(entry.origin),
            kind: entry.kind,
            path: &entry.path,
            from: entry.from.as_deref(),
            churn: entry.churn,
            spark: &entry.spark,
            recency: entry.recency,
            newest: entry.newest,
            heat: &entry.heat,
            notes: entry.notes,
        }
    }
}

/// The glyph a file row's note mark draws for each state.
///
/// `↳` is [`WRAPPED`], the same glyph that opens the agent's answer under the
/// line it answers, so a row points at the surface it is about rather than
/// inventing a second vocabulary for it.
const fn mark_glyph(mark: NoteMark) -> char {
    match mark {
        NoteMark::Waiting => NOTE_ICON,
        NoteMark::Replied => WRAPPED,
        NoteMark::Resolved => RESOLVED_ICON,
    }
}

impl Painter<'_> {
    /// A built picture's panels in `area`, `part` rows of them above its top, and
    /// the bar of an added or deleted image in its first column.
    fn picture(
        &mut self,
        area: Rect,
        key: &crate::pictures::Key,
        part: u16,
        built: &crate::pictures::Built,
    ) {
        for (slot, panel) in &built.panels {
            let x = area.x.saturating_add(slot.x);
            let width = slot.width.min(area.right().saturating_sub(x));
            if width == 0 {
                continue;
            }
            let room = Rect { x, width, ..area };
            // An image the terminal paints is not cells, so an overlay drawn over it
            // would not hide it.
            if panel.drawn_by_terminal() && self.covered.is_some_and(|over| over.intersects(room)) {
                continue;
            }
            panel.render(room, self.buf, part);
        }
        let bar = built.bar.or(key.shape.kind.bar()).map(|bar| match bar {
            crate::pictures::Bar::Added => self.theme.added_bar,
            crate::pictures::Bar::Removed => self.theme.removed_bar,
        });
        if let (Some(bar), Some(slot)) = (bar, built.panels.first().map(|(slot, _)| slot)) {
            let rows = slot.rows.saturating_sub(part).min(area.height);
            for y in area.y..area.y + rows {
                if let Some(cell) = self.buf.cell_mut((area.x, y)) {
                    cell.set_symbol(" ").set_style(bar);
                }
            }
        }
    }

    /// Draw the body: the pinned list, the rule and the diff.
    pub(super) fn body(&mut self, area: Rect, view: &View, pane: Rect, empty: &str) {
        // `line_row` paints the left bar in `self.inset` and `content_span` insets
        // from the pane, so a painter built for another pane bars the wrong column.
        debug_assert_eq!(
            margins_of(pane.width),
            (self.inset, self.trailing),
            "a region is being drawn against a different pane than the painter was \
             built for, so its margin and the chrome's have come apart"
        );
        // The region draws both roles: the wash spans it whole, the bar's column
        // included, and the glyphs stop short of that column.
        let washed = area.width;
        let glyphs = content_span(area, pane);
        if view.files == 0 {
            self.put_marked(
                glyphs.x,
                glyphs.y,
                empty,
                usize::from(glyphs.width),
                self.theme.chrome_dim,
            );
            return;
        }

        // The stream's own width rather than the list's: `SPEC.md` §11.1 rules each
        // region plans its own slots and the two are entitled to differ.
        let shown = usize::from(area.height);
        let columns = Columns::plan(glyphs.width, self.glyphs);
        self.gutter = view
            .gutter
            .unwrap_or_else(|| gutter_width(&view.rows, usize::from(glyphs.width)));

        // The line row the pointer's gutter mark lands on: the row itself when it is
        // a line, the line a continuation belongs to, and nothing over a heading, a
        // hunk header or a note row, which are no target.
        let hovered = match self.hovered {
            Some(Hovered::Gutter(y)) if y >= area.y => {
                let offset = usize::from(y - area.y);
                view.rows.get(offset).and_then(|row| match row {
                    Row::Line { .. } => Some(offset),
                    Row::Wrap { .. } => Some(view.head_of(offset))
                        .filter(|head| matches!(view.rows[*head], Row::Line { .. })),
                    _ => None,
                })
            }
            _ => None,
        };
        // And the note row the pointer's left side is on: only a note spends that column.
        let edged = match self.hovered {
            Some(Hovered::NoteEdge(y)) if y >= area.y => {
                let offset = usize::from(y - area.y);
                view.note_at(offset).map(|_| offset)
            }
            _ => None,
        };
        // The rows carrying a note's mark, and whether the note is the anchor alone.
        // Built only for a screen that has one, so a pane with no notes allocates
        // nothing for them.
        let marks: Option<Vec<Option<bool>>> =
            (!view.notes.marked.is_empty() || view.notes.boxed.is_some()).then(|| {
                let mut marks = vec![None; shown];
                // A range's lines above the one it hangs under take the ink too.
                for &row in &view.notes.ranged {
                    if let Some(slot) = marks.get_mut(row) {
                        *slot = Some(false);
                    }
                }
                for mark in &view.notes.marked {
                    if let Some(slot) = marks.get_mut(mark.row) {
                        *slot = Some(slot.unwrap_or(true) && mark.bare);
                    }
                }
                // The line the box is open under keeps the note's ink, so the box
                // can be traced to its line from across the pane.
                if let Some(slot) = view.notes.boxed.and_then(|row| marks.get_mut(row)) {
                    *slot = Some(false);
                }
                marks
            });

        // The rows of a file a worker is still reading are the last ones known.
        let stale = |offset: usize| {
            !view.stale.is_empty()
                && view
                    .notes
                    .segment_at(offset)
                    .is_some_and(|(path, origin)| view.is_stale(path, origin))
        };

        // And the two are allowed to differ, which is the ruling rather than a gap.
        for (offset, row) in view.rows.iter().take(shown).enumerate() {
            let y = area.y + offset as u16;
            let row_wash = Rect {
                y,
                height: 1,
                width: washed,
                ..area
            };
            let mark = if hovered == Some(offset) {
                Mark::Hover
            } else {
                match marks.as_ref().and_then(|marks| marks[offset]) {
                    Some(true) => Mark::Bare,
                    Some(false) => Mark::Noted,
                    None => Mark::None,
                }
            };
            match row {
                Row::File(entry) => self.file_row(
                    Rect {
                        y,
                        x: glyphs.x,
                        width: glyphs.width,
                        ..area
                    },
                    &Heading::of(entry, view),
                    view.scale,
                    &columns,
                    // A literal, which is the whole reason this is a parameter. No
                    // heading in the stream is *the* file the diff is inside; every one
                    // of them is a file the diff contains.
                    false,
                    // And the same literal for the hover mark, which is the
                    // sentence above coming true: beside a rail the two regions
                    // *do* share a `y`, and the mark that was confined by
                    // geometry reached this row.
                    false,
                ),
                Row::Hunk {
                    old_start,
                    old_lines,
                    new_start,
                    new_lines,
                } => {
                    // Named `header` rather than `text`, because the `Row::Line`
                    // arm below binds a `text` field of its own and two `text`
                    // bindings one arm apart, meaning different things, is how the
                    // wrong one gets read.
                    let header = format!(
                        "@@ -{} +{} @@",
                        span(*old_start, *old_lines),
                        span(*new_start, *new_lines)
                    );
                    // Marked rather than clipped, and this is the row where it
                    // matters most: `@@ -258,7 +25` is not a shortened header,
                    // it is a header naming a different line.
                    self.put_marked(
                        glyphs.x,
                        y,
                        &header,
                        usize::from(glyphs.width),
                        self.theme.hunk,
                    );
                }
                // Empty on purpose, and the arm exists to say so. A gap is the blank
                // that closes a file's block, and an unwritten row is already blank: it
                // is what every row below a short diff has always been.
                Row::Gap => {}
                Row::Reason(reason) => {
                    let drawn = format!("  {reason}");
                    self.put_marked(
                        glyphs.x,
                        y,
                        &drawn,
                        usize::from(glyphs.width),
                        self.theme.note,
                    );
                }
                Row::Sized { line, ready, .. } => {
                    let drawn = match ready.as_ref().and_then(|ready| ready.0.suffix()) {
                        Some(found) => format!("  {line} · {found}"),
                        None => format!("  {line}"),
                    };
                    self.put_marked(
                        glyphs.x,
                        y,
                        &drawn,
                        usize::from(glyphs.width),
                        self.theme.note,
                    );
                }
                // Drawn whole from the first of its rows on screen; the rest are
                // the cells that drawing covers.
                Row::Picture {
                    key, part, ready, ..
                } => {
                    let first = offset == 0 || !view.rows[offset - 1].pictures(key);
                    if first && let Some(ready) = ready {
                        let rows = view.rows[offset..shown.min(view.rows.len())]
                            .iter()
                            .take_while(|row| row.pictures(key))
                            .count();
                        self.picture(
                            Rect {
                                x: glyphs.x + 2,
                                y,
                                width: glyphs.width.saturating_sub(2),
                                height: u16::try_from(rows).unwrap_or(u16::MAX),
                            },
                            key,
                            *part,
                            &ready.0,
                        );
                    }
                }
                Row::Note {
                    lead,
                    text,
                    runs,
                    indent,
                    state,
                    last,
                    faded,
                    ..
                } => {
                    self.note_row(
                        Rect {
                            y,
                            height: 1,
                            x: glyphs.x,
                            width: glyphs.width,
                        },
                        *lead,
                        text,
                        runs,
                        *indent,
                        state,
                        *last,
                        *faded,
                        edged == Some(offset),
                    );
                }
                Row::Box { part } => {
                    self.box_row(
                        Rect {
                            y,
                            height: 1,
                            x: glyphs.x,
                            width: glyphs.width,
                        },
                        part,
                    );
                }
                Row::Line {
                    kind,
                    number,
                    text,
                    spans,
                    emph,
                } => {
                    // One row tall, explicitly.
                    self.line_row(
                        row_wash,
                        Rect {
                            y,
                            height: 1,
                            x: glyphs.x,
                            width: glyphs.width,
                        },
                        *kind,
                        Some(*number),
                        text,
                        spans,
                        emph,
                        0,
                        mark,
                    );
                }
                // The same drawer, told it has no number, which is what keeps the wash,
                // the left bar, the two-tone gutter, the word patch and the degradation
                // ladder one rule rather than two.
                Row::Wrap {
                    kind,
                    text,
                    spans,
                    emph,
                    indent,
                } => {
                    self.line_row(
                        row_wash,
                        Rect {
                            y,
                            height: 1,
                            x: glyphs.x,
                            width: glyphs.width,
                        },
                        *kind,
                        None,
                        text,
                        spans,
                        emph,
                        *indent,
                        Mark::None,
                    );
                }
            }
            // Not a picture, whose cells may stand for pixels: its size line is.
            if matches!(
                row,
                Row::Hunk { .. }
                    | Row::Line { .. }
                    | Row::Wrap { .. }
                    | Row::Sized { .. }
                    | Row::Reason(_)
            ) && stale(offset)
            {
                self.buf
                    .set_style(row_wash, Style::new().add_modifier(Modifier::DIM));
            }
            // After the row and at its own wash's width: `set_style` patches.
            if self
                .selected
                .is_some_and(|(top, bottom)| y >= top && y <= bottom)
            {
                self.buf.set_style(row_wash, self.theme.selection);
            }
            if self
                .noting
                .is_some_and(|(top, bottom)| (top..=bottom).contains(&y))
            {
                self.buf
                    .set_style(row_wash, self.theme.selection.patch(self.theme.note_line));
            }
        }
    }

    /// `M src/engine/watch.rs                ● ████████████ ▁▁▂▃▆▄▆█   +42    -7`
    pub(super) fn file_row(
        &mut self,
        area: Rect,
        heading: &Heading<'_>,
        scale: Scale,
        columns: &Columns,
        current: bool,
        hoverable: bool,
    ) {
        let mut right = area;

        // Every slot is subtracted whether or not this row fills it, which is the whole
        // of the fixed-slot ruling: otherwise a row without a sparkline lets its
        // neighbours' elements slide right into the space, and a row with a
        // two-column-narrower counts cell moves everything outside it.
        if columns.cell > 0 {
            // Each half right-anchored in its own sub-column, so the digits change
            // under a reader without moving anything beside them, and an eye running
            // down the additions of three files compares them.
            let (added, mut removed) =
                counts_of(heading.churn.filter(|_| !heading.stale), self.theme);
            if heading.stale {
                removed.text = REREAD.to_owned();
            }
            let end = right.x + right.width;
            let field = |width: usize, from_right: usize| Rect {
                x: end.saturating_sub(from_right as u16),
                width: width as u16,
                ..right
            };
            self.put_right(
                field(columns.cell, counts_width(columns.cell)),
                &added.text,
                added.ink,
            );
            self.put_right(
                field(columns.cell, columns.cell),
                &removed.text,
                removed.ink,
            );
        }
        past(&mut right, counts_width(columns.cell));

        // Drawn right to left, so each block knows where the one outside it
        // ended. The strip drawn is the whole window at every rung, rather
        // than the tail of one with the oldest on the left.
        let slot = spark_cells(columns.spark, self.glyphs);
        if columns.spark > 0 {
            // Cell by cell rather than as one string, for the reason the heat strip
            // below gives and one more that the strip does not have: the style differs
            // *per cell* now, so a single styled write could not draw this row anyway.
            debug_assert!(
                SPARK_RUNGS.contains(&columns.spark),
                "a layout asked for {} sparkline buckets, which is not a rung of \
                 {SPARK_RUNGS:?}, so its yardstick would be one set for another \
                 width",
                columns.spark
            );
            // Counted in cells rather than buckets, which is the one thing the glyph
            // rung changes here.
            let strip = spark_of(heading.spark, columns.spark, scale, self.glyphs);
            // The cells `spark_of` actually filled.
            let filled = slot.min(spark_cells(HISTORY_BUCKETS, self.glyphs));
            let take = filled.min(right.width as usize);
            let x = right.x + right.width.saturating_sub(take as u16);
            for (offset, bucket) in strip[filled - take..filled].iter().enumerate() {
                // Both out of the one value, which is [`Bucket`]'s whole reason.
                let (glyph, style) =
                    bucket.drawn(self.theme, self.glyphs, self.spark_ramp.as_ref());
                // `set_char` rather than an `encode_utf8` into a local buffer,
                // which is what `Cell::set_char` does internally: the heat strip
                // below can hoist its encode out of the loop because every slice
                // is the same glyph, and this cannot, so the hand-rolled form
                // here would be the library's own three lines written again.
                if let Some(cell) = self.buf.cell_mut((x + offset as u16, right.y)) {
                    cell.set_char(glyph).set_style(style);
                }
            }
        }
        // `slot` here and `take` above, deliberately.
        past(&mut right, slot);

        // Unguarded, because `heat_at` opens by returning nothing for a zero
        // width, so an outer `if` would be the same precondition twice.
        let heat = heat_at(heading.heat, &heading.notes.at, columns.heat);
        if !heat.is_empty() {
            // Cell by cell rather than as one string: every slice is the same
            // glyph and only the style differs, which is the whole design.
            let mut glyph = [0u8; 4];
            let glyph = HEAT_SLICE.encode_utf8(&mut glyph);
            let x = right.x + right.width - heat.len() as u16;
            for (offset, slice) in heat.iter().enumerate() {
                let ink = if slice.noted {
                    self.theme.heat_note
                } else {
                    self.theme.heat(slice.heat)
                };
                // `cell_mut` rather than `Index`.
                if let Some(cell) = self.buf.cell_mut((x + offset as u16, right.y)) {
                    cell.set_symbol(glyph).set_style(ink);
                }
            }
        }
        past(&mut right, columns.heat);
        // Into its reserved slot like everything else, so a file starting or
        // stopping to pulse moves nothing.
        if heading.newest && !columns.pulse.is_empty() {
            let width = width_of(columns.pulse) as u16;
            self.put_right(
                Rect {
                    x: right.x + right.width - width,
                    width,
                    ..right
                },
                columns.pulse,
                self.theme.pulse,
            );
        }
        past(&mut right, width_of(columns.pulse));
        // Leftmost of the cluster, which is why its arrival moved nothing already
        // on the row, and reserved whether or not this file has a note for it.
        if let Some(mark) = heading.notes.mark.filter(|_| columns.mark > 0)
            && let Some(x) = right.width.checked_sub(columns.mark as u16)
            && let Some(cell) = self.buf.cell_mut((right.x + x, right.y))
        {
            cell.set_char(mark_glyph(mark))
                .set_style(self.theme.note_mark(mark));
        }
        past(&mut right, columns.mark);

        let mut room = usize::from(right.width);
        let at = area.x;

        // The kind letter carries the staged mark rather than a column beside it
        // carrying one.
        let ink = match heading.origin {
            Some(Origin::Staged) => self.theme.staged,
            _ => self.theme.kind,
        };
        let letter = format!("{} ", heading.kind);
        let x = self.put(at, area.y, &letter, room, ink);
        room = room.saturating_sub(usize::from(x - at));

        // Which file it *was* is the whole content of a rename, so it is part of
        // the label rather than something to reveal on a keypress.
        let full = heading
            .from
            .map(|from| format!("{} ← {from}", heading.path));
        let label = match &full {
            Some(pair) if width_of(pair) <= room => pair.as_str(),
            _ => heading.path,
        };
        // Two marks on one path, and they are resolved on two channels rather than as a
        // priority order. The pointer chooses the colour and the underline; the caret
        // adds the weight.
        let ink = if hoverable && self.hovered == Some(Hovered::Row(area.y)) {
            self.theme.path_hover
        } else {
            self.theme.recency(heading.recency)
        };
        let ink = if current {
            ink.patch(self.theme.path_current)
        } else {
            ink
        };
        // The type's glyph, in the row's own ink so it dims with its file, and only
        // where the reader turned it on: off is byte-identical output, which the gate
        // holds as a buffer comparison.
        let x = if self.icons {
            let mark = format!("{} ", crate::icons::icon_of(heading.path));
            let next = self.put(x, area.y, &mark, room, ink);
            room = room.saturating_sub(usize::from(next - x));
            next
        } else {
            x
        };
        let drawn = elide_head(label, room);
        if heading.stale {
            self.buf
                .set_style(area, Style::new().add_modifier(Modifier::DIM));
        }
        match self.link_root.clone() {
            Some(root) => self.put_linked(x, area.y, &drawn, &root, heading.path, ink),
            None => {
                self.put(x, area.y, &drawn, room, ink);
            }
        }
    }

    /// Walk a line into styled runs, stopping at the pane's edge, and say
    /// whether anything was left over.
    fn content_runs(
        &mut self,
        runs: &mut Vec<(Cow<'static, str>, Style)>,
        text: &str,
        spans: &[Span],
        content: usize,
        emphasis: Option<(Color, &[std::ops::Range<u32>])>,
    ) -> bool {
        let mut column = 0usize;
        // One walk for the whole row, however many runs it is cut into.
        let mut walked = 0u64;
        let mut at = 0usize;
        for span in spans {
            let end = (at + span.len).min(text.len());
            let Some(piece) = text.get(at..end) else {
                // A span boundary that is not a character boundary. It should not
                // happen and it must not panic, because the alternative to one
                // uncoloured line is a monitor that dies on a file.
                break;
            };
            let start = at;
            at = end;
            if piece.is_empty() {
                continue;
            }
            if self.push_split(
                runs,
                text,
                start..end,
                span.class,
                (&mut column, &mut walked),
                content,
                emphasis,
            ) {
                return true;
            }
        }
        if at < text.len() {
            // Whatever the spans did not reach, which is the whole line when
            // there are none: an unrecognised file type, or a row a test built
            // by hand.
            return self.push_split(
                runs,
                text,
                at..text.len(),
                Class::Plain,
                (&mut column, &mut walked),
                content,
                emphasis,
            );
        }
        false
    }

    /// Push one classified range, cut wherever a word-emphasis range crosses
    /// it, so the hotter background lands on exactly the bytes the pair diff
    /// marked and nothing downstream ever learns emphasis exists.
    #[allow(clippy::too_many_arguments)]
    fn push_split(
        &mut self,
        runs: &mut Vec<(Cow<'static, str>, Style)>,
        text: &str,
        range: std::ops::Range<usize>,
        class: Class,
        (column, walked): (&mut usize, &mut u64),
        content: usize,
        emphasis: Option<(Color, &[std::ops::Range<u32>])>,
    ) -> bool {
        let plain = |painter: &mut Self,
                     runs: &mut Vec<(Cow<'static, str>, Style)>,
                     column: &mut usize,
                     walked: &mut u64| {
            let piece = text.get(range.start..range.end).unwrap_or_default();
            painter.push_run(runs, piece, class, (column, walked), content, None)
        };
        // The colour and the ranges are one value: a patch with no ranges is
        // not a patch, so the pairing is in the type rather than in a filter
        // every caller has to remember.
        let Some((word, emph)) = emphasis.filter(|(_, emph)| !emph.is_empty()) else {
            return plain(self, runs, column, walked);
        };
        let mut at = range.start;
        for span in emph {
            let (from, to) = (span.start as usize, span.end as usize);
            if to <= at {
                continue;
            }
            if from >= range.end {
                break;
            }
            let from = from.max(at);
            let to = to.min(range.end);
            let (Some(before), Some(inside)) = (text.get(at..from), text.get(from..to)) else {
                return plain(self, runs, column, walked);
            };
            if !before.is_empty()
                && self.push_run(runs, before, class, (column, walked), content, None)
            {
                return true;
            }
            if self.push_run(runs, inside, class, (column, walked), content, Some(word)) {
                return true;
            }
            at = to;
        }
        if at < range.end {
            let piece = text.get(at..range.end).unwrap_or_default();
            return self.push_run(runs, piece, class, (column, walked), content, None);
        }
        false
    }

    /// Add one run to a row, and say whether the pane cut it short.
    fn push_run(
        &mut self,
        runs: &mut Vec<(Cow<'static, str>, Style)>,
        piece: &str,
        class: Class,
        (column, walked): (&mut usize, &mut u64),
        content: usize,
        word: Option<Color>,
    ) -> bool {
        if *column >= content || *walked >= walk_of(content) {
            // Room or the row's walk is spent and this run has something to say,
            // so the row continues.
            return true;
        }
        let printed = printable(piece, column, content, *walked);
        *walked += printed.examined;
        self.paint.examined += printed.examined;
        let mut style = self.theme.class(class);
        if let Some(bg) = word {
            // The word patch: a background over the run, syntax foreground
            // untouched, so it composes with the row wash exactly as the wash
            // composes with the pane.
            style = style.bg(bg);
        }
        runs.push((printed.text.into(), style));
        printed.clipped
    }

    /// `  128 +    let value = 1;`
    #[allow(clippy::too_many_arguments)]
    fn line_row(
        &mut self,
        area: Rect,
        glyphs: Rect,
        kind: LineKind,
        number: Option<u32>,
        text: &str,
        spans: &[Span],
        emph: &[std::ops::Range<u32>],
        indent: usize,
        mark: Mark,
    ) {
        let (diff, sigil) = match kind {
            LineKind::Added => (self.theme.added, '+'),
            LineKind::Removed => (self.theme.removed, '-'),
            LineKind::Context => (self.theme.context, ' '),
        };
        // `None` is a continuation, and it changes exactly two cells: the sigil becomes
        // [`WRAPPED`] and the gutter goes blank.
        let sigil = if number.is_some() { sigil } else { WRAPPED };
        // The mark takes the number cell where there is a gutter, and the sigil's
        // cell where there is none: the sigil and its gap are then the whole
        // target, and the sigil is the cell of the two that draws something.
        let marked = mark.ink(self.theme);
        let (sigil, sigil_style) = match marked {
            Some(ink) if self.gutter == 0 => (if mark.is_icon() { NOTE_ICON } else { sigil }, ink),
            _ => (sigil, diff),
        };

        let (wash, bar) = match kind {
            LineKind::Added => self.theme.row(true),
            LineKind::Removed => self.theme.row(false),
            LineKind::Context => (Style::new(), Style::new()),
        };
        if wash.bg.is_some() {
            self.buf.set_style(area, wash);
        }

        // §5.1's left bar, and it costs no column. The pane's leading cell is blank
        // margin that the wash above has already bled under, so setting its background
        // spends nothing that was carrying content.
        if bar.bg.is_some()
            && self.inset > 0
            && let Some(cell) = self.buf.cell_mut((area.x, area.y))
        {
            cell.set_style(bar);
        }

        // The wash above took the whole row and the glyphs take the inset one, which is
        // the half of `SPEC.md` §5.3 that makes the inset design rather than padding: a
        // band the content sits *on* reads as a band, and a band that stopped where the
        // text stopped would read as a highlight someone misaligned.
        let mut x = glyphs.x;
        let mut room = usize::from(glyphs.width);
        if self.gutter > 0 {
            let gutter = self.gutter;
            // A continuation has no number, and the blank where one would be is `bat
            // --style=numbers`' own signal that this row is not a new line. Under
            // the pointer, and on a line whose note is the anchor alone, the number
            // becomes the icon; on a line with a note under it the number keeps the
            // icon's ink, so the anchored line can be found from across the pane.
            let numbered = match number {
                Some(_) if mark.is_icon() => format!("{NOTE_ICON:>gutter$} "),
                Some(number) => format!("{number:>gutter$} "),
                None => " ".repeat(gutter + 1),
            };
            // crush's two-tone gutter (`SPEC.md` §11.2 B18): on a changed row the
            // number cells take a tone one step off the wash, so the gutter reads as a
            // column with no border spent.
            let tone = match kind {
                LineKind::Added => self.theme.added_gutter,
                LineKind::Removed => self.theme.removed_gutter,
                LineKind::Context => Style::new(),
            };
            // `patch` on an unset style is the identity, so the context row
            // and the palettes that draw no tone need no arm of their own.
            let ink = marked
                .into_iter()
                .fold(self.theme.gutter.patch(tone), Style::patch);
            x = self.put(x, area.y, &numbered, room, ink);
            room = room.saturating_sub(gutter + 1);
        }

        // Capped by the pane as well as by the span count, because the walk now stops
        // at the edge: a minified line of three hundred spans in an eighty-column pane
        // pushes a handful of runs, and reserving for all three hundred is fourteen
        // kilobytes a row of churn.
        let mut runs = Vec::with_capacity((spans.len() + 3).min(room + 2));
        // The three common sigils borrow rather than allocate, on every row.
        let sigil: Cow<'static, str> = match sigil {
            '+' => "+".into(),
            '-' => "-".into(),
            ' ' => " ".into(),
            other => other.to_string().into(),
        };
        runs.push((sigil, sigil_style));

        // The gap `assets/preview.svg` has drawn since before any of this existed.
        runs.push((SIGIL_GAP.into(), diff));

        // Tab stops are counted from the start of the line's own content, not from the
        // left edge of the screen.
        let content = room.saturating_sub(SIGIL_WIDTH);
        // The agreement with [`gutter_width`], asserted rather than left to be read.
        debug_assert_eq!(
            content,
            usize::from(glyphs.width).saturating_sub(line_origin(self.gutter)),
            "the content bound and the gutter's affordability rule disagree \
             about what a row spends before its first character"
        );
        // The word patch's colour, when this row is a paired side.
        let emphasis = match kind {
            LineKind::Added => self.theme.added_word.bg,
            LineKind::Removed => self.theme.removed_word.bg,
            LineKind::Context => None,
        }
        .map(|word| (word, emph));
        // Neovim's `'breakindent'`, paid out of the tail's own budget.
        let indent = indent.min(content);
        if indent > 0 {
            runs.push((" ".repeat(indent).into(), Style::new()));
        }
        let clipped = self.content_runs(&mut runs, text, spans, content - indent, emphasis);
        self.paint.rows += 1;

        // Content is the one thing that can neither break nor elide: wrapping it would
        // move every line below it, and no part of a line is its identifying part the
        // way a path's tail is. So it says it continues and nothing more.
        self.put_runs_marked(x, area.y, &runs, clipped, room);
    }
}

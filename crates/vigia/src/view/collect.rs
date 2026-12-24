//! Building a screen's rows: the walk over the files, then the wrap into display rows.

use std::collections::HashMap;

use vigia_core::{
    FileDiff, Frame, Freshness, Highlighter, History, Note, Origin, Pass, Result, Side, run_of,
};

use super::blocks::{
    Changed, Measure, Room, added, block_of, block_rows, diff_rows, emph_in, entry_of, gap_rows,
    hunk_span, landing_of, largest_in_diff, note_for, noted, picture_rows, pictured, span_of,
    spans_in,
};
use super::heat::{Scale, heat_of, notes_of};
use super::list::Runs;
use super::notes::{
    Marked, NoteVoice, Noted, Pinned, Placing, Section, box_rows, notes_at, pin, place_box,
    ranged_rows, reword,
};
use super::position::{
    Aim, Block, Cut, Hung, Laid, Position, Spread, Walked, added_above, logical_of, position_of,
    skipped,
};
use super::{Row, View, Viewport, continues};

/// A changed image near the screen and not on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Near {
    /// The file's index in the frame.
    pub file: usize,
    /// Both sides, as the core read them.
    pub picture: vigia_core::Picture,
    /// What names its pictures.
    pub key: std::sync::Arc<crate::pictures::Key>,
}

impl Near {
    /// The changed image at `file` as its count has it, drawn in `room`: `None`
    /// for a file that is none, or whose size is not read yet.
    fn of(frame: &Frame, file: usize, (width, rows, cell): Room) -> Option<Self> {
        let picture = *frame.picture(file)?;
        let shape = crate::pictures::shape(&picture, width, rows, cell, true)?;
        let key = crate::pictures::Key::of(&frame.files()[file].path, &picture, shape);
        Some(Self {
            file,
            picture,
            key: std::sync::Arc::new(key),
        })
    }
}

impl View {
    /// Collect the rows visible from `position`, and no others.
    ///
    /// # Errors
    ///
    /// A file the window reaches cannot be read or measured.
    pub fn collect(
        frame: &mut Frame,
        highlighter: &mut Highlighter,
        history: &History,
        viewport: Viewport,
    ) -> Result<Self> {
        Self::collect_noted(
            frame,
            highlighter,
            history,
            viewport,
            Placing::default(),
            None,
        )
    }

    /// [`View::collect`] with the reader's notes placed under the lines they are
    /// pinned to.
    ///
    /// # Errors
    ///
    /// A file the window reaches cannot be read or measured.
    pub fn collect_noted(
        frame: &mut Frame,
        highlighter: &mut Highlighter,
        history: &History,
        viewport: Viewport,
        placing: Placing<'_>,
        note_box: Option<&crate::notes::NoteBox>,
    ) -> Result<Self> {
        frame.measure_rows(crate::render::breadth_of);
        // `App::view` has opened it already, to choose the position.
        if !frame.window_open() {
            frame.open_window()?;
        }
        let view = Self::settle_steps(frame, history, viewport, placing, note_box).and_then(
            |(viewport, read)| {
                let pass = Some(highlighter);
                let mut view =
                    Self::collect_rows(frame, pass, history, viewport, placing, note_box)?;
                view.read += read;
                Ok(view)
            },
        );
        frame.close_window();
        view
    }

    /// `viewport` standing where the steps it owes end, and the files read to find
    /// it. The rows they pass are walked without colour, so a burst of keys parses
    /// one screen.
    fn settle_steps(
        frame: &mut Frame,
        history: &History,
        viewport: Viewport,
        placing: Placing<'_>,
        note_box: Option<&crate::notes::NoteBox>,
    ) -> Result<(Viewport, usize)> {
        let still = viewport.rise.map(|(from, _)| (from, 0));
        if viewport.fall == 0 && viewport.rise == still {
            return Ok((viewport, 0));
        }
        let walk = Viewport {
            highlight: false,
            list_rows: 0,
            ..viewport
        };
        let stood = Self::collect_rows(frame, None, history, walk, placing, note_box)?;
        let stands = Viewport {
            position: stood.top,
            rise: Some((stood.top, 0)),
            fall: 0,
            cut: Some(stood.cut),
            ..viewport
        };
        Ok((stands, stood.read))
    }

    fn collect_rows(
        frame: &mut Frame,
        highlighter: Option<&mut Highlighter>,
        history: &History,
        viewport: Viewport,
        placing: Placing<'_>,
        note_box: Option<&crate::notes::NoteBox>,
    ) -> Result<Self> {
        let Viewport {
            position,
            anchored,
            diff_rows: height,
            width,
            wrap,
            list_top,
            list_rows,
            list_follows,
            measured,
            landing,
            highlight,
            single,
            pictures,
            rise,
            fall,
            cut,
            numbered,
        } = viewport;
        let Placing {
            notes,
            words,
            hidden,
        } = placing;
        let rows = !hidden;
        // Off the frame, so a row and the sparkline beside it cannot describe two
        // moments. §11.1 says what a still picture silences and what survives it.
        let watched = frame.standing().reading().is_live();
        let history = watched.then_some(history);
        let notes: &[Note] = if watched { notes } else { &[] };
        let note_box = note_box.filter(|_| watched);
        // One pass, dropped at every exit including the `?`s below, which is what keeps
        // the highlight cache bounded by the viewport. The guard rather than a pair of
        // calls is `vigia_core::Highlighter::pass`'s business and its doc says why.
        let mut original = highlighter;
        let drawn = original.is_some();
        let measured_bar = measured && drawn;
        let mut highlighter = original.as_deref_mut().map(Highlighter::pass);
        let files = frame.files().len();
        // Resolved from the changed set rather than from the toggle, so a reader who
        // asks for the staged run and has nothing staged gets the pane they already had
        // rather than a column and a label saying nothing.
        let grouped = Runs::at(frame.files(), frame.staged_at()).grouped();
        // The line's two-column indent off the width, and the heading, the line and
        // the closing gap off the height.
        let room = pictures.map(|cell| {
            (
                u16::try_from(width.saturating_sub(2)).unwrap_or(u16::MAX),
                u16::try_from(height.saturating_sub(3)).unwrap_or(u16::MAX),
                cell,
            )
        });
        let mut view = Self {
            grouped,
            // Initialised to "nothing to scroll" rather than to zero, so every path out
            // of this function leaves a span a scrollbar can be asked about.
            list_span: files.max(1),
            // Bounded by the screen, not by the diff. The cap keeps a caller
            // asking for an absurd height from allocating for it up front.
            rows: Vec::with_capacity(height.min(64)),
            whole: Vec::new(),
            list: Vec::with_capacity(list_rows.min(64)),
            // Resolved below, once the walk has said where the diff landed. Both
            // start where they were asked to, so a frame with no room to draw
            // reports the request back unchanged and a caller keeps its place.
            list_top,
            gutter: None,
            current_span: 0,
            total_rows: 0,
            churn: None,
            counting: false,
            brief: false,
            held: None,
            numbered: None,
            rows_above: 0,
            added_total: 0,
            added_above: 0,
            region: height,
            fits: true,
            built: 0,
            files,
            hidden: frame.hidden(),
            // Until the walk below runs, the request is passed through with only its
            // file clamped.
            top: Position {
                file: position.file.min(files.saturating_sub(1)),
                row: position.row,
                under: 0,
            },
            steps: Vec::new(),
            cut: Cut::default(),
            opens_in: None,
            late: None,
            measure: Measure::default(),
            landed: false,
            ended: false,
            read: 0,
            recorded: 0,
            scale: Scale(history.map_or_else(Default::default, History::scales)),
            notes: Noted {
                writable: watched,
                ..Noted::default()
            },
            stale: Vec::new(),
            near: Vec::new(),
        };
        // Keyed by path, so a file the walk draws costs one probe for its notes
        // and a file with none costs nothing more. Empty when there are no notes,
        // and every branch below reads that emptiness first.
        let mut by_path: HashMap<&str, Vec<&Note>> = HashMap::new();
        for note in notes {
            by_path.entry(note.path.as_str()).or_default().push(note);
        }
        // The box is placed the way a note is, against the same anchor.
        let draft = note_box.map(crate::notes::NoteBox::stand_in);
        // Which entries answer to each anchored path, a fact about the changed set rather
        // than the screen: no entry means adrift, and two mean both runs hold the file.
        let mut runs_of: HashMap<&str, Vec<usize>> = HashMap::new();
        for path in by_path
            .keys()
            .copied()
            .chain(draft.as_ref().map(|standing| standing.note.path.as_str()))
        {
            runs_of.entry(path).or_default();
        }
        if !runs_of.is_empty() {
            for (index, change) in frame.files().iter().enumerate() {
                for path in change.paths() {
                    if let Some(runs) = runs_of.get_mut(path) {
                        runs.push(index);
                    }
                }
            }
            view.notes.adrift = notes
                .iter()
                .filter(|note| runs_of.get(note.path.as_str()).is_none_or(Vec::is_empty))
                .count();
        }
        if files == 0 {
            // Nothing to point at, so nothing to preserve either.
            view.top.row = 0;
            view.list_top = 0;
            view.churn = frame.churn()?;
            return Ok(view);
        }
        // A file staged and then edited further is a diff in each run and the note
        // belongs under one: the run its line resolves best in, the earlier index on a
        // tie. Asked of every such path and not only one the walk reaches, because the
        // list draws entries the walk never will and an unresolved tie marks the file
        // twice for one note. Those diffs are I4's second exception.
        let mut chosen: HashMap<&str, usize> = HashMap::new();
        let mut boxed_run = None;
        for (path, indices) in &runs_of {
            if indices.len() < 2 {
                continue;
            }
            if let Some(here) = by_path.get(*path) {
                for (note, at) in here.iter().zip(run_of(frame, indices, here)) {
                    chosen.insert(note.id.as_str(), at);
                }
            }
            // The box belongs to the row the reader pressed, and both runs can draw that
            // line identically, so the note's own rule would answer the tie for the wrong
            // one. The run tells them apart: one run holds a path once.
            if let Some(standing) = draft.as_ref().filter(|held| held.note.path == **path) {
                let pressed = indices
                    .iter()
                    .copied()
                    .find(|&at| frame.files()[at].origin == standing.origin);
                let at = match pressed {
                    Some(at) => at,
                    // Left when the run the press was in is no longer in the changed set.
                    None => run_of(frame, indices, &[&standing.note])[0],
                };
                boxed_run = Some(at);
                // The box stands in for the note it holds, so that note goes where the box
                // is: an edit under an open box moves the rank without moving the box.
                if let Some(over) = standing.over {
                    chosen.insert(over, at);
                }
            }
        }

        let pinned = Pinned {
            by_path: &by_path,
            chosen: &chosen,
        };

        if height == 0 {
            // The list still resolves, and the tie above it already has.
            view.take_list(frame, history, list_rows, list_follows, &[], &pinned)?;
            view.sum(frame)?;
            return Ok(view);
        }

        let mut walked = Walked {
            room,
            ..Walked::default()
        };

        // The one bound the pin costs, and every use of it below reads this rather than
        // `files`.
        let (first, stop) = if single {
            (view.top.file, view.top.file + 1)
        } else {
            (0, files)
        };

        let mut index = view.top.file;
        let mut skip = position.row;
        let mut placed = false;
        let mut aim = Aim {
            under: position.under,
            rise,
            fall,
            cut,
        };
        // Whether the position this walk settled on is the diff's *bottom*.
        let landing_content = (wrap && width > 0).then(|| crate::render::content_width(10, width));
        let mut at_bottom = false;
        // Whether the last file the walk touched was drawn to the end of its
        // block. See the assignment for what it is for.
        let mut consumed = false;
        // At most one restart, whichever of the two reasons below triggered it.
        let mut restarted = false;
        // The position asked for, while its file waits for its first diff: a file
        // of one row cannot hold it, and the reader has not moved.
        let mut kept: Option<Position> = None;

        // Restarted at most once, and only from [`Self::last_screenful`] below.
        let (spread, ends) = loop {
            let mut overshot = false;
            // Each row owed is a row of the diff at most.
            let reach = height.saturating_add(aim.owed());

            while index < stop && view.rows.len() < reach {
                view.read += 1;
                let (change, diff, heat) = frame.diff_with(index, heat_of)?;
                // Both halves of the tuple are immutable borrows of the same
                // frame, so the kind needs no clone to be read alongside the
                // diff.
                let span = block_of(&change.kind, diff, index, stop);
                view.note_stale(diff, change.origin);
                let pending = diff.freshness == Freshness::Pending;

                // Here, and not in [`crate::App::follow`], because this is where a
                // fresh diff exists.
                if landing && !view.landed && !placed {
                    skip = landing_of(&change.kind, diff, height, landing_content);
                    // Owed until the worker's answer says where the change is.
                    view.landed = diff.freshness == Freshness::Current;
                }

                if !placed && pending && index == view.top.file && skip >= span {
                    kept = Some(Position {
                        file: index,
                        row: position.row + aim.fall,
                        ..position
                    });
                    aim = Aim::default();
                    skip = 0;
                }
                if !placed {
                    if skip >= span {
                        // The step named a row this file does not have.
                        aim = Aim::default();
                        if index + 1 < stop {
                            // Wholly above the window.
                            skip -= span;
                            index += 1;
                            continue;
                        }
                        // Past the end of the last file the walk can reach, which lands
                        // the reader on the last screenful and not on the last row.
                        if span >= height {
                            skip = span - height;
                            at_bottom = true;
                        } else {
                            // That file cannot fill the screen by itself, so the top is
                            // in a file further back and this walk has no way to reach
                            // it.
                            overshot = true;
                            break;
                        }
                    }
                    view.top = Position {
                        file: index,
                        row: skip,
                        under: 0,
                    };
                    placed = true;
                }

                // The height of the file the viewport is inside, recorded where it is
                // already known.
                if index == view.top.file {
                    view.current_span = span;
                }

                // Whether this file's block was drawn to its end, which is the half of
                // *at the bottom* the walk's own index cannot say: `index` is
                // incremented whether `take_file` ran out of block or ran out of
                // window, so `index >= stop` means the walk reached the last file and
                // not that it consumed it.
                let before = view.rows.len();
                walked.blocks.push(Block {
                    file: index,
                    first: skip,
                    start: before,
                    span,
                    pending,
                });
                let asked = skip.min(span);
                let mut file_notes = notes_at(change, index, &pinned);
                // Before the retain below: a note being retyped is still one.
                let marks = notes_of(diff, &file_notes);
                let boxed = draft
                    .as_ref()
                    .filter(|standing| change.paths().any(|path| path == standing.note.path))
                    .filter(|_| boxed_run.is_none_or(|at| at == index));
                // The box holds this note's text, so its rows would say it twice.
                if let Some(over) = boxed.and_then(|standing| standing.over) {
                    file_notes.retain(|note| note.id != over);
                }
                view.take_file(
                    Changed {
                        kind: &change.kind,
                        origin: change.origin,
                        diff,
                        index,
                        closes: gap_rows(index, stop) > 0,
                        listed: list_rows > 0,
                        notes: file_notes,
                        marks,
                        boxed,
                        heat,
                    },
                    // The pass is taken whatever this frame does with it, so the sweep
                    // in its `Drop` still runs and the cache stays bounded the way I3
                    // needs.
                    highlighter.as_mut().filter(|_| highlight),
                    history,
                    skip,
                    reach,
                    &mut walked,
                );
                consumed = view.rows.len() - before == span - asked;
                skip = 0;
                index += 1;
            }

            reword(&mut walked.pins, words);
            let ends = index >= stop && consumed;
            let hangs = !walked.pins.is_empty() || walked.boxed.is_some();
            let whole = (measured && (wrap || hangs))
                .then(|| match numbered {
                    Some(held) => Ok(held),
                    None => largest_in_diff(frame, single.then_some(first)),
                })
                .transpose()?;
            view.numbered = whole;
            view.gutter = view.gutter_for(width, whole.filter(|_| wrap));
            let columns = [view.gutter, view.gutter_for(width, whole)].map(|gutter| {
                gutter.map_or(0, |gutter| crate::render::content_width(gutter, width))
            });
            let spread = view.spread(columns, wrap, height, &walked, aim, ends);
            // Two ways to finish with a body that is not full, and only one
            // of them is obvious.
            let landed_inside = landing && view.top.row > 0;
            // A screen that is display-full is not short, however few of the diff's own
            // rows it holds.
            let short = (anchored || landed_inside || single)
                // After the cheap terms, so an ordinary follow frame never pays for it:
                // this walks every collected row and the three conditions above are
                // field reads.
                && view.display_rows(&spread, &walked, rows) < height
                && view.top
                    != Position {
                        file: first,
                        row: 0,
                        under: 0,
                    };
            if restarted || kept.is_some() || !(overshot || short) {
                break (spread, ends);
            }
            restarted = true;

            // Cleared, unlike the overshoot path, and this is the one line where the
            // two differ.
            view.rows.clear();
            // And what indexes into them.
            walked.pins.clear();
            walked.boxed = None;
            walked.hung.clear();
            walked.blocks.clear();
            view.notes.segments.clear();
            aim = Aim::default();
            // `walked.drawn` is deliberately kept.

            // And the parses go with them. Clearing the rows discards what was drawn;
            // it does not discard what drawing *cost*, because a hunk's parse lives in
            // the pass rather than in the row.
            drop(highlighter);
            highlighter = original.as_deref_mut().map(Highlighter::pass);

            // Both ends, because a pin narrows the range this may resolve into.
            view.top =
                Self::last_screenful(frame, first, stop, height, walked.room, &mut view.read)?;
            index = view.top.file;
            skip = view.top.row;
            placed = true;
            // Except where the restart landed on the walk's own floor, which is
            // `last_screenful`'s answer for a diff shorter than the pane.
            at_bottom = view.top
                != Position {
                    file: first,
                    row: 0,
                    under: 0,
                };
        };

        // And the clamp has to be re-derived, not remembered.
        let floor = Position {
            file: first,
            row: 0,
            under: 0,
        };
        let at_bottom = at_bottom
            || (ends
                && (anchored || single || (view.top.row > 0 && !landing))
                && view.top != floor);

        let content = spread.content;
        let opens = view.wrap_rows(
            Laid {
                spread,
                height,
                at_bottom,
                ends,
                aim,
            },
            &walked,
            rows,
            highlighter.as_mut().filter(|_| highlight),
        );
        view.ended &= ends;
        view.fits = opens == floor && view.ended;
        view.measure = Measure {
            content: (wrap && content > 0).then_some(content),
            room,
        };

        // After the walk, because only the walk knows where the diff landed.
        view.take_list(
            frame,
            history,
            list_rows,
            list_follows,
            &walked.drawn,
            &pinned,
        )?;
        // The walk that settles steps draws nothing, so it has no total and no bar.
        // After the diffs, whose files it then need not ask, and before the bar, so
        // the total and the bar come in one frame.
        if drawn {
            view.sum(frame)?;
        }
        view.count(frame, measured_bar, single, opens)?;
        // Not on the first frame, whose reads are all the reader waits for.
        if measured_bar && highlight {
            view.near = view.nearby(frame, first..stop, opens)?;
        }
        if let Some(kept) = kept.or(view.late) {
            view.top = kept;
            view.cut = Cut::default();
        }

        Ok(view)
    }

    /// The changed images within a screen below this one, which opens on `opens`,
    /// and half a screen above it, nearest first. Measured as the scrollbar
    /// measures, from what is already counted: a file that is not takes no rows.
    fn nearby(
        &self,
        frame: &mut Frame,
        files: std::ops::Range<usize>,
        opens: Position,
    ) -> Result<Vec<Near>> {
        let Some(room) = self.measure.room else {
            return Ok(Vec::new());
        };
        let height = self.region as i64;
        let shown: Vec<usize> = self
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::Sized { file, .. } | Row::Picture { file, .. } => Some(*file),
                _ => None,
            })
            .collect();
        let mut found: Vec<(i64, Near)> = Vec::new();
        let mut take = |frame: &Frame, file: usize, away: i64| {
            let near = Near::of(frame, file, room).filter(|_| !shown.contains(&file));
            found.extend(near.map(|near| (away, near)));
        };
        // Where a file begins, in rows of the screen from the first drawn.
        let top = -((opens.row + added_above(frame, opens, self.measure)?) as i64);
        let mut at = top;
        for file in opens.file..files.end {
            if !frame.count_held(file) {
                continue;
            }
            // The size line, under the heading.
            let line = at + 1;
            if line >= 2 * height {
                break;
            }
            let hung = pictured(frame, file, self.measure.room) as i64;
            let above = -(line + 1 + hung);
            take(frame, file, if above >= 0 { above } else { line - height });
            at += (block_rows(frame, file)? + added(frame, file, self.measure)) as i64;
        }
        at = top;
        for file in (files.start..opens.file).rev() {
            if !frame.count_held(file) {
                continue;
            }
            // The last row of its pictures is above the blank row between files.
            let above = 1 - at;
            if above >= height / 2 {
                break;
            }
            take(frame, file, above);
            at -= (block_rows(frame, file)? + added(frame, file, self.measure)) as i64;
        }
        found.sort_by_key(|(away, _)| *away);
        Ok(found.into_iter().map(|(_, near)| near).collect())
    }

    /// Total the diff's rows, and how many are above `opens`, the first row
    /// *drawn*.
    fn count(
        &mut self,
        frame: &mut Frame,
        wanted: bool,
        single: bool,
        opens: Position,
    ) -> Result<()> {
        if !wanted || self.files == 0 {
            return Ok(());
        }
        self.added_above = added_above(frame, opens, self.measure)?;
        if single {
            self.total_rows = self.current_span;
            self.rows_above = opens.row.min(self.total_rows);
            self.added_total = added(frame, opens.file, self.measure);
            return Ok(());
        }
        if self.counting {
            return Ok(());
        }
        self.total_rows = diff_rows(frame)?;

        // Everything before the file the viewport is in, plus how far into it.
        // `frame.height` has already filled the span cache, so this second walk
        // reads nothing.
        let mut above = 0usize;
        for index in 0..self.files {
            let rows = added(frame, index, self.measure);
            self.added_total += rows;
            if index < opens.file {
                self.added_above += rows;
                above += block_rows(frame, index)?;
            }
        }
        // Clamped, because a position past the end would invert the bar's travel.
        self.rows_above = (above + opens.row).min(self.total_rows);
        Ok(())
    }

    /// Record that this screen draws `diff`, when a worker is still reading it.
    pub(super) fn note_stale(&mut self, diff: &FileDiff, origin: Origin) {
        if diff.freshness != Freshness::Current && !self.is_stale(&diff.path, origin) {
            self.stale.push((diff.path.clone(), origin));
        }
    }

    /// Digits for the numbers on this screen, and for `whole` where the text
    /// beside them breaks: a column sized from the screen alone would move the
    /// breaks as it scrolls.
    fn gutter_for(&self, width: usize, whole: Option<u32>) -> Option<usize> {
        // A diff still drawn after its file moved can hold a larger number.
        let largest = crate::render::largest_in(&self.rows).max(whole.unwrap_or(0));
        (width > 0).then(|| crate::render::digits_for(largest, width))
    }

    /// Where each collected row breaks. A line can go on for thousands of rows,
    /// so where nothing counts the whole of it only a screenful is found.
    fn spread(
        &self,
        [content, aside]: [usize; 2],
        wrap: bool,
        height: usize,
        walked: &Walked,
        aim: Aim,
        ends: bool,
    ) -> Spread {
        // The rows a step up passes, and the one it left.
        let whole = aim
            .rise
            .and_then(|(from, _)| logical_of(&walked.blocks, self.rows.len(), from))
            .unwrap_or(0);
        let screenful = aim.fall.saturating_add(height).saturating_add(1);
        let breaks = self
            .rows
            .iter()
            .enumerate()
            .map(|(at, row)| match row {
                Row::Line { text, .. } if wrap && content > 0 => {
                    let limit = if ends || at <= whole {
                        usize::MAX
                    } else {
                        screenful
                    };
                    crate::render::breaks_of(text, content, limit)
                }
                _ => Vec::new(),
            })
            .collect();
        Spread {
            content,
            aside,
            breaks,
        }
    }

    /// How many rows of the terminal the rows this walk has collected would take.
    fn display_rows(&self, spread: &Spread, walked: &Walked, drawn: bool) -> usize {
        let notes: usize = if drawn {
            let pins = walked.pins.iter();
            pins.map(|pin| pin.count(spread.aside)).sum()
        } else {
            0
        };
        let boxed = walked
            .boxed
            .as_ref()
            .map_or(0, |boxed| box_rows(boxed, spread.aside).0.len());
        let pictures: usize = walked.hung.iter().map(|hung| hung.rows).sum();
        let lines: usize = spread.breaks.iter().map(|breaks| breaks.len() + 1).sum();
        lines + notes + boxed + pictures
    }

    /// Turn logical rows into display rows, and answer the first one drawn, which
    /// [`Self::top`] names too unless an open note box pulled the screen to it.
    /// The display rows are a line's continuations and, when `drawn`, the rows of
    /// the notes pinned under it, and both are counted in the same unit.
    fn wrap_rows(
        &mut self,
        laid: Laid,
        walked: &Walked,
        drawn: bool,
        mut pass: Option<&mut Pass<'_>>,
    ) -> Position {
        let Laid {
            spread:
                Spread {
                    content,
                    aside,
                    breaks,
                },
            height,
            at_bottom,
            ends,
            aim,
        } = laid;
        let pins = &walked.pins;
        let blocks = &walked.blocks;
        if height == 0 || self.rows.is_empty() {
            return self.top;
        }
        // Counted here and built below, only as far as the window reaches: a
        // note can be taller than the pane, and the count is what the clamp
        // needs of the rows it drops.
        let sections: Vec<Vec<Section>> = if drawn {
            pins.iter().map(|pin| pin.sections(aside)).collect()
        } else {
            Vec::new()
        };
        let counts: Vec<usize> = sections
            .iter()
            .map(|sections| Section::total(sections))
            .collect();
        let mut under: Vec<usize> = vec![0; breaks.len()];
        // Which pins sit under each logical row, in the order they were placed.
        let mut by_row: Vec<Vec<usize>> = vec![Vec::new(); breaks.len()];
        for (i, (pin, count)) in pins.iter().zip(&counts).enumerate() {
            under[pin.row] += count;
            by_row[pin.row].push(i);
        }
        for hung in &walked.hung {
            under[hung.row] += hung.rows;
        }
        // The box stands first under its line, whatever else is pinned there,
        // and whether or not the rows are shown: a mode is not a toggle. Built
        // whole: it is the reader's draft.
        let mut boxed_rows = 0usize;
        let mut caret_at = 0usize;
        let mut box_built: Vec<Row> = Vec::new();
        if let Some(boxed) = &walked.boxed {
            let (rows, caret) = box_rows(boxed, aside);
            boxed_rows = rows.len();
            caret_at = caret;
            under[boxed.row] += boxed_rows;
            box_built = rows;
        }
        let costs: Vec<(usize, usize)> = (0..breaks.len())
            .map(|at| (breaks[at].len(), under[at]))
            .collect();
        let cost = |at: usize| costs[at].0 + 1 + costs[at].1;
        let total: usize = (0..breaks.len()).map(cost).sum();
        let opens_at = skipped(&costs, &breaks, blocks, aim);
        let aiming = opens_at > 0 || aim.rise.is_some();
        self.late = blocks
            .iter()
            .filter(|_| aim.fall > 0)
            .find(|block| block.pending)
            .and_then(|block| {
                let into = opens_at.checked_sub((0..block.start).map(cost).sum())?;
                Some(Position {
                    file: block.file,
                    row: block.first + into,
                    under: 0,
                })
            });
        // Every pinned answer's blocks, whether the window reaches them or not:
        // the pass sweeps what nothing asks for.
        if drawn && let Some(pass) = pass.as_deref_mut() {
            for pin in pins {
                if let Some(reply) = &pin.reply {
                    reply.keep(pass, &pin.id, &pin.path);
                }
            }
        }

        // Nothing on this screen wraps and nothing sits under a row, so the rows
        // are the display rows and every index already names one.
        if total == breaks.len() && opens_at == 0 && total <= height {
            self.ended = true;
            self.cut = Cut {
                pieces: 0,
                byte: aim.held().unwrap_or(0),
            };
            self.steps = (0..breaks.len())
                .map(|at| position_of(blocks, at))
                .collect();
            self.notes.marked = pins
                .iter()
                .filter(|pin| pin.marks)
                .map(|pin| Marked {
                    row: pin.row,
                    id: pin.id.clone(),
                    bare: pin.body.is_empty(),
                })
                .collect();
            self.notes.boxed = walked
                .boxed
                .as_ref()
                .filter(|boxed| boxed.marks)
                .map(|boxed| boxed.row);
            self.notes.ranged = ranged_rows(pins, walked.boxed.as_ref());
            return self.top;
        }

        // Both clamps as display rows dropped off the front, the only thing
        // either can move.
        // A step's top wins over the clamp, up to the diff's end.
        let clamped = |rows: usize, total: usize| {
            let bottom = total.saturating_sub(height);
            if !aiming && at_bottom {
                bottom
            } else if ends {
                rows.min(bottom)
            } else {
                rows
            }
        };
        let mut dropped = clamped(opens_at, total);
        let mut resolved = dropped;
        // A box the reader cannot see is a mode they cannot leave on purpose,
        // so the window is pulled into the span that shows one.
        if boxed_rows > 0
            && let Some(boxed) = &walked.boxed
        {
            // The rows above the line, then the line with its continuations.
            let above_line = (0..boxed.row).map(cost).sum::<usize>();
            let opens = above_line + breaks[boxed.row].len() + 1;
            // Show as much of the box as the pane holds, from its last row up.
            let ends = opens + boxed_rows;
            // The caret's row has to be on screen or the reader cannot see what
            // they are typing. The anchored line is preferred, then the top
            // edge, and each gives way in that order on a pane too short.
            let caret = opens + caret_at;
            let floor = (caret + 1).saturating_sub(height);
            let ceiling = above_line.max(floor).min(opens.max(floor));
            dropped = dropped
                .max(ends.saturating_sub(height))
                .clamp(floor, ceiling);
            // Where the screen opens once the box is gone, whose rows then
            // leave the total.
            let without = opens_at.min(opens).max(opens_at.saturating_sub(boxed_rows));
            let rests = clamped(without, total - boxed_rows);
            resolved = if rests == without {
                opens_at
            } else {
                rests + if rests < opens { 0 } else { boxed_rows }
            };
        }
        // Whether the last collected row is on screen, which `collect` narrows to
        // the diff's last row.
        self.ended = total.saturating_sub(dropped) <= height;
        let place = |rows: usize| {
            let (mut from, mut above) = (0usize, rows);
            while from < breaks.len() && above >= cost(from) {
                above -= cost(from);
                from += 1;
            }
            (from, above)
        };
        let (from, above) = place(dropped);
        let opens = Position {
            under: above,
            ..position_of(blocks, from)
        };
        // Where the screen would open without the note box, so closing it
        // returns there.
        let (stood, under) = place(resolved);
        if stood < breaks.len() {
            self.top = Position {
                under,
                ..position_of(blocks, stood)
            };
            let stands = resolved == aim.placed(aim.under, &breaks[0], costs[0]);
            let starts = under
                .min(breaks[stood].len())
                .checked_sub(1)
                .map_or(0, |piece| breaks[stood][piece]);
            self.cut = Cut {
                pieces: breaks[stood].len(),
                byte: aim.held().filter(|_| stands).unwrap_or(starts),
            };
            if let Some(block) = blocks.iter().find(|block| block.file == self.top.file) {
                self.current_span = block.span;
            }
        }
        self.opens_in = match &self.rows[from] {
            Row::Line { number, .. } if above > 0 => Some(*number),
            _ => None,
        };

        let texts: HashMap<&str, (&str, Option<&str>)> = pins
            .iter()
            .map(|pin| {
                (
                    pin.id.as_str(),
                    (
                        pin.body.as_str(),
                        pin.reply.as_ref().map(|reply| reply.text.as_str()),
                    ),
                )
            })
            .collect();
        let mut out: Vec<Row> = Vec::with_capacity(height);
        // One entry per wrapped line on this screen, which is what bounds the scan
        // `line_at` does over it.
        let mut whole: Vec<(usize, String)> = Vec::new();
        // The display row each logical row's own first piece landed on, so the
        // marks and the segments can be carried across the split.
        let mut landed: Vec<Option<usize>> = vec![None; breaks.len()];
        let mut built = 0usize;
        for (at, row) in self.rows.drain(..).enumerate() {
            if at < from {
                continue;
            }
            if out.len() >= height {
                break;
            }
            // Display rows of this logical row to pass over, which is the display
            // offset above: its own pieces first, then the note rows under it.
            let mut skip = if at == from { above } else { 0 };
            let mut under = skip;
            let mut step = |steps: &mut Vec<Position>| {
                steps.push(Position {
                    under,
                    ..position_of(blocks, at)
                });
                under += 1;
            };
            let head = out.len();
            match row {
                Row::Line {
                    kind,
                    number,
                    text,
                    spans,
                    emph,
                } if !breaks[at].is_empty() => {
                    // The last moment the whole line exists; the kept pieces are not it.
                    let indent = crate::render::indent_of(&text, content);
                    let mut start = 0usize;
                    let cuts: Vec<usize> = breaks[at]
                        .iter()
                        .copied()
                        .chain(std::iter::once(text.len()))
                        .collect();
                    for (piece, cut) in cuts.iter().copied().enumerate() {
                        if out.len() >= height {
                            break;
                        }
                        if skip > 0 {
                            skip -= 1;
                            start = cut;
                            continue;
                        }
                        let kept = spans_in(&spans, start, cut);
                        let kept_emph = emph_in(&emph, start, cut);
                        let slice = text[start..cut].to_owned();
                        step(&mut self.steps);
                        if piece == 0 {
                            landed[at] = Some(out.len());
                            out.push(Row::Line {
                                kind,
                                number,
                                text: slice,
                                spans: kept,
                                emph: kept_emph,
                            });
                        } else {
                            out.push(Row::Wrap {
                                kind,
                                text: slice,
                                spans: kept,
                                emph: kept_emph,
                                indent,
                            });
                        }
                        start = cut;
                    }
                    // A line the window skipped whole owns no row here, and an
                    // entry at its index would answer for the note that took it.
                    if out.len() > head {
                        whole.push((head, text));
                    }
                }
                row => {
                    if skip > 0 {
                        skip -= 1;
                    } else {
                        landed[at] = Some(out.len());
                        step(&mut self.steps);
                        out.push(row);
                    }
                }
            }
            // The rows under this line, as far as the window reaches: the box
            // whole and then skipped like any row, each note from the first row
            // it keeps.
            let mut pending: Vec<Row> = Vec::new();
            if walked.boxed.as_ref().is_some_and(|boxed| boxed.row == at) {
                let mut rows = std::mem::take(&mut box_built);
                let from = skip.min(rows.len());
                skip -= from;
                pending.extend(rows.drain(from..));
            }
            for hung in walked.hung.iter().filter(|hung| hung.row == at) {
                let from = skip.min(hung.rows);
                skip -= from;
                pending.extend((from..hung.rows).map(|part| Row::Picture {
                    file: hung.file,
                    picture: hung.picture,
                    key: hung.key.clone(),
                    part: u16::try_from(part).unwrap_or(u16::MAX),
                    ready: None,
                }));
            }
            for &i in &by_row[at] {
                let count = counts[i];
                let from = skip.min(count);
                skip -= from;
                let want = height.saturating_sub(out.len() + pending.len());
                if from < count && want > 0 {
                    let rows =
                        pins[i].rows_in(aside, &sections[i], from, want, pass.as_deref_mut());
                    built += rows.len();
                    pending.extend(rows);
                }
            }
            for note_row in pending {
                if out.len() >= height {
                    break;
                }
                // Recorded as a wrapped line's is: the rows hold prose broken at
                // blanks drawn on neither side, so rejoining them spaces it wrong.
                if !continues(&note_row, out.last())
                    && let Row::Note { id, lead, .. } = &note_row
                    && let Some(voice) = lead.voice()
                    && let Some((body, reply)) = texts.get(id.as_str())
                    && let Some(text) = match voice {
                        NoteVoice::Reader => Some((*body).to_owned()),
                        NoteVoice::Agent => reply.map(str::to_owned),
                    }
                {
                    whole.push((out.len(), text));
                }
                step(&mut self.steps);
                out.push(note_row);
            }
        }
        // A line the screen opens inside is marked on the first of its rows here.
        if above > 0 && above <= breaks[from].len() {
            landed[from] = Some(0);
        }
        self.rows = out;
        self.whole = whole;
        self.built = built;
        self.notes.marked = pins
            .iter()
            .filter(|pin| pin.marks)
            .filter_map(|pin| {
                landed[pin.row].map(|row| Marked {
                    row,
                    id: pin.id.clone(),
                    bare: pin.body.is_empty(),
                })
            })
            .collect();
        self.notes.boxed = walked
            .boxed
            .as_ref()
            .filter(|boxed| boxed.marks)
            .and_then(|boxed| landed[boxed.row]);
        self.notes.ranged = ranged_rows(pins, walked.boxed.as_ref())
            .into_iter()
            .filter_map(|at| landed[at])
            .collect();
        // A segment names the first row of its file still on screen, which after
        // the trim may be a later row than the one the walk recorded.
        let segments = std::mem::take(&mut self.notes.segments);
        self.notes.segments = segments
            .iter()
            .enumerate()
            .filter_map(|(at, (first, path, origin))| {
                let end = segments
                    .get(at + 1)
                    .map_or(landed.len(), |(next, _, _)| *next);
                // The screen can open inside a line, whose first row is above it.
                (*first..end)
                    .contains(&from)
                    .then_some(0)
                    .or_else(|| landed[*first..end].iter().find_map(|row| *row))
                    .map(|row| (row, path.clone(), *origin))
            })
            .collect();
        opens
    }

    /// Take the run's total, or that it is still being counted.
    fn sum(&mut self, frame: &mut Frame) -> Result<()> {
        self.churn = frame.churn()?;
        self.counting = self.churn.is_none();
        self.brief = self.counting && frame.count_short();
        Ok(())
    }

    /// Where the viewport starts so the diff's last row rests at the bottom.
    fn last_screenful(
        frame: &mut Frame,
        first: usize,
        stop: usize,
        height: usize,
        room: Option<Room>,
        read: &mut usize,
    ) -> Result<Position> {
        let mut index = stop - 1;
        let mut have = 0usize;
        loop {
            *read += 1;
            let (change, diff) = frame.diff(index)?;
            // `stop` is the walk's own exclusive end, so the blank closing the final
            // file is not counted here any more than it is drawn there.
            let block = block_of(&change.kind, diff, index, stop);
            let pictured = picture_rows(&change.kind, diff, room);
            have += block + pictured;
            if have >= height {
                // A picture's rows are display rows, so a position cannot stand
                // among them: the row is held to the line they hang under, and the
                // bottom clamp then drops what is left above.
                let row = have - height;
                let row = if pictured > 0 {
                    row.min(span_of(&change.kind, diff).saturating_sub(1))
                } else {
                    row
                };
                return Ok(Position {
                    file: index,
                    row,
                    under: 0,
                });
            }
            if index == first {
                return Ok(Position {
                    file: first,
                    row: 0,
                    under: 0,
                });
            }
            index -= 1;
        }
    }

    /// Append this file's rows that fall inside the window.
    fn take_file(
        &mut self,
        file: Changed<'_>,
        mut highlighter: Option<&mut Pass<'_>>,
        history: Option<&History>,
        skip: usize,
        height: usize,
        walked: &mut Walked,
    ) {
        let Walked {
            drawn,
            pins,
            boxed: box_pin,
            hung,
            room,
            blocks: _,
        } = walked;
        let Changed {
            kind,
            origin,
            diff,
            index,
            closes,
            listed,
            notes,
            marks,
            boxed,
            heat,
        } = file;
        let mut n = 0usize;
        let first = self.rows.len();
        // Where each content row landed, on its side and by its number, so a note
        // resolved against the file can be pinned to the row that draws its line.
        // Filled only for a file that carries notes.
        let mut placed: Vec<(Side, u32, usize)> = Vec::new();
        let mut heading: Option<usize> = None;

        // Built for the row when the heading fits, and recorded when it does not and a
        // list exists to read the record.
        if n >= skip {
            let entry = entry_of(kind, origin, diff, history, marks, heat);
            drawn.push((index, entry.clone()));
            heading = Some(self.rows.len());
            self.rows.push(Row::file(entry));
        } else if listed {
            self.recorded += 1;
            // Moved rather than cloned, because there is no row to draw it in.
            drawn.push((index, entry_of(kind, origin, diff, history, marks, heat)));
        }
        n += 1;

        // A labelled block so the block's closing gap has one push site.
        'block: {
            if noted(kind, diff) {
                if n >= skip
                    && self.rows.len() < height
                    && let Some(line) = note_for(kind, diff)
                {
                    let shaped = diff.picture.as_ref().and_then(|picture| {
                        let (width, rows, cell) = (*room)?;
                        crate::pictures::shape(picture, width, rows, cell, true)
                            .map(|shape| (*picture, shape))
                    });
                    match shaped {
                        Some((picture, shape)) => {
                            let key = std::sync::Arc::new(crate::pictures::Key::of(
                                &diff.path, &picture, shape,
                            ));
                            hung.push(Hung {
                                row: self.rows.len(),
                                rows: usize::from(key.shape.rows),
                                file: index,
                                picture,
                                key: key.clone(),
                            });
                            self.rows.push(Row::Sized {
                                line,
                                file: index,
                                picture,
                                key,
                                ready: None,
                            });
                        }
                        None => self.rows.push(Row::Reason(line)),
                    }
                }
                n += 1;
                break 'block;
            }

            for (ordinal, hunk) in diff.hunks.iter().enumerate() {
                // Counted from the other end for the staged run, whose hunks of
                // this file are others with the same numbers.
                let ordinal = match origin {
                    Origin::Unstaged => ordinal,
                    Origin::Staged => usize::MAX - ordinal,
                };
                if self.rows.len() >= height {
                    break 'block;
                }

                // A hunk entirely above the window costs one addition. The
                // line numbers restart from the next hunk's header, so nothing
                // has to be carried across the ones that are skipped.
                let span = hunk_span(hunk);
                if n + span <= skip {
                    n += span;
                    continue;
                }

                if n >= skip {
                    self.rows.push(Row::Hunk {
                        old_start: hunk.old_start,
                        old_lines: hunk.old_lines,
                        new_start: hunk.new_start,
                        new_lines: hunk.new_lines,
                    });
                }
                n += 1;

                // The core carries line numbers per hunk rather than per line,
                // and counts both sides forward from the header in `numbered`.
                for (within, (number, line)) in hunk.numbered().enumerate() {
                    if n >= skip {
                        if self.rows.len() >= height {
                            break 'block;
                        }
                        if !notes.is_empty() || boxed.is_some() {
                            placed.push((Side::of(line.kind), number, self.rows.len()));
                        }
                        self.rows.push(Row::Line {
                            kind: line.kind,
                            number,
                            text: line.text.clone(),
                            emph: line.emph.clone(),
                            // `None` is the plain first frame, and empty spans are
                            // already a legal, drawn state: it is what a file type with
                            // no grammar produces, so the renderer needs no new case
                            // for this.
                            spans: match highlighter.as_deref_mut() {
                                Some(pass) => pass
                                    .spans(
                                        &diff.path,
                                        ordinal,
                                        hunk,
                                        within,
                                        diff.first_line.as_deref(),
                                    )
                                    .to_vec(),
                                None => Vec::new(),
                            },
                        });
                    }
                    n += 1;
                }
            }
        }

        // The blank that closes the block, on the same terms as every row above it.
        if closes && n >= skip && self.rows.len() < height {
            self.rows.push(Row::Gap);
        }

        if self.rows.len() > first {
            self.notes.segments.push((first, diff.path.clone(), origin));
        }
        if !notes.is_empty() {
            pin(pins, &notes, diff, heading, &placed);
        }
        if let Some(stand_in) = boxed {
            *box_pin = place_box(stand_in, diff, heading, &placed);
        }
    }
}

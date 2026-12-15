//! Building a screen's rows: the walk over the files, then the wrap into display rows.

use std::collections::HashMap;

use vigia_core::{Frame, Highlighter, History, Note, Pass, Result, Side, run_of};

use super::blocks::{
    Changed, Room, block_of, block_rows, diff_rows, emph_in, entry_of, gap_rows, hunk_span,
    landing_of, note_for, noted, picture_rows, pictured, span_in, span_of, spans_in,
};
use super::heat::{Scale, heat_of, notes_of};
use super::list::Runs;
use super::notes::{
    Marked, NoteVoice, Noted, Pinned, Section, box_rows, notes_at, pin, place_box, ranged_rows,
};
use super::position::{Aim, Block, Hung, Laid, Position, Walked, position_of, skipped};
use super::{Row, View, Viewport, continues};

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
        Self::collect_noted(frame, highlighter, history, viewport, &[], true, None)
    }

    /// [`View::collect`] with the reader's notes placed under the lines they are
    /// pinned to, as rows when `rows` is set and as marks alone otherwise.
    ///
    /// # Errors
    ///
    /// A file the window reaches cannot be read or measured.
    pub fn collect_noted(
        frame: &mut Frame,
        highlighter: &mut Highlighter,
        history: &History,
        viewport: Viewport,
        notes: &[Note],
        rows: bool,
        note_box: Option<&crate::notes::NoteBox>,
    ) -> Result<Self> {
        let mut view =
            Self::collect_rows(frame, highlighter, history, viewport, notes, rows, note_box)?;
        view.churn = frame.churn()?;
        Ok(view)
    }

    fn collect_rows(
        frame: &mut Frame,
        highlighter: &mut Highlighter,
        history: &History,
        viewport: Viewport,
        notes: &[Note],
        rows: bool,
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
        } = viewport;
        // Off the frame, so a row and the sparkline beside it cannot describe two
        // moments. §11.1 says what a still picture silences and what survives it.
        let watched = frame.standing().reading().is_live();
        let history = watched.then_some(history);
        let notes: &[Note] = if watched { notes } else { &[] };
        let note_box = note_box.filter(|_| watched);
        // One pass, dropped at every exit including the `?`s below, which is what keeps
        // the highlight cache bounded by the viewport. The guard rather than a pair of
        // calls is `vigia_core::Highlighter::pass`'s business and its doc says why.
        let original = highlighter;
        let mut highlighter = original.pass();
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
            rows_above: 0,
            pictured_total: 0,
            pictured_above: 0,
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
            landed: false,
            ended: false,
            read: 0,
            recorded: 0,
            scale: Scale(history.map_or_else(Default::default, History::scales)),
            notes: Noted {
                writable: watched,
                ..Noted::default()
            },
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
        };
        // Whether the position this walk settled on is the diff's *bottom*.
        let landing_content = (wrap && width > 0).then(|| crate::render::content_width(10, width));
        let mut at_bottom = false;
        // Whether the last file the walk touched was drawn to the end of its
        // block. See the assignment for what it is for.
        let mut consumed = false;
        // At most one restart, whichever of the two reasons below triggered it.
        let mut restarted = false;

        // Restarted at most once, and only from [`Self::last_screenful`] below.
        loop {
            let mut overshot = false;

            while index < stop && view.rows.len() < height {
                view.read += 1;
                let (change, diff, heat) = frame.diff_with(index, heat_of)?;
                // Both halves of the tuple are immutable borrows of the same
                // frame, so the kind needs no clone to be read alongside the
                // diff.
                let span = block_of(&change.kind, diff, index, stop);

                // Here, and not in [`crate::App::follow`], because this is where a
                // fresh diff exists.
                if landing && !view.landed {
                    skip = landing_of(&change.kind, diff, height, landing_content);
                    view.landed = true;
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
                    highlight.then_some(&mut highlighter),
                    history,
                    skip,
                    height,
                    &mut walked,
                );
                consumed = view.rows.len() - before == span - asked;
                skip = 0;
                index += 1;
            }

            // Two ways to finish with a body that is not full, and only one
            // of them is obvious.
            let landed_inside = view.landed && view.top.row > 0;
            // A screen that is display-full is not short, however few of the diff's own
            // rows it holds.
            let short = (anchored || landed_inside || single)
                // After the cheap terms, so an ordinary follow frame never pays for it:
                // this walks every collected row and the three conditions above are
                // field reads.
                && view
                    .display_rows(width, wrap, height, &walked, rows, aim)
                    < height
                && view.top
                    != Position {
                        file: first,
                        row: 0,
                        under: 0,
                    };
            if restarted || !(overshot || short) {
                break;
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
            highlighter = original.pass();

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
        }

        // And the clamp has to be re-derived, not remembered.
        let floor = Position {
            file: first,
            row: 0,
            under: 0,
        };
        let at_bottom = at_bottom
            || (index >= stop
                && consumed
                && (anchored || single || (view.top.row > 0 && !view.landed))
                && view.top != floor);

        let trimmed = view.wrap_rows(
            Laid {
                width,
                wrap,
                height,
                at_bottom,
                aim,
            },
            &walked,
            rows,
            highlight.then_some(&mut highlighter),
        );
        view.ended &= index >= stop && consumed;

        // After the walk, because only the walk knows where the diff landed.
        view.take_list(
            frame,
            history,
            list_rows,
            list_follows,
            &walked.drawn,
            &pinned,
        )?;
        view.measure(frame, measured, single, trimmed, room)?;

        Ok(view)
    }

    /// Total the diff's rows, and how many are above this screen, the bottom
    /// clamp's `trimmed` rows counted in so this names the first row *drawn*.
    fn measure(
        &mut self,
        frame: &mut Frame,
        wanted: bool,
        single: bool,
        trimmed: usize,
        room: Option<Room>,
    ) -> Result<()> {
        if !wanted || self.files == 0 {
            return Ok(());
        }
        let current = if self.top.file < self.files {
            pictured(frame, self.top.file, room)
        } else {
            0
        };
        // The top file's picture rows already scrolled past: all of them once
        // the top row is past the file's own rows, else those hung under it.
        let own = if current > 0 {
            span_in(frame, self.top.file)?
        } else {
            0
        };
        let passed = if current == 0 {
            0
        } else if self.top.row >= own {
            current
        } else if self.top.row + 1 == own {
            // Hung under the size line, the line the pictures hang under.
            self.top.under.min(current)
        } else {
            0
        };
        if single {
            self.total_rows = self.current_span;
            self.rows_above = (self.top.row.min(self.current_span) + trimmed).min(self.total_rows);
            self.pictured_total = current;
            self.pictured_above = passed;
            return Ok(());
        }
        self.total_rows = diff_rows(frame)?;

        // Everything before the file the viewport is in, plus how far into it.
        // `frame.height` has already filled the span cache, so this second walk
        // reads nothing.
        let mut above = 0usize;
        for index in 0..self.top.file.min(self.files) {
            above += block_rows(frame, index)?;
        }
        // Clamped, because a position past the end would invert the bar's travel.
        self.rows_above =
            (above + self.top.row.min(self.current_span) + trimmed).min(self.total_rows);
        let (mut pictured_above, mut pictured_total) = (0usize, 0usize);
        if room.is_some() {
            for index in 0..self.files {
                let rows = pictured(frame, index, room);
                pictured_total += rows;
                if index < self.top.file {
                    pictured_above += rows;
                }
            }
        }
        self.pictured_total = pictured_total;
        self.pictured_above = pictured_above + passed;
        Ok(())
    }

    /// How many rows of the terminal the rows this walk has collected would take,
    /// from the step `aim` opens on.
    fn display_rows(
        &self,
        width: usize,
        wrap: bool,
        height: usize,
        walked: &Walked,
        drawn: bool,
        aim: Aim,
    ) -> usize {
        let content = if width == 0 {
            0
        } else {
            let gutter = crate::render::gutter_width(&self.rows, width);
            crate::render::content_width(gutter, width)
        };
        let pieces = |row: &Row| match row {
            Row::Line { text, .. } if wrap && content > 0 => {
                crate::render::breaks_of(text, content, height).len()
            }
            _ => 0,
        };
        let mut under = vec![0usize; self.rows.len()];
        if drawn {
            for pin in &walked.pins {
                under[pin.row] += pin.count(content);
            }
        }
        if let Some(boxed) = &walked.boxed {
            under[boxed.row] += box_rows(boxed, content).0.len();
        }
        for hung in &walked.hung {
            under[hung.row] += hung.rows;
        }
        let costs: Vec<(usize, usize)> = self
            .rows
            .iter()
            .zip(under)
            .map(|(row, under)| (pieces(row), under))
            .collect();
        let total: usize = costs.iter().map(|(pieces, under)| pieces + 1 + under).sum();
        total.saturating_sub(skipped(&costs, &walked.blocks, aim))
    }

    /// Turn logical rows into display rows, record the gutter, and answer the rows
    /// the bottom clamp trimmed off the front while [`Self::top`] still names the
    /// first, or zero once it names the step the screen opens on.
    /// The display rows are a line's continuations and, when `drawn`, the rows of
    /// the notes pinned under it, and both are counted in the same unit.
    fn wrap_rows(
        &mut self,
        laid: Laid,
        walked: &Walked,
        drawn: bool,
        mut pass: Option<&mut Pass<'_>>,
    ) -> usize {
        let Laid {
            width,
            wrap,
            height,
            at_bottom,
            aim,
        } = laid;
        let pins = &walked.pins;
        let blocks = &walked.blocks;
        // Only where a width was passed, so a caller that named none leaves
        // the decision where it has always been. See [`View::gutter`].
        self.gutter = (width > 0).then(|| crate::render::gutter_width(&self.rows, width));
        if height == 0 || self.rows.is_empty() {
            return 0;
        }
        let content = if width == 0 {
            0
        } else {
            crate::render::content_width(self.gutter.unwrap_or(0), width)
        };
        let wrapping = wrap && content > 0;

        // Where each collected row breaks, and how many rows of terminal it therefore
        // takes.
        let breaks: Vec<Vec<usize>> = self
            .rows
            .iter()
            .map(|row| match row {
                Row::Line { text, .. } if wrapping => {
                    crate::render::breaks_of(text, content, height.saturating_add(1))
                }
                _ => Vec::new(),
            })
            .collect();
        // Counted here and built below, only as far as the window reaches: a
        // note can be taller than the pane, and the count is what the clamp
        // needs of the rows it drops.
        let sections: Vec<Vec<Section>> = if drawn {
            pins.iter().map(|pin| pin.sections(content)).collect()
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
            let (rows, caret) = box_rows(boxed, content);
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
        let opens_at = skipped(&costs, blocks, aim);
        let aiming = opens_at > 0 || aim.rise.is_some();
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
        if total == breaks.len() {
            self.ended = total <= height;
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
            return 0;
        }

        // Both clamps as display rows dropped off the front, the only thing
        // either can move.
        // A step's top wins over the clamp: a screen it left short has restarted.
        let mut dropped = if aiming || !at_bottom {
            opens_at
        } else {
            total.saturating_sub(height)
        };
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
        }
        // Whether the last collected row is on screen, which `collect` narrows to
        // the diff's last row.
        self.ended = total.saturating_sub(dropped) <= height;
        let mut from = 0usize;
        let mut above = dropped;
        while from < breaks.len() && above >= cost(from) {
            above -= cost(from);
            from += 1;
        }
        // A trim over hung rows names the step it opens on, so a step up from
        // the end moves one row; over wrapped lines alone it moves nothing stored.
        let trims_hung =
            (0..from).any(|at| costs[at].1 > 0) || above > costs.get(from).map_or(0, |c| c.0);
        let stored = (aiming || (at_bottom && trims_hung)) && from < breaks.len();
        if stored {
            self.top = Position {
                under: above.saturating_sub(breaks[from].len()),
                ..position_of(blocks, from)
            };
            if let Some(block) = blocks.iter().find(|block| block.file == self.top.file) {
                self.current_span = block.span;
            }
        }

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
        // A trim over wrapped lines alone leaves [`Self::top`] where it was,
        // which keeps the wrapped end of the diff a place a reader can leave.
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
                    // A line taller than the pane is the one case a mark is still honest.
                    let taller_than_pane = breaks[at].len() + 1 > height;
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
                        let last = out.len() + 1 == height && piece + 1 < cuts.len();
                        let cut = if last && taller_than_pane {
                            text.len()
                        } else {
                            cut
                        };
                        let kept = spans_in(&spans, start, cut);
                        let kept_emph = emph_in(&emph, start, cut);
                        let slice = text[start..cut].to_owned();
                        if piece == 0 {
                            landed[at] = Some(out.len());
                            self.steps.push(position_of(blocks, at));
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
                        self.steps.push(position_of(blocks, at));
                        out.push(row);
                    }
                }
            }
            // The first hung row this logical row keeps, counted from one.
            let mut hung_step = skip + 1;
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
                        pins[i].rows_in(content, &sections[i], from, want, pass.as_deref_mut());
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
                self.steps.push(Position {
                    under: hung_step,
                    ..position_of(blocks, at)
                });
                hung_step += 1;
                out.push(note_row);
            }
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
                landed[*first..end]
                    .iter()
                    .find_map(|row| *row)
                    .map(|row| (row, path.clone(), *origin))
            })
            .collect();
        // A stored top already names the first logical row drawn.
        if stored { 0 } else { from }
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

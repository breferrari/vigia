//! One screenful, and nothing more than one screenful.

mod blocks;
mod heat;
mod list;
mod notes;
mod position;

use std::collections::HashMap;

use vigia_core::{
    Churn, Frame, HISTORY_BUCKETS, Highlighter, History, LineKind, LineRef, Note, Origin, Pass,
    Recency, Result, Side, Span, run_of,
};

pub(crate) use self::blocks::letter;
use self::blocks::{
    Changed, Room, block_of, emph_in, entry_of, gap_rows, hunk_span, landing_of, note_for, noted,
    picture_rows, pictured, span_of, spans_in,
};
pub use self::blocks::{block_rows, diff_rows, rows_in, rows_of, span_in};
pub use self::heat::{FileNotes, HEAT_BUCKETS, HeatBucket, NoteMark, Scale};
use self::heat::{heat_of, notes_of};
use self::list::Runs;
pub use self::list::{ListRow, Slot, file_at, last_top, list_plan, list_rows_wanted};
pub use self::notes::{BOX_FRAME, BOX_ROWS, BoxPart, Marked, NoteLead, Noted};
use self::notes::{NoteVoice, Pinned, Section, box_rows, notes_at, pin, place_box, ranged_rows};
pub use self::position::Position;
use self::position::{Aim, Block, Hung, Laid, Walked, position_of, skipped};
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
    /// One display row of a changed image's pictures, under its size line. A
    /// display row the bar does not count, as [`Row::Note`] is.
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
    /// A display row the bar does not count, exactly as [`Row::Wrap`] is.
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
        state: &'static str,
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

    /// Whether this is a display row the bar does not count: a continuation, a
    /// note row, a row of the box or a picture's. The bar's question and not the copy's: a
    /// `Wrap` is the line above it cut, and a `Note` is not that line at all.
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
    /// Rows the whole diff is, every changed file counted.
    pub total_rows: usize,
    /// What the whole run changed, or `None` while a changed file is unmeasured.
    /// On the view, since the chrome is built before this collect.
    pub churn: Option<Churn>,
    /// Rows of the whole diff above this screen's top row.
    pub rows_above: usize,
    /// Every changed image's picture rows, which the scrollbar counts beside
    /// [`Self::total_rows`], so its thumb is the screen's share.
    pub pictured_total: usize,
    /// The picture rows above the screen, beside [`Self::rows_above`].
    pub pictured_above: usize,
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
}

impl View {
    /// The position of every row a step can open on, in screen order. A wrapped
    /// line's continuations are not steps.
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
        let Row::Line { kind, number, .. } = &self.rows[head] else {
            return None;
        };
        let path = self
            .notes
            .segments
            .iter()
            .rev()
            .find(|(at, _, _)| *at <= head)
            .map(|(_, path, origin)| (path.clone(), *origin))?;
        Some(Anchor {
            path: path.0,
            side: Side::of(*kind),
            line: *number,
            text: self.line_at(head),
            first: None,
            origin: path.1,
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

    /// The diff's rows with its pictures', which the scrollbar measures.
    pub fn bar_total(&self) -> usize {
        self.total_rows + self.pictured_total
    }

    /// [`Self::rows_above`] with the picture rows above the screen.
    pub fn bar_above(&self) -> usize {
        (self.rows_above + self.pictured_above).min(self.bar_total())
    }

    /// [`Self::shown`] with the picture rows on screen, the scrollbar's measure.
    pub fn bar_shown(&self) -> usize {
        self.shown()
            + self
                .rows
                .iter()
                .filter(|row| matches!(row, Row::Picture { .. }))
                .count()
    }

    /// Rows of the diff this screen holds: §11.1's *screenful*, the line a trimmed
    /// bottom opens inside counted so this is the trim's exact complement. Only a
    /// continuation counts: a note over the top edge leaves its line wholly above.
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

#[cfg(test)]
mod tests {
    //! The heat projection, the follow landing and the box's own wrap, tested
    //! as the arithmetic they are.

    use vigia_core::{ChangeKind, FileDiff, Hunk, ImageSide, Line, Picture};

    use super::blocks::{file_size, size_line};
    use super::notes::{BoxPin, Pin, answer_of, caret_in, prose_pieces};
    use super::*;

    /// A box holding `lines` with the caret at `cursor`, placed on row zero.
    fn boxed(lines: &[&str], cursor: (usize, usize)) -> BoxPin {
        BoxPin {
            row: 0,
            marks: true,
            from: None,
            label: "src/watch.rs:5".to_owned(),
            to: None,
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
                        word: "sent",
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

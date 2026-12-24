//! One screenful, and nothing more than one screenful.

use std::borrow::Cow;
use std::collections::HashMap;

use vigia_core::{
    ChangeKind, Churn, FileDiff, Frame, Freshness, HISTORY_BUCKETS, Highlighter, History, Hunk,
    ImageSide, LineKind, LineRef, Note, Origin, Pass, Picture, Placement, Recency, Rediff, Result,
    SPARK_GROUPS, Side, Span, Status, first_of, resolve, run_of,
};

use crate::quote::{Chunk, CodeRow, Run};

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

/// One row of the pinned list's window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListRow {
    /// A run's separator: `──  staged  2 ─────`.
    Group {
        /// Which run begins here.
        origin: Origin,
        /// How many files that run holds in total, not how many are visible.
        count: usize,
    },
    /// A changed file.
    File(Box<FileEntry>),
}

impl ListRow {
    /// The file this row draws, or `None` for a run separator.
    pub fn entry(&self) -> Option<&FileEntry> {
        match self {
            Self::File(entry) => Some(entry),
            Self::Group { .. } => None,
        }
    }
}

impl From<FileEntry> for ListRow {
    fn from(entry: FileEntry) -> Self {
        Self::File(Box::new(entry))
    }
}

/// One row of the plan, before any file has been diffed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// A run's separator.
    Group {
        /// Which run begins here.
        origin: Origin,
        /// How many files that run holds in total.
        count: usize,
    },
    /// The file at this index in `Frame::files`.
    File(usize),
}

/// The rows the pinned list draws for a window of `rows` starting at file `top`.
pub fn list_plan(files: &[vigia_core::FileChange], top: usize, rows: usize) -> Vec<Slot> {
    plan_with(files, Runs::of(files), top, rows)
}

/// Rows the pinned list wants, which is its files plus its separators.
pub fn list_rows_wanted(files: &[vigia_core::FileChange]) -> usize {
    let runs = Runs::of(files);
    files.len() + runs.separators()
}

/// How many files each run holds, counted once.
#[derive(Debug, Clone, Copy)]
struct Runs {
    unstaged: usize,
    staged: usize,
}

impl Runs {
    /// Counted by scanning, because a slice does not carry the boundary.
    fn of(files: &[vigia_core::FileChange]) -> Self {
        let staged = files
            .iter()
            .filter(|change| change.origin == Origin::Staged)
            .count();
        Self {
            unstaged: files.len() - staged,
            staged,
        }
    }

    /// The runs, from the boundary [`vigia_core::Frame::advance`] recorded.
    fn at(files: &[vigia_core::FileChange], staged_at: usize) -> Self {
        Self {
            unstaged: staged_at,
            staged: files.len() - staged_at,
        }
    }

    /// Whether the list draws run separators at all.
    fn grouped(self) -> bool {
        self.staged > 0
    }

    /// How many separators a grouped list draws: one per run that has files.
    fn separators(self) -> usize {
        if !self.grouped() {
            return 0;
        }
        usize::from(self.unstaged > 0) + usize::from(self.staged > 0)
    }

    fn count(self, origin: Origin) -> usize {
        match origin {
            Origin::Unstaged => self.unstaged,
            Origin::Staged => self.staged,
        }
    }
}

/// [`list_plan`], with the run counts already taken.
fn plan_with(files: &[vigia_core::FileChange], runs: Runs, top: usize, rows: usize) -> Vec<Slot> {
    let mut plan = Vec::with_capacity(rows);
    if rows == 0 || top >= files.len() {
        return plan;
    }
    let grouped = runs.grouped();

    let mut run: Option<Origin> = None;
    for (index, change) in files.iter().enumerate().skip(top) {
        if plan.len() == rows {
            break;
        }
        // A run's label is drawn before any of its files, without exception.
        if grouped && run != Some(change.origin) {
            if plan.len() == rows {
                break;
            }
            plan.push(Slot::Group {
                origin: change.origin,
                count: runs.count(change.origin),
            });
            run = Some(change.origin);
        }
        if plan.len() == rows {
            break;
        }
        plan.push(Slot::File(index));
    }
    plan
}

/// Whether a window of `rows` drawn rows starting at `top` draws `file`.
fn draws_file(
    files: &[vigia_core::FileChange],
    runs: Runs,
    top: usize,
    rows: usize,
    file: usize,
) -> bool {
    plan_with(files, runs, top, rows)
        .iter()
        .any(|slot| matches!(slot, Slot::File(at) if *at == file))
}

/// The smallest top a window of `rows` drawn rows can start at and still draw
/// `file`.
fn top_showing(files: &[vigia_core::FileChange], runs: Runs, file: usize, rows: usize) -> usize {
    if rows == 0 || files.is_empty() {
        return 0;
    }
    let file = file.min(files.len() - 1);
    let draws = |top: usize| draws_file(files, runs, top, rows, file);
    let floor = file.saturating_sub(rows);
    let mut best = file;
    for top in (floor..file).rev() {
        if !draws(top) {
            break;
        }
        best = top;
    }
    best
}

/// The last top a window of `rows` drawn rows can start at and still show the
/// last file, which is the tightest such top rather than the largest.
pub fn last_top(files: &[vigia_core::FileChange], rows: usize) -> usize {
    if files.is_empty() {
        return 0;
    }
    top_showing(files, Runs::of(files), files.len() - 1, rows)
}

/// The window a list following the diff should show, given where the diff is.
pub fn following_top(
    files: &[vigia_core::FileChange],
    from: usize,
    current: usize,
    rows: usize,
) -> usize {
    if files.is_empty() || rows == 0 {
        return 0;
    }
    let runs = Runs::of(files);
    if draws_file(files, runs, from, rows, current) {
        return from;
    }
    if current < from {
        // Off the top: the window starts on it.
        return current;
    }
    // Off the bottom: the smallest window that reaches it, so it lands on the
    // last row rather than the first and the rows above it stay on screen.
    top_showing(files, runs, current, rows)
}

/// The file a drawn list row addresses, or `None` for a separator.
pub fn file_at(
    files: &[vigia_core::FileChange],
    top: usize,
    rows: usize,
    row: usize,
) -> Option<usize> {
    match list_plan(files, top, rows).get(row) {
        Some(Slot::File(index)) => Some(*index),
        _ => None,
    }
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

/// Which of a note's two texts a row is part of, and so where one line ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoteVoice {
    Reader,
    Agent,
}

/// What a note row draws at the content origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteLead {
    /// The enclosure's top edge.
    Top,
    /// The reader's words, between its two sides.
    Body,
    /// The bottom edge, carrying the word.
    Bottom,
    /// The rung below the enclosure, on a pane too narrow to hold one.
    Bar,
    /// The arrow on the first row of the agent's line.
    Reply,
    /// Nothing, under a continued arrow.
    Blank,
}

impl NoteLead {
    /// Which text this row is part of; `None` on the rows drawing the frame.
    fn voice(self) -> Option<NoteVoice> {
        match self {
            // The enclosure's body and the narrow rung's are one text at two widths.
            Self::Body | Self::Bar => Some(NoteVoice::Reader),
            Self::Reply | Self::Blank => Some(NoteVoice::Agent),
            Self::Top | Self::Bottom => None,
        }
    }
}

/// One row of the note box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoxPart {
    /// The top edge, carrying the anchor.
    Top {
        /// `path:line`, whole; the painter elides it to the edge's room.
        label: String,
        /// Who the note goes to, when there is a choice of session.
        to: Option<String>,
    },
    /// One row of the reader's text, between the box's sides.
    Body {
        /// This row's piece, already broken at the box's inner width.
        text: String,
        /// The column the caret stands in, on the one row that holds it.
        caret: Option<usize>,
    },
    /// The bottom edge, carrying the keys.
    Bottom {
        /// Whether Tab chooses who the note goes to.
        aimed: bool,
        /// What Enter does with the note.
        enter: crate::notes::Enter,
    },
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

/// A display row that carries a note's mark, and whose note it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marked {
    /// Index into [`View::rows`].
    pub row: usize,
    /// The note's id, which is what a click on the row withdraws.
    pub id: String,
    /// Whether the note has no body, so the row draws the icon rather than
    /// its number in the icon's ink: nothing else on screen says it is marked.
    pub bare: bool,
}

/// What this screen knows about the reader's notes beyond the rows themselves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Noted {
    /// Whether a note can be written here: B21's agent cannot act on a past commit.
    pub writable: bool,
    /// Every row carrying a mark, in row order.
    pub marked: Vec<Marked>,
    /// The first row of each file's rows on this screen, that file's path and
    /// the run it was drawn in, so a row can be traced to the entry it is in
    /// without a heading on screen.
    pub segments: Vec<(usize, String, Origin)>,
    /// Notes whose file is not in the diff, drawn nowhere and counted in the
    /// footer.
    pub adrift: usize,
    /// The row of the line the note box is open under, when that line is on
    /// this screen, so the number keeps the note's ink while the box is up.
    pub boxed: Option<usize>,
    /// Rows inside a range above the line its note hangs under, which carry
    /// the note's ink and are no target for reopening it.
    pub ranged: Vec<usize>,
}

impl Noted {
    /// The file the row at `offset` belongs to, and the run it was drawn in.
    pub(crate) fn segment_at(&self, offset: usize) -> Option<(&str, Origin)> {
        self.segments
            .iter()
            .rev()
            .find(|(first, _, _)| *first <= offset)
            .map(|(_, path, origin)| (path.as_str(), *origin))
    }
}

/// Columns a note row spends before its text: the lead and its gap.
const NOTE_LEAD: usize = 2;

/// Body rows the note box grows to before it scrolls inside itself.
pub const BOX_ROWS: usize = 4;

/// Columns the box's two sides and their gaps cost a body row.
pub const BOX_FRAME: usize = 4;

/// The note box as the walk places it, before the display pass makes its rows.
#[derive(Debug, Clone)]
struct BoxPin {
    /// Index into the logical rows.
    row: usize,
    /// Whether `row` is the anchored line rather than the file's heading.
    marks: bool,
    /// The logical row the range begins on, when it covers more than `row`.
    from: Option<usize>,
    /// `path:line` or `path:first-last`, for the top edge.
    label: String,
    /// Who the note goes to, when the box names it.
    to: Option<String>,
    /// Whether Tab chooses another.
    choice: bool,
    /// What Enter does with the note.
    enter: crate::notes::Enter,
    lines: Vec<String>,
    /// As a line and a character within it.
    cursor: (usize, usize),
}

/// A note the walk placed on a logical row, before the display pass draws it.
#[derive(Debug, Clone)]
struct Pin {
    /// Index into the logical rows.
    row: usize,
    id: String,
    /// The file the note is on, whose grammar a block with no fence name takes.
    path: String,
    body: String,
    reply: Option<Answer>,
    /// The word on the last body row.
    word: Cow<'static, str>,
    /// Whether the note's line was edited under it, which dims its rows.
    faded: bool,
    /// Whether `row` is the note's own line, which carries the mark, rather than
    /// the file's heading.
    marks: bool,
    /// The logical row the range begins on, when it covers more than `row`.
    from: Option<usize>,
    /// Whether the agent has resolved it, so its reply alone is drawn, or its
    /// body where the agent left no reply.
    resolved: bool,
}

/// Resolved where the notes are placed. A quoted block is parsed where the rows
/// are kept, in [`Answer::rows_in`], as far as the last line the clamp draws.
#[derive(Debug, Clone)]
struct Answer {
    /// What the agent wrote, whole. B20 sends that rather than what was drawn,
    /// so the copy reads this and never the rows, which dropped the markup.
    text: String,
    parts: Vec<Part>,
}

/// A [`crate::quote::Chunk`], its block numbered among the answer's so the
/// highlighter keeps one parse per block.
#[derive(Debug, Clone)]
enum Part {
    Prose(String),
    Code {
        token: Option<String>,
        ordinal: usize,
        lines: Vec<String>,
    },
}

impl Answer {
    /// Rows the answer takes at `room` columns, counted without building one.
    fn count(&self, room: usize) -> usize {
        self.parts
            .iter()
            .map(|part| match part {
                Part::Prose(text) => prose_count(text, room, true),
                Part::Code { lines, .. } => crate::quote::code_row_count(lines, room),
            })
            .sum()
    }

    /// Keeps every block's parse, so a block whose rows are off the window this
    /// frame is not swept, and a grammar it waits for is still demanded.
    fn keep(&self, pass: &mut Pass<'_>, id: &str, path: &str) {
        for part in &self.parts {
            if let Part::Code {
                token,
                ordinal,
                lines,
            } = part
            {
                pass.hold(id, *ordinal, token.as_deref(), path, lines);
            }
        }
    }

    /// The answer's rows from the `skip`th, at most `take` of them. A quoted
    /// block in the window has its grammar asked as far as its last drawn line,
    /// and draws plain with no pass to ask.
    fn rows_in(
        &self,
        room: usize,
        skip: usize,
        take: usize,
        mut pass: Option<&mut Pass<'_>>,
        id: &str,
        path: &str,
    ) -> Vec<CodeRow> {
        let mut out = Vec::new();
        // Rows walked so far, which is every row of a part the window is past.
        let mut passed = 0usize;
        for part in &self.parts {
            if out.len() >= take {
                break;
            }
            let (from, want) = (skip.saturating_sub(passed), take - out.len());
            passed += match part {
                Part::Prose(text) => {
                    let (rows, walked) = prose_rows_in(text, room, true, from, want);
                    out.extend(rows);
                    walked
                }
                Part::Code {
                    token,
                    ordinal,
                    lines,
                } => {
                    let window = crate::quote::code_window(lines, room, from, want);
                    let spans: &[Vec<Span>] = match pass.as_deref_mut() {
                        Some(pass) if window.end > 0 => {
                            pass.quoted_to(id, *ordinal, token.as_deref(), path, lines, window.end)
                        }
                        _ => &[],
                    };
                    let walked = window.walked;
                    out.extend(crate::quote::code_rows_of(lines, spans, window));
                    walked
                }
            };
        }
        out
    }
}

/// Every row `text` breaks into at `room` columns, in order, as the paragraph
/// it is a piece of, the piece, and the paragraph's runs where `inlined`
/// unwrapped its backticks. `each` answers whether to go on, so a count and a
/// window are one walk stopped at different rows.
fn prose_walk(
    text: &str,
    room: usize,
    inlined: bool,
    mut each: impl FnMut(&str, std::ops::Range<usize>, &[Run]) -> bool,
) {
    for paragraph in crate::quote::lines_of(text) {
        let paragraph = crate::render::detabbed(paragraph);
        let (paragraph, runs) = if inlined {
            crate::quote::inline(&paragraph)
        } else {
            (std::borrow::Cow::Borrowed(&*paragraph), Vec::new())
        };
        for piece in prose_pieces(&paragraph, room) {
            if !each(&paragraph, piece, &runs) {
                return;
            }
        }
    }
}

/// Rows `text` takes at `room` columns.
fn prose_count(text: &str, room: usize, inlined: bool) -> usize {
    let mut rows = 0usize;
    prose_walk(text, room, inlined, |_, _, _| {
        rows += 1;
        true
    });
    rows
}

/// Columns the last row of `text` takes at `room` columns.
fn last_prose_width(text: &str, room: usize) -> usize {
    let mut last = 0usize;
    prose_walk(text, room, false, |paragraph, piece, _| {
        last = crate::render::width_of(&paragraph[piece]);
        true
    });
    last
}

/// `text` from the `skip`th row, at most `take` rows, and how many rows the
/// walk passed, which is every row where the window did not fill. The runs are
/// the paragraph's backticked stretches where `inlined`, and none for the
/// reader's own words: a backtick they typed is a character they typed.
fn prose_rows_in(
    text: &str,
    room: usize,
    inlined: bool,
    skip: usize,
    take: usize,
) -> (Vec<CodeRow>, usize) {
    let mut out = Vec::new();
    let mut at = 0usize;
    prose_walk(text, room, inlined, |paragraph, piece, runs| {
        if at >= skip {
            out.push(CodeRow {
                text: paragraph[piece.clone()].to_owned(),
                runs: crate::quote::rebase(runs, &piece),
                indent: 0,
            });
        }
        at += 1;
        out.len() < take
    });
    (out, at)
}

/// Where one paragraph breaks into rows of at most `room` columns, as byte
/// ranges: the blank a break drops sits between two ranges and inside neither.
fn prose_pieces(text: &str, room: usize) -> Vec<std::ops::Range<usize>> {
    let mut pieces = Vec::new();
    let mut start = 0;
    while room > 0 && crate::render::width_of(&text[start..]) > room {
        let rest = &text[start..];
        let Some(cut) = crate::render::split_at(rest, room) else {
            break;
        };
        let at = if rest[cut..].starts_with(' ') {
            cut
        } else {
            match rest[..cut].rfind(' ') {
                Some(space) if space > 0 => space,
                _ => cut,
            }
        };
        pieces.push(start..start + at);
        let dropped = rest[at..].len() - rest[at..].trim_start_matches(' ').len();
        start += at + dropped;
    }
    pieces.push(start..text.len());
    pieces
}

/// The piece the caret stands on and its column there, for a cursor `col`
/// characters into `line`. A caret past a row's room takes the head of the next
/// piece, which the caller makes when none follows, and that covers the blanks
/// a break dropped: a break lands on one only past the room already.
fn caret_in(
    line: &str,
    pieces: &[std::ops::Range<usize>],
    col: usize,
    inner: usize,
) -> (usize, usize) {
    let at = line
        .char_indices()
        .nth(col)
        .map_or(line.len(), |(index, _)| index);
    let piece = pieces
        .iter()
        .rposition(|range| range.start <= at)
        .unwrap_or(0);
    let range = &pieces[piece];
    let column = crate::render::width_of(&line[range.start..at.max(range.start)]);
    if column >= inner {
        (piece + 1, 0)
    } else {
        (piece, column)
    }
}

/// The rows the box takes under a content width of `content`, and which of
/// them carries the caret, which the clamp keeps on screen. None at a width
/// that leaves the body no column between the box's two sides.
fn box_rows(pin: &BoxPin, content: usize) -> (Vec<Row>, usize) {
    if content <= BOX_FRAME {
        return (Vec::new(), 0);
    }
    let inner = content - BOX_FRAME;
    let (cursor_line, cursor_col) = pin.cursor;
    let mut body: Vec<(String, Option<usize>)> = Vec::new();
    let mut caret_row = 0;
    for (index, line) in pin.lines.iter().enumerate() {
        let pieces = prose_pieces(line, inner);
        let first = body.len();
        body.extend(
            pieces
                .iter()
                .map(|range| (line[range.clone()].to_owned(), None)),
        );
        if index == cursor_line {
            let (piece, column) = caret_in(line, &pieces, cursor_col, inner);
            if piece >= pieces.len() {
                body.push((String::new(), None));
            }
            caret_row = first + piece;
            body[caret_row].1 = Some(column);
        }
    }
    // The box holds `BOX_ROWS` rows and the caret's is always one of them: past
    // the cap the body scrolls so the caret rests on the last row drawn.
    let top = caret_row.saturating_sub(BOX_ROWS - 1);
    let mut rows = vec![Row::Box {
        part: BoxPart::Top {
            label: pin.label.clone(),
            to: pin.to.clone(),
        },
    }];
    rows.extend(
        body.into_iter()
            .skip(top)
            .take(BOX_ROWS)
            .map(|(text, caret)| Row::Box {
                part: BoxPart::Body { text, caret },
            }),
    );
    rows.push(Row::Box {
        part: BoxPart::Bottom {
            aimed: pin.choice,
            enter: pin.enter,
        },
    });
    // The window above always holds the caret's row, since it begins at most
    // `BOX_ROWS` back from it, and the top edge stands before them all.
    (rows, 1 + caret_row - top)
}

/// One row of `pin`'s in the note's own ink; `last` marks where its status word
/// is drawn. Every row but the agent's line, the only one that can hold code.
fn row(rows: &mut Vec<Row>, pin: &Pin, lead: NoteLead, text: String, last: bool) {
    answer_row(
        rows,
        pin,
        lead,
        CodeRow {
            text,
            runs: Vec::new(),
            indent: 0,
        },
        last,
    );
}

fn answer_row(rows: &mut Vec<Row>, pin: &Pin, lead: NoteLead, drawn: CodeRow, last: bool) {
    rows.push(Row::Note {
        id: pin.id.clone(),
        lead,
        text: drawn.text,
        runs: drawn.runs,
        indent: drawn.indent,
        state: pin.word.clone(),
        last,
        faded: pin.faded,
    });
}

/// The widths a note draws at under a content width of `content`: the room
/// beside the lead, whether the body is boxed, and the room inside the box.
fn note_widths(word: &str, content: usize) -> (usize, bool, usize) {
    (
        content.saturating_sub(NOTE_LEAD),
        content >= crate::render::edge_width(word),
        content.saturating_sub(BOX_FRAME),
    )
}

/// One stretch of a note's rows, with how many it has.
#[derive(Debug, Clone, Copy)]
enum Section {
    Top,
    Body(usize),
    Bottom,
    /// The narrow rung's body, and whether the word takes a row of its own.
    Bar {
        rows: usize,
        own: bool,
    },
    Reply(usize),
}

impl Section {
    fn rows(self) -> usize {
        match self {
            Self::Top | Self::Bottom => 1,
            Self::Body(rows) | Self::Reply(rows) => rows,
            Self::Bar { rows, own } => rows + usize::from(own),
        }
    }

    /// Rows a note's sections take together.
    fn total(sections: &[Self]) -> usize {
        sections.iter().map(|section| section.rows()).sum()
    }
}

/// What the window keeps of a section of `count` rows that starts `passed` rows
/// in, as the section's own skip and take, or `None` where it keeps nothing:
/// `have` rows are built already.
fn section_window(
    passed: usize,
    count: usize,
    skip: usize,
    take: usize,
    have: usize,
) -> Option<(usize, usize)> {
    (passed + count > skip && have < take).then(|| (skip.saturating_sub(passed), take - have))
}

impl Pin {
    /// Whether the word takes a row of its own under the bar: the last body row
    /// has no room for it, and the reader's words are never cut to fit it.
    fn word_takes_a_row(&self, room: usize) -> bool {
        let last = last_prose_width(&self.body, room);
        let gap = usize::from(last > 0);
        let word = crate::render::width_of(&self.word);
        word <= room && last + gap + word > room
    }

    /// Whether the body is drawn, which is every note but a resolved one that
    /// carries an answer.
    fn draws_body(&self) -> bool {
        !self.resolved || self.reply.is_none()
    }

    /// The note's rows as sections in draw order, counted without building a
    /// row. The count sums them and the build walks them.
    fn sections(&self, content: usize) -> Vec<Section> {
        let (room, boxed, inner) = note_widths(&self.word, content);
        let mut out = Vec::new();
        if self.draws_body() {
            if boxed {
                out.extend([
                    Section::Top,
                    Section::Body(prose_count(&self.body, inner, false)),
                    Section::Bottom,
                ]);
            } else {
                out.push(Section::Bar {
                    rows: prose_count(&self.body, room, false),
                    own: self.word_takes_a_row(room),
                });
            }
        }
        if let Some(reply) = &self.reply {
            out.push(Section::Reply(reply.count(room)));
        }
        out
    }

    /// The display rows this note takes under a content width of `content`.
    fn count(&self, content: usize) -> usize {
        Section::total(&self.sections(content))
    }

    /// The display rows of this note from the `skip`th, at most `take` of them,
    /// walking `sections` as [`Self::sections`] gave them.
    fn rows_in(
        &self,
        content: usize,
        sections: &[Section],
        skip: usize,
        take: usize,
        mut pass: Option<&mut Pass<'_>>,
    ) -> Vec<Row> {
        let (room, _, inner) = note_widths(&self.word, content);
        let mut rows = Vec::new();
        let mut passed = 0usize;
        for &section in sections {
            if let Some((from, want)) =
                section_window(passed, section.rows(), skip, take, rows.len())
            {
                match section {
                    Section::Top => row(&mut rows, self, NoteLead::Top, String::new(), false),
                    Section::Bottom => {
                        row(
                            &mut rows,
                            self,
                            NoteLead::Bottom,
                            self.word.clone().into_owned(),
                            true,
                        );
                    }
                    Section::Body(_) => {
                        for piece in prose_rows_in(&self.body, inner, false, from, want).0 {
                            row(&mut rows, self, NoteLead::Body, piece.text, false);
                        }
                    }
                    Section::Bar { rows: body, own } => {
                        let mut texts: Vec<String> =
                            prose_rows_in(&self.body, room, false, from, want)
                                .0
                                .into_iter()
                                .map(|piece| piece.text)
                                .collect();
                        // The word's own row is the one past the body's last.
                        if own && texts.len() < want {
                            texts.push(String::new());
                        }
                        let count = body + usize::from(own);
                        for (piece, text) in texts.into_iter().enumerate() {
                            row(
                                &mut rows,
                                self,
                                NoteLead::Bar,
                                text,
                                from + piece + 1 == count,
                            );
                        }
                    }
                    Section::Reply(_) => {
                        let Some(reply) = &self.reply else {
                            continue;
                        };
                        let drawn = reply.rows_in(
                            room,
                            from,
                            want,
                            pass.as_deref_mut(),
                            &self.id,
                            &self.path,
                        );
                        for (piece, drawn) in drawn.into_iter().enumerate() {
                            let lead = if from + piece == 0 {
                                NoteLead::Reply
                            } else {
                                NoteLead::Blank
                            };
                            answer_row(&mut rows, self, lead, drawn, false);
                        }
                    }
                }
            }
            passed += section.rows();
        }
        rows
    }
}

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

/// The maps a file's mark is resolved through: every note by the path it was
/// written on, and the entry [`run_of`] gave each note whose path is in two runs.
struct Pinned<'n> {
    by_path: &'n HashMap<&'n str, Vec<&'n Note>>,
    chosen: &'n HashMap<&'n str, usize>,
}

/// Every note the entry at `index` holds, less the ones [`run_of`] gave to another
/// entry. Shared, because a rename answers to two paths and a run to two entries.
fn notes_at<'n>(
    change: &vigia_core::FileChange,
    index: usize,
    pinned: &Pinned<'n>,
) -> Vec<&'n Note> {
    if pinned.by_path.is_empty() {
        return Vec::new();
    }
    let mut held: Vec<&Note> = Vec::new();
    for path in change.paths() {
        if let Some(found) = pinned.by_path.get(path) {
            held.extend(found.iter().copied());
        }
    }
    if !pinned.chosen.is_empty() {
        held.retain(|note| {
            pinned
                .chosen
                .get(note.id.as_str())
                .is_none_or(|&at| at == index)
        });
    }
    held
}

/// `reply` split into words and quoted blocks. The ordinal is the block's place
/// among this answer's, so an answer can quote twice and each half keep a parse.
/// Nothing is parsed here: the rows the clamp keeps ask for their grammar.
fn answer_of(reply: &str) -> Answer {
    let mut parts = Vec::new();
    let mut ordinal = 0usize;
    for chunk in crate::quote::chunks(reply) {
        match chunk {
            Chunk::Prose(text) => parts.push(Part::Prose(text)),
            Chunk::Code { token, lines } => {
                parts.push(Part::Code {
                    token,
                    ordinal,
                    lines,
                });
                ordinal += 1;
            }
        }
    }
    // A resolved note draws its answer and nothing else, so an answer with no
    // rows of its own draws one empty row rather than leaving the pane.
    if parts
        .iter()
        .all(|part| matches!(part, Part::Code { lines, .. } if lines.is_empty()))
    {
        parts.push(Part::Prose(String::new()));
    }
    Answer {
        text: reply.to_owned(),
        parts,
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
fn notes_of(diff: &FileDiff, notes: &[&Note]) -> FileNotes {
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
fn heat_of(diff: &FileDiff) -> [HeatBucket; HEAT_BUCKETS] {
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

/// Where the top of the viewport sits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Position {
    /// Index into [`vigia_core::Frame::files`].
    pub file: usize,
    /// Rows of that file already scrolled past.
    pub row: usize,
    /// Rows of the screen under that row's first already scrolled past: the
    /// rest of a wrapped line, then its note box, picture and note rows. Zero is
    /// the row itself.
    pub under: usize,
}

/// What [`Position::under`] counted on the frame that resolved it, so another
/// width finds the same place in the line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cut {
    /// Rows the line continued on.
    pieces: usize,
    /// The byte the reader last scrolled to. Kept across widths, even where no
    /// row starts there.
    byte: usize,
}

/// The notes a collect places under their lines.
#[derive(Debug, Clone, Copy)]
pub struct Placing<'n> {
    /// The notes.
    pub notes: &'n [Note],
    /// What each says on its frame, by id. One with no entry says its state.
    pub words: &'n HashMap<String, String>,
    /// Whether they are drawn as marks alone, with no rows of their own.
    pub hidden: bool,
}

impl Default for Placing<'_> {
    fn default() -> Self {
        static NONE: std::sync::LazyLock<HashMap<String, String>> =
            std::sync::LazyLock::new(HashMap::new);
        Self {
            notes: &[],
            words: &NONE,
            hidden: false,
        }
    }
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

/// The letter shown for a kind of change.
pub(crate) fn letter(kind: &ChangeKind) -> char {
    match kind {
        ChangeKind::Added => 'A',
        ChangeKind::Modified => 'M',
        ChangeKind::Removed => 'D',
        ChangeKind::Renamed { .. } => 'R',
        ChangeKind::Copied { .. } => 'C',
        ChangeKind::TypeChange => 'T',
        ChangeKind::Conflict => 'U',
        ChangeKind::IntentToAdd => 'I',
    }
}

/// Whether a file draws a one-line stand-in rather than hunks, without building
/// the line: [`note_for`] formats an image's.
fn noted(kind: &ChangeKind, diff: &FileDiff) -> bool {
    matches!(kind, ChangeKind::Conflict | ChangeKind::TypeChange)
        || diff.unreadable.is_some()
        || diff.binary
}

/// The one-line stand-in for a file with no line-level diff, if it needs one.
fn note_for(kind: &ChangeKind, diff: &FileDiff) -> Option<String> {
    if !noted(kind, diff) {
        return None;
    }
    match kind {
        ChangeKind::Conflict => Some("unresolved conflict".to_owned()),
        ChangeKind::TypeChange => Some("type changed".to_owned()),
        _ => diff
            .unreadable
            .clone()
            .or_else(|| diff.picture.as_ref().and_then(size_line))
            .or_else(|| diff.binary.then(|| "binary".to_owned())),
    }
}

/// What a changed image is, in one line: `PNG 1242×2688 · 731 KiB → 748 KiB`.
/// A part the two sides share is said once.
fn size_line(picture: &Picture) -> Option<String> {
    let size = |side: &ImageSide| {
        // A PDF's size is its page's, in points.
        let unit = if side.format == vigia_core::Format::Pdf {
            " pt"
        } else {
            ""
        };
        format!("{}×{}{unit}", side.width, side.height)
    };
    let shape = |side: &ImageSide| format!("{} {}", side.format, size(side));
    // A side the worker has yet to size: the kind and the bytes alone.
    let waiting = [&picture.before, &picture.after]
        .into_iter()
        .flatten()
        .find(|side| !side.sized());
    if let Some(side) = waiting {
        let sizes = match (&picture.before, &picture.after) {
            (Some(old), Some(new)) if old.bytes != new.bytes => {
                format!("{} → {}", file_size(old.bytes), file_size(new.bytes))
            }
            _ => file_size(side.bytes),
        };
        return Some(format!("{} · {sizes}", side.format));
    }
    let either = |old: String, new: String| {
        if old == new {
            old
        } else {
            format!("{old} → {new}")
        }
    };
    Some(match (&picture.before, &picture.after) {
        (Some(old), Some(new)) => {
            let shapes = if old.format == new.format {
                format!("{} {}", new.format, either(size(old), size(new)))
            } else {
                format!("{} → {}", shape(old), shape(new))
            };
            let sizes = match (file_size(old.bytes), file_size(new.bytes)) {
                _ if old.bytes == new.bytes => file_size(new.bytes),
                // Rounding would hide the change, so the bytes are said exactly.
                (rounded, again) if rounded == again => {
                    format!("{} B → {} B", old.bytes, new.bytes)
                }
                (old, new) => format!("{old} → {new}"),
            };
            format!("{shapes} · {sizes}")
        }
        (Some(one), None) | (None, Some(one)) => {
            format!("{} · {}", shape(one), file_size(one.bytes))
        }
        (None, None) => return None,
    })
}

/// A file's length in binary units: `900 B`, `731 KiB`, `2.1 MiB`.
fn file_size(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = KIB * KIB;
    let kib = (bytes + KIB / 2) / KIB;
    match bytes {
        0..KIB => format!("{bytes} B"),
        _ if kib < KIB => format!("{kib} KiB"),
        _ => format!("{:.1} MiB", bytes as f64 / MIB as f64),
    }
}

/// Rows one file contributes: its heading, then either a note or its hunks.
fn span_of(kind: &ChangeKind, diff: &FileDiff) -> usize {
    if noted(kind, diff) {
        return 2;
    }
    1 + diff.hunks.iter().map(hunk_span).sum::<usize>()
}

/// The syntax runs covering one byte range of a line, re-based onto it.
fn spans_in(spans: &[Span], from: usize, to: usize) -> Vec<Span> {
    crate::quote::rebase(spans, &(from..to))
}

/// The word-emphasis ranges covering one byte range of a line, re-based onto it.
fn emph_in(emph: &[std::ops::Range<u32>], from: usize, to: usize) -> Vec<std::ops::Range<u32>> {
    let (from, to) = (from as u32, to as u32);
    emph.iter()
        .filter_map(|range| {
            let start = range.start.max(from);
            let end = range.end.min(to);
            (end > start).then(|| start - from..end - from)
        })
        .collect()
}

/// Rows one hunk occupies: its `@@` header and then its lines.
fn hunk_span(hunk: &Hunk) -> usize {
    1 + hunk.lines.len()
}

/// The blank row closing the block of the file at `index`, as a count.
fn gap_rows(index: usize, files: usize) -> usize {
    usize::from(index + 1 < files)
}

/// Where a changed image's pictures go: columns, rows, and the device cell.
type Room = (u16, u16, crate::pictures::Cell);

/// Display rows a changed image's pictures take under its size line in `room`.
fn picture_rows(kind: &ChangeKind, diff: &FileDiff, room: Option<Room>) -> usize {
    match (room, &diff.picture) {
        (Some(room), Some(picture)) if noted(kind, diff) => shape_rows(picture, room),
        _ => 0,
    }
}

fn shape_rows(picture: &Picture, (width, rows, cell): Room) -> usize {
    crate::pictures::shape(picture, width, rows, cell, true)
        .map_or(0, |shape| usize::from(shape.rows))
}

/// [`picture_rows`] for the file at `index`, from the diff the frame holds or
/// from its count: none until one of them has read the image, so this reads
/// nothing.
fn pictured(frame: &Frame, index: usize, room: Option<Room>) -> usize {
    room.zip(frame.picture(index))
        .map_or(0, |(room, picture)| shape_rows(picture, room))
}

/// Rows of the screen wrapped lines add to the file at `index`, with `content`
/// columns for text and none where no line wraps.
fn wrapped(frame: &mut Frame, index: usize, content: Option<usize>) -> usize {
    let Some((content, breadths)) = content.zip(frame.breadths(index)) else {
        return 0;
    };
    breadths.total(content) - breadths.len()
}

/// Rows of the screen the file at `index` takes past its rows of the diff: its
/// pictures' and those its wrapped lines add.
fn added(frame: &mut Frame, index: usize, measure: Measure) -> usize {
    pictured(frame, index, measure.room) + wrapped(frame, index, measure.content)
}

/// [`added`], of the rows above `at` in its file.
fn added_above(frame: &mut Frame, at: Position, measure: Measure) -> Result<usize> {
    let current = pictured(frame, at.file, measure.room);
    // All of its pictures once `at` is past the file's own rows, else those
    // hung under it.
    let own = if current > 0 {
        span_in(frame, at.file)?
    } else {
        0
    };
    let passed = if current == 0 {
        0
    } else if at.row >= own {
        current
    } else if at.row + 1 == own {
        // The pictures hang under the size line, the file's last row.
        at.under.min(current)
    } else {
        0
    };
    // The wrapped lines above, and the pieces passed of the one `at` is in.
    let folded = match (measure.content, at.row.checked_sub(1)) {
        (Some(content), Some(row)) => frame.breadths(at.file).map_or(0, |breadths| {
            breadths.above(row, content) - row.min(breadths.len())
                + at.under.min(breadths.rows_at(row, content) - 1)
        }),
        _ => 0,
    };
    Ok(passed + folded)
}

/// Rows of the screen from the top of the file at `first` to `at`, as far as the
/// counts know them.
pub(crate) fn rows_between(
    frame: &mut Frame,
    first: usize,
    at: Position,
    measure: Measure,
) -> Result<usize> {
    let mut rows = at.row + added_above(frame, at, measure)?;
    // `at` can be past a list that shrank since the last frame.
    for index in first..at.file.min(frame.files().len()) {
        rows += block_rows(frame, index)? + added(frame, index, measure);
    }
    Ok(rows)
}

/// The largest line number in the diff, or in the `pinned` file.
fn largest_in_diff(frame: &mut Frame, pinned: Option<usize>) -> Result<u32> {
    if let Some(file) = pinned {
        span_in(frame, file)?;
        return Ok(frame.breadths(file).map_or(0, |held| held.largest()));
    }
    diff_rows(frame)?;
    Ok(frame.largest_number())
}

/// The place `target` rows of the screen into the whole diff, or into `single`
/// alone, counted as the scrollbar counts them. Past the end is a row past the
/// last, which a collect resolves to the last screenful.
pub(crate) fn seek(
    frame: &mut Frame,
    target: usize,
    single: Option<usize>,
    measure: Measure,
) -> Result<Position> {
    let files = frame.files().len();
    let (first, stop) = single.map_or((0, files), |file| (file, file + 1));
    let mut left = target;
    for index in first..stop {
        let own = span_in(frame, index)?;
        let block = own + gap_rows(index, stop);
        let hung = pictured(frame, index, measure.room);
        let rows = block + hung + wrapped(frame, index, measure.content);
        if left >= rows && index + 1 < stop {
            left -= rows;
            continue;
        }
        let within = left.checked_sub(1).and_then(|row| {
            let content = measure.content?;
            frame.breadths(index)?.at(row, content)
        });
        let (row, under) = match within {
            Some((row, under)) => (row + 1, under),
            // The pictures hang under the file's last row.
            None if hung > 0 && left >= own => {
                if left < own + hung {
                    (own - 1, left + 1 - own)
                } else {
                    (left - hung, 0)
                }
            }
            None => (left - wrapped(frame, index, measure.content).min(left), 0),
        };
        return Ok(Position {
            file: index,
            row,
            under,
        });
    }
    Ok(Position::default())
}

/// Rows of the screen the whole diff takes, or `single` alone: the scrollbar's
/// total.
pub(crate) fn extent(frame: &mut Frame, single: Option<usize>, measure: Measure) -> Result<usize> {
    let files = frame.files().len();
    let (rows, range) = match single {
        Some(file) => (span_in(frame, file)?, file..file + 1),
        None => (diff_rows(frame)?, 0..files),
    };
    Ok(rows
        + range
            .map(|index| added(frame, index, measure))
            .sum::<usize>())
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

/// What a row of the diff takes on the screen, as the last frame laid it out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Measure {
    /// Columns a content row has for its text, or `None` with wrap off.
    content: Option<usize>,
    /// The columns and rows a changed image's pictures may take.
    room: Option<Room>,
}

/// Rows the block of the file at `index` occupies: the file's own rows and the
/// blank that closes it.
fn block_of(kind: &ChangeKind, diff: &FileDiff, index: usize, files: usize) -> usize {
    span_of(kind, diff) + gap_rows(index, files)
}

/// Rows into a file's block where follow should put the top of the viewport.
fn landing_of(kind: &ChangeKind, diff: &FileDiff, height: usize, content: Option<usize>) -> usize {
    if noted(kind, diff) {
        return 0;
    }

    // Row zero is the heading, so the first header sits at one. Walked rather than
    // indexed because a hunk's height is its own line count, which is exactly the sum
    // `span_of` takes.
    let rows_of_line = |text: &str| match content {
        Some(content) if content > 0 => 1 + crate::render::breaks_of(text, content, height).len(),
        _ => 1,
    };

    let mut row = 1;
    let mut seen = 1;
    let mut busiest = 0;
    let mut landing = 0;
    let mut landing_seen = 0;
    let mut change_seen = 0;
    for hunk in &diff.hunks {
        let mut changed = 0;
        let mut lead = None;
        for (at, line) in hunk.lines.iter().enumerate() {
            if line.kind != LineKind::Context {
                changed += 1;
                lead.get_or_insert(at);
            }
        }
        if let Some(lead) = lead
            && changed > busiest
        {
            busiest = changed;
            landing = row;
            landing_seen = seen;
            change_seen = seen
                + 1
                + hunk.lines[..lead]
                    .iter()
                    .map(|line| rows_of_line(&line.text))
                    .sum::<usize>();
        }
        row += hunk_span(hunk);
        // The exact count stops once it has passed the pane, which bounds the text this
        // walks to roughly one screenful rather than to the file.
        seen += if seen < height {
            1 + hunk
                .lines
                .iter()
                .map(|line| rows_of_line(&line.text))
                .sum::<usize>()
        } else {
            1 + hunk.lines.len()
        };
    }

    // Two questions, and a landing has to answer both. `height` is the diff
    // region's, so this is the one place the rule depends on the pane, and it is
    // why a reader who makes the pane taller stops being moved off the heading.

    // Already drawn from the heading, so the jump would cost the heading and buy
    // nothing.
    if change_seen < height {
        return 0;
    }
    // And still not drawn from the landing, which is `Body::split`'s floor: a one-row
    // region draws the `@@` and nothing under it, and one bare hunk header is strictly
    // less than the heading it replaced, which carries the path, the counts, the sigil
    // and the strip.
    if change_seen - landing_seen >= height {
        return 0;
    }
    landing
}

/// The same block, counted from the span cache rather than from a diff.
pub fn block_rows(frame: &mut Frame, index: usize) -> Result<usize> {
    let files = frame.files().len();
    Ok(frame.rows_of(index, rows_of)? + gap_rows(index, files))
}

/// Rows the whole diff occupies, the blanks between files included.
pub fn diff_rows(frame: &mut Frame) -> Result<usize> {
    let files = frame.files().len();
    Ok(frame.height(rows_of)? + files.saturating_sub(1))
}

/// One changed file as the walk has it: what happened, what it diffs to, and
/// where it sits in the frame's list.
struct Changed<'f> {
    kind: &'f ChangeKind,
    /// Which run this file is in, for the ink on the row's kind letter.
    origin: Origin,
    diff: &'f FileDiff,
    index: usize,
    /// Whether a blank closes this file's block, which is every file but the
    /// last ([`gap_rows`]).
    closes: bool,
    /// Whether the pane has a pinned list at all.
    listed: bool,
    /// The reader's notes on this file, by its path and by the path it was
    /// renamed from, as the rows to draw under their lines.
    notes: Vec<&'f Note>,
    /// The same, as the row's mark, resolved before [`Self::notes`] drops the
    /// one an open box holds.
    marks: FileNotes,
    /// The note box, as the anchor it is open on, when that anchor is in this
    /// file.
    boxed: Option<&'f crate::notes::Standing<'f>>,
    /// Where the change sits in the file, projected once per diff by the frame.
    heat: [HeatBucket; HEAT_BUCKETS],
}

/// Everything a row about this file needs, for either region.
fn entry_of(
    kind: &ChangeKind,
    origin: Origin,
    diff: &FileDiff,
    history: Option<&History>,
    notes: FileNotes,
    heat: [HeatBucket; HEAT_BUCKETS],
) -> FileEntry {
    FileEntry {
        path: diff.path.clone(),
        origin,
        from: kind.source().map(str::to_owned),
        kind: letter(kind),
        churn: (!noted(kind, diff) && diff.freshness != Freshness::Pending)
            .then_some((diff.added, diff.removed)),
        spark: history
            .and_then(|watch| watch.level(&diff.path))
            .unwrap_or([0; HISTORY_BUCKETS]),
        recency: history.map_or(Recency::Cold, |watch| watch.recency(&diff.path)),
        newest: history.is_some_and(|watch| watch.newest(&diff.path)),
        heat,
        notes,
    }
}

/// How many rows a file occupies, from its span rather than from its diff.
pub fn rows_of(change: &vigia_core::FileChange, span: &vigia_core::FileSpan) -> usize {
    // A note is a heading and one line saying why, which is exactly what
    // `noted` answers for the same four cases.
    if span.noted(&change.kind) {
        return 2;
    }
    1 + span.hunks as usize + span.lines as usize
}

/// Rows the file at `index` draws, without the blank that would close its block.
/// # Panics
///
/// If `index` is out of range, the same way [`vigia_core::Frame::rows_of`] does.
/// `App::pinned_file` keeps the pinned callers off that index.
pub fn span_in(frame: &mut Frame, index: usize) -> Result<usize> {
    frame.rows_of(index, rows_of)
}

/// How many rows the block of the file at `index` would occupy.
pub fn rows_in(frame: &mut Frame, index: usize) -> Result<usize> {
    let files = frame.files().len();
    let (change, diff) = frame.diff(index)?;
    Ok(block_of(&change.kind, diff, index, files))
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

    /// How many files the pinned list is showing, which is not how many rows
    /// it drew.
    pub fn listed_files(&self) -> usize {
        self.list.iter().filter_map(ListRow::entry).count()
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

    /// Fill the pinned file list, and resolve where it starts.
    fn take_list(
        &mut self,
        frame: &mut Frame,
        history: Option<&History>,
        rows: usize,
        follows: bool,
        drawn: &[(usize, FileEntry)],
        pinned: &Pinned<'_>,
    ) -> Result<()> {
        // A pane with no region resolved nothing, so it says nothing.
        if rows == 0 {
            return Ok(());
        }
        // No `files == 0` branch: `View::collect` returns before this on an empty
        // worktree, and a second guard here was unreachable.

        // Always pulled back so the last file can rest on the bottom row rather than
        // leaving blanks a reader would read as "no more files". That is validity, and
        // holds however the window got there.
        let ceiling = last_top(frame.files(), rows);
        // A screenful in files, taken from the ceiling so the bar's travel is the
        // drag's travel. See [`View::list_span`].
        self.list_span = self.files - ceiling;
        let mut top = self.list_top.min(ceiling);
        if follows {
            // And snapped onto the current file, but only when the window is the diff's
            // to move.
            top = following_top(frame.files(), top, self.top.file, rows).min(ceiling);
        }
        self.list_top = top;

        for slot in list_plan(frame.files(), top, rows) {
            let index = match slot {
                Slot::Group { origin, count } => {
                    self.list.push(ListRow::Group { origin, count });
                    continue;
                }
                Slot::File(index) => index,
            };
            self.read += 1;
            // Searched from the back.
            match drawn.iter().rev().find(|(at, _)| *at == index) {
                Some((_, entry)) => self.list.push(ListRow::from(entry.clone())),
                None => {
                    let (change, diff, heat) = frame.diff_with(index, heat_of)?;
                    self.note_stale(diff, change.origin);
                    let notes = notes_of(diff, &notes_at(change, index, pinned));
                    let entry = entry_of(&change.kind, change.origin, diff, history, notes, heat);
                    self.list.push(ListRow::from(entry));
                }
            }
        }
        Ok(())
    }

    /// Record that this screen draws `diff`, when a worker is still reading it.
    fn note_stale(&mut self, diff: &FileDiff, origin: Origin) {
        if diff.freshness != Freshness::Current && !self.is_stale(&diff.path, origin) {
            self.stale.push((diff.path.clone(), origin));
        }
    }

    /// Whether a worker is still reading the diff of `path` in this run.
    #[must_use]
    pub fn is_stale(&self, path: &str, origin: Origin) -> bool {
        self.stale
            .iter()
            .any(|(held, run)| *run == origin && held == path)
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

    /// The run's total to draw: its own, or the one held through a short count.
    pub(crate) fn drawn_churn(&self) -> Option<Churn> {
        self.churn.or(self.held.map(|held| held.churn))
    }

    /// Take the run's total, or that it is still being counted.
    fn sum(&mut self, frame: &mut Frame) -> Result<()> {
        self.churn = frame.churn()?;
        self.counting = self.churn.is_none();
        self.brief = self.counting && frame.count_short();
        Ok(())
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

/// The step a screen opens on, as a scroll asked for it.
#[derive(Debug, Clone, Copy, Default)]
struct Aim {
    /// [`Position::under`] of the top row.
    under: usize,
    /// [`Viewport::rise`].
    rise: Option<(Position, usize)>,
    /// [`Viewport::fall`].
    fall: usize,
    /// [`Viewport::cut`].
    cut: Option<Cut>,
}

impl Aim {
    /// Rows of the diff the walk may have to take past a screenful.
    fn owed(&self) -> usize {
        self.fall
            .saturating_add(self.rise.map_or(0, |(_, rows)| rows))
    }

    /// The byte a reader scrolled to, on a frame that moves nothing.
    fn held(&self) -> Option<usize> {
        self.cut.filter(|_| self.owed() == 0).map(|cut| cut.byte)
    }

    /// Where `under` is in a row that now breaks at `breaks` and costs so much:
    /// the same place in its text, or the same row hung under it, and never past
    /// its last.
    fn placed(&self, under: usize, breaks: &[usize], (pieces, hung): (usize, usize)) -> usize {
        let under = match self.cut {
            Some(cut) if under > cut.pieces => pieces + under - cut.pieces,
            Some(cut) if under > 0 || cut.byte > 0 => breaks.partition_point(|&at| at <= cut.byte),
            _ => under,
        };
        under.min(pieces + hung)
    }
}

/// Where the walked rows break, and the columns they broke for.
struct Spread {
    content: usize,
    /// Columns a note's text and the box's have. The same, unless the screen's
    /// number column is narrower than the whole diff's.
    aside: usize,
    breaks: Vec<Vec<usize>>,
}

/// What the display pass lays the walked rows out against.
struct Laid {
    spread: Spread,
    height: usize,
    /// Whether the walk took the diff's last row.
    ends: bool,
    /// Whether the walk reached the end of the diff.
    at_bottom: bool,
    aim: Aim,
}

/// A file the walk took rows from.
#[derive(Debug, Clone, Copy)]
struct Block {
    file: usize,
    /// The first of its rows taken.
    first: usize,
    /// The logical row that one landed on.
    start: usize,
    /// Rows its block has.
    span: usize,
    /// Whether a worker has yet to say what they are.
    pending: bool,
}

/// The position of logical row `at` of a walk.
fn position_of(blocks: &[Block], at: usize) -> Position {
    let block = blocks
        .iter()
        .rev()
        .find(|block| block.start <= at)
        .copied()
        .unwrap_or(Block {
            file: 0,
            first: 0,
            start: 0,
            span: 0,
            pending: false,
        });
    Position {
        file: block.file,
        row: block.first + at - block.start,
        under: 0,
    }
}

/// The logical row of a walk that `position` names, if the walk took it.
fn logical_of(blocks: &[Block], rows: usize, position: Position) -> Option<usize> {
    blocks.iter().enumerate().find_map(|(n, block)| {
        let end = blocks.get(n + 1).map_or(rows, |next| next.start);
        let at = block.start + position.row.checked_sub(block.first)?;
        (block.file == position.file && at < end).then_some(at)
    })
}

/// Display rows above the step `aim` opens on, among walked rows of
/// `(pieces, hung)` each.
fn skipped(costs: &[(usize, usize)], breaks: &[Vec<usize>], blocks: &[Block], aim: Aim) -> usize {
    if costs.is_empty() {
        return 0;
    }
    let rise = aim.rise.and_then(|(anchor, by)| {
        let at = logical_of(blocks, costs.len(), anchor)?;
        Some((at, aim.placed(anchor.under, &breaks[at], costs[at]), by))
    });
    let (at, under) = match rise {
        Some((mut at, mut under, by)) => {
            for _ in 0..by {
                if under > 0 {
                    under -= 1;
                } else if at > 0 {
                    at -= 1;
                    under = costs[at].0 + costs[at].1;
                } else {
                    break;
                }
            }
            (at, under)
        }
        None => (0, aim.placed(aim.under, &breaks[0], costs[0])),
    };
    let above: usize = costs[..at]
        .iter()
        .map(|(pieces, hung)| pieces + 1 + hung)
        .sum();
    above + under + aim.fall
}

/// What the walk carries beside the rows.
#[derive(Default)]
struct Walked {
    /// Entries the body built, so the list can reuse rather than re-diff.
    /// Bounded by the viewport: one per file the walk reaches, which is one
    /// per heading that fits plus the file the viewport is sitting inside.
    drawn: Vec<(usize, FileEntry)>,
    /// Notes placed on logical rows, for the display pass to draw.
    pins: Vec<Pin>,
    /// The note box, placed on its logical row, when its line is on screen.
    boxed: Option<BoxPin>,
    /// Pictures hung under their size line's logical row, for the display pass.
    hung: Vec<Hung>,
    /// Each file the walk took rows from.
    blocks: Vec<Block>,
    /// Columns and rows a changed image's pictures may take, or `None` where no
    /// picture is drawn.
    room: Option<Room>,
}

/// A changed image's pictures, hung under the logical row of its size line.
struct Hung {
    /// The size line's logical row.
    row: usize,
    /// Display rows the pictures take.
    rows: usize,
    /// The file's index in the frame.
    file: usize,
    /// Both sides, as the core read them.
    picture: vigia_core::Picture,
    /// What names them.
    key: std::sync::Arc<crate::pictures::Key>,
}

/// The row of a file, its heading the first, that draws `note`'s line. The
/// heading's own when the diff no longer has the line.
#[must_use]
pub fn note_row(diff: &FileDiff, note: &Note) -> usize {
    let mut rows = Rows::of(diff);
    let at = match resolve(note, rows.on(note.side)) {
        Placement::At(number) | Placement::Moved(number) => number,
        Placement::Changed => note.line,
        Placement::Gone => return 0,
    };
    let mut row = 0;
    for hunk in &diff.hunks {
        // Its header.
        row += 1;
        for (number, line) in hunk.numbered() {
            row += 1;
            if number == at && Side::of(line.kind) == note.side {
                return row;
            }
        }
    }
    0
}

/// Where a note landed: the logical row of its last line, the word it carries
/// there, whether its rows dim, whether the row is the line rather than the
/// heading, and the logical row its range begins on. `None` off this screen,
/// which is not a state.
struct Landed {
    row: usize,
    word: &'static str,
    faded: bool,
    marks: bool,
    from: Option<usize>,
    /// The range's first and last lines where they stand now, when it is drawn
    /// as one.
    ends: Option<((Side, u32), (Side, u32))>,
}

/// The logical rows of every range on this screen above the line it hangs
/// under, the box's included.
fn ranged_rows(pins: &[Pin], boxed: Option<&BoxPin>) -> Vec<usize> {
    pins.iter()
        .filter(|pin| pin.marks)
        .filter_map(|pin| Some((pin.from?, pin.row)))
        .chain(
            boxed
                .filter(|boxed| boxed.marks)
                .and_then(|boxed| Some((boxed.from?, boxed.row))),
        )
        .flat_map(|(from, row)| from..row)
        .collect()
}

/// A file's rows on each side, taken once and only when a note asks for them.
struct Rows<'d> {
    diff: &'d FileDiff,
    new: Option<Vec<(u32, &'d str)>>,
    old: Option<Vec<(u32, &'d str)>>,
}

impl<'d> Rows<'d> {
    fn of(diff: &'d FileDiff) -> Self {
        Self {
            diff,
            new: None,
            old: None,
        }
    }

    fn on(&mut self, side: Side) -> &[(u32, &'d str)] {
        let diff = self.diff;
        match side {
            Side::New => self.new.get_or_insert_with(|| diff.rows_on(Side::New)),
            Side::Old => self.old.get_or_insert_with(|| diff.rows_on(Side::Old)),
        }
    }
}

/// A note's state on its frame, as the reader knows it: an open note is one
/// that was sent.
fn state_of(note: &Note) -> &'static str {
    match note.status {
        Status::Open => "sent",
        status => status.name(),
    }
}

/// Say where each placed note stands with the agents, on the notes whose line is
/// still the one they were written on.
fn reword(pins: &mut [Pin], words: &HashMap<String, String>) {
    for pin in pins {
        if !matches!(&*pin.word, "changed" | "gone")
            && !pin.resolved
            && let Some(word) = words.get(&pin.id)
        {
            pin.word = word.clone().into();
        }
    }
}

fn placed_at(
    note: &Note,
    rows: &mut Rows<'_>,
    heading: Option<usize>,
    placed: &[(Side, u32, usize)],
) -> Option<Landed> {
    let row_of = |side: Side, number: u32| {
        placed
            .iter()
            .find(|(at_side, at, _)| *at_side == side && *at == number)
            .map(|(_, _, row)| *row)
    };
    let last = resolve(note, rows.on(note.side));
    let (row, mut word, mut faded, marks) = match last {
        // Not gone: no line has been read yet.
        Placement::Gone if rows.diff.freshness == Freshness::Pending => {
            (heading, state_of(note), false, false)
        }
        Placement::At(number) | Placement::Moved(number) => {
            (row_of(note.side, number), state_of(note), false, true)
        }
        Placement::Changed => (row_of(note.side, note.line), "changed", true, true),
        Placement::Gone => (heading, "gone", false, false),
    };
    let row = row?;
    let first = note
        .first
        .as_ref()
        .and_then(|start| first_of(note, rows.on(start.side), last).map(|at| (start.side, at)));
    if first.is_some_and(|(_, at)| at.changed) {
        word = "changed";
        faded = true;
    }
    let from = first
        .and_then(|(side, at)| row_of(side, at.line))
        .filter(|&from| from < row);
    let last_line = match last {
        Placement::At(number) | Placement::Moved(number) => Some(number),
        Placement::Changed => Some(note.line),
        Placement::Gone => None,
    };
    let ends = first
        .filter(|_| from.is_some())
        .zip(last_line)
        .map(|((side, at), line)| ((side, at.line), (note.side, line)));
    Some(Landed {
        row,
        word,
        faded,
        marks,
        from,
        ends,
    })
}

/// Place the box the way a note is placed, so it follows its line as one does.
fn place_box(
    stand_in: &crate::notes::Standing<'_>,
    diff: &FileDiff,
    heading: Option<usize>,
    placed: &[(Side, u32, usize)],
) -> Option<BoxPin> {
    let landed = placed_at(&stand_in.note, &mut Rows::of(diff), heading, placed)?;
    let note = &stand_in.note;
    let span = landed
        .ends
        .and_then(|(first, last)| diff.span_label(first, last))
        .unwrap_or_else(|| note.line.to_string());
    let label = format!("{}:{span}", note.path);
    Some(BoxPin {
        row: landed.row,
        marks: landed.marks,
        from: landed.from,
        label,
        to: stand_in.to.clone(),
        choice: stand_in.choice,
        enter: stand_in.enter,
        lines: stand_in.lines.to_vec(),
        cursor: stand_in.cursor,
    })
}

/// Place each of a file's notes on the logical row that draws its line, or on
/// the heading once the line is gone. Resolved against the whole diff in hand
/// rather than the rows on screen, because a line one row under the fold is not
/// gone, and the diff of a drawn file costs no read the frame did not already
/// make.
fn pin(
    pins: &mut Vec<Pin>,
    notes: &[&Note],
    diff: &FileDiff,
    heading: Option<usize>,
    placed: &[(Side, u32, usize)],
) {
    let mut rows = Rows::of(diff);
    for note in notes {
        // Off screen this frame, which is not a state: the row it belongs on is
        // not drawn, so neither is it.
        let Some(Landed {
            row,
            word,
            faded,
            marks,
            from,
            ..
        }) = placed_at(note, &mut rows, heading, placed)
        else {
            continue;
        };
        pins.push(Pin {
            row,
            id: note.id.clone(),
            path: note.path.clone(),
            body: note.body.clone(),
            reply: note.reply.as_deref().map(answer_of),
            word: word.into(),
            faded,
            marks,
            from,
            resolved: note.status == Status::Resolved,
        });
    }
}

#[cfg(test)]
mod tests {
    //! The heat projection, the follow landing and the box's own wrap, tested
    //! as the arithmetic they are.

    use vigia_core::Line;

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

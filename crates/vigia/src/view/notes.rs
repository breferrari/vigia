//! Notes: the rows one takes under its line, its answer, and the box one is typed in.

use std::borrow::Cow;
use std::collections::HashMap;

use vigia_core::{
    FileDiff, Freshness, Note, Origin, Pass, Placement, Side, Span, Status, first_of, resolve,
};

use super::Row;
use crate::quote::{Chunk, CodeRow, Run};

/// Which of a note's two texts a row is part of, and so where one line ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NoteVoice {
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
    pub(super) fn voice(self) -> Option<NoteVoice> {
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

/// A display row that carries a note's mark, and whose note it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marked {
    /// Index into [`View::rows`](super::View::rows).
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
pub(super) struct BoxPin {
    /// Index into the logical rows.
    pub(super) row: usize,
    /// Whether `row` is the anchored line rather than the file's heading.
    pub(super) marks: bool,
    /// The logical row the range begins on, when it covers more than `row`.
    pub(super) from: Option<usize>,
    /// `path:line` or `path:first-last`, for the top edge.
    pub(super) label: String,
    /// Who the note goes to, when the box names it.
    pub(super) to: Option<String>,
    /// Whether Tab chooses another.
    pub(super) choice: bool,
    /// What Enter does with the note.
    pub(super) enter: crate::notes::Enter,
    pub(super) lines: Vec<String>,
    /// As a line and a character within it.
    pub(super) cursor: (usize, usize),
}

/// A note the walk placed on a logical row, before the display pass draws it.
#[derive(Debug, Clone)]
pub(super) struct Pin {
    /// Index into the logical rows.
    pub(super) row: usize,
    pub(super) id: String,
    /// The file the note is on, whose grammar a block with no fence name takes.
    pub(super) path: String,
    pub(super) body: String,
    pub(super) reply: Option<Answer>,
    /// The word on the last body row.
    pub(super) word: Cow<'static, str>,
    /// Whether the note's line was edited under it, which dims its rows.
    pub(super) faded: bool,
    /// Whether `row` is the note's own line, which carries the mark, rather than
    /// the file's heading.
    pub(super) marks: bool,
    /// The logical row the range begins on, when it covers more than `row`.
    pub(super) from: Option<usize>,
    /// Whether the agent has resolved it, so its reply alone is drawn, or its
    /// body where the agent left no reply.
    pub(super) resolved: bool,
}

/// Resolved where the notes are placed. A quoted block is parsed where the rows
/// are kept, in [`Answer::rows_in`], as far as the last line the clamp draws.
#[derive(Debug, Clone)]
pub(super) struct Answer {
    /// What the agent wrote, whole. B20 sends that rather than what was drawn,
    /// so the copy reads this and never the rows, which dropped the markup.
    pub(super) text: String,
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
    pub(super) fn keep(&self, pass: &mut Pass<'_>, id: &str, path: &str) {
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
pub(super) fn prose_pieces(text: &str, room: usize) -> Vec<std::ops::Range<usize>> {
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
pub(super) fn caret_in(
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
pub(super) fn box_rows(pin: &BoxPin, content: usize) -> (Vec<Row>, usize) {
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
pub(super) enum Section {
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
    pub(super) fn total(sections: &[Self]) -> usize {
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
    pub(super) fn sections(&self, content: usize) -> Vec<Section> {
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
    pub(super) fn count(&self, content: usize) -> usize {
        Section::total(&self.sections(content))
    }

    /// The display rows of this note from the `skip`th, at most `take` of them,
    /// walking `sections` as [`Self::sections`] gave them.
    pub(super) fn rows_in(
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

/// The maps a file's mark is resolved through: every note by the path it was
/// written on, and the entry [`run_of`](vigia_core::run_of) gave each note whose path is in two runs.
pub(super) struct Pinned<'n> {
    pub(super) by_path: &'n HashMap<&'n str, Vec<&'n Note>>,
    pub(super) chosen: &'n HashMap<&'n str, usize>,
}

/// Every note the entry at `index` holds, less the ones [`run_of`](vigia_core::run_of) gave to another
/// entry. Shared, because a rename answers to two paths and a run to two entries.
pub(super) fn notes_at<'n>(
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
pub(super) fn answer_of(reply: &str) -> Answer {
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
pub(super) fn ranged_rows(pins: &[Pin], boxed: Option<&BoxPin>) -> Vec<usize> {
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
pub(super) fn reword(pins: &mut [Pin], words: &HashMap<String, String>) {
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
pub(super) fn place_box(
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
pub(super) fn pin(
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

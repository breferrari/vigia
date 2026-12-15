//! Notes: their marks, the rows under a line, and the box a note is typed in.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::Painter;
use super::header::FACT_SEPARATOR;
use super::layout::line_origin;
use super::scrollbar::RULE;
use super::text::{WRAPPED, elide_head, widest_fitting_or_last, width_of};
use crate::glyphs::Glyphs;
use crate::notes::Enter;
use crate::quote::Run;
use crate::theme::Theme;
use crate::view::{BOX_FRAME, BoxPart, NoteLead};

/// What the gutter draws under the pointer, and on a line carrying a note with
/// no body. `SPEC.md` §10 records `»` as its CP437 stand-in.
pub(super) const NOTE_ICON: char = '✎';

/// What a file row draws for a note the agent has resolved, for as long as the
/// departure under the line does.
pub(super) const RESOLVED_ICON: char = '✓';

/// The bar down the left of a note's rows. `▌` is the recorded stand-in.
const NOTE_BAR: char = '▎';

/// What a control draws where pressing it takes the thing away: the sheet's close,
/// and the cell of a note's left side the pointer rests on. One promise, one glyph.
pub(super) const DISMISS: &str = "✕";

/// Rules between the status word and the corner it rides in from.
pub const WORD_INSET: usize = 3;

/// What the enclosure's bottom edge carries at its far end: the status word
/// between two blanks, set in from the corner by the rules after it.
///
/// The drawer writes this and [`note_cells`](super::layout::note_cells) measures it, so the cells an
/// effect runs over cannot drift from the cells the word was drawn in.
pub(super) fn word_tail(word: &str) -> String {
    let mut tail = String::with_capacity(word.len() + WORD_INSET + 2);
    tail.push(' ');
    tail.push_str(word);
    tail.push(' ');
    for _ in 0..WORD_INSET {
        tail.push(RULE);
    }
    tail
}

/// What the enclosure's bottom edge needs, measured off the tail the drawer
/// writes rather than spelled again from its parts: the width the walk decides
/// the enclosure on cannot drift from the width the edge is drawn in.
pub(crate) fn edge_width(word: &str) -> usize {
    2 + width_of(&word_tail(word))
}

/// What the box's bottom edge spells, widest rung first.
const BOX_HINT_RUNGS: [&str; 3] = [" Enter sends · Esc cancels ", " Enter · Esc ", ""];

/// The same, when Tab chooses who the note goes to.
const BOX_AIM_RUNGS: [&str; 3] = [
    " Enter sends · Tab changes who · Esc cancels ",
    " Enter · Tab who · Esc ",
    "",
];

/// The same, when Enter keeps the note.
const BOX_KEEP_RUNGS: [&str; 3] = [
    " Enter keeps it to send · Esc cancels ",
    " Enter keeps · Esc ",
    "",
];

/// The same, when no agent is there to take it.
const BOX_SAVE_RUNGS: [&str; 3] = [" Enter saves · Esc cancels ", " Enter saves · Esc ", ""];

/// Between the anchor and who the note goes to.
const BOX_TO: &str = " · to ";

/// `text` within `room` columns, its middle given up for a mark.
pub(crate) fn elide_middle(text: &str, room: usize) -> String {
    if width_of(text) <= room {
        return text.to_owned();
    }
    let Some(budget) = room.checked_sub(1) else {
        return String::new();
    };
    let (mut head, mut used) = (0, 0);
    for (i, c) in text.char_indices() {
        let next = used + width_of(&text[i..i + c.len_utf8()]);
        if next > budget.div_ceil(2) {
            break;
        }
        used = next;
        head = i + c.len_utf8();
    }
    format!(
        "{}{}",
        &text[..head],
        elide_head(&text[head..], room - used)
    )
}

/// What a content row's gutter draws instead of, or over, its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    /// The number as it always was.
    None,
    /// The icon in the pointer's ink: the pointer rests here.
    Hover,
    /// The icon in the note's ink: the note under this line is the anchor alone,
    /// so nothing else on screen would say the line is marked.
    Bare,
    /// The number in the note's ink: a note with a body sits under this line.
    Noted,
}

impl Mark {
    /// Whether the icon stands where the number would.
    pub(super) fn is_icon(self) -> bool {
        matches!(self, Self::Hover | Self::Bare)
    }

    /// The ink over the gutter's own, or none. A note's ink is its own, made bold: bold is what survives a palette with no colour, and it
    /// is what keeps the persisted mark brighter than the pointer resting on it.
    pub(super) fn ink(self, theme: &Theme) -> Option<Style> {
        match self {
            Self::None => None,
            Self::Hover => Some(theme.bar_hover),
            Self::Bare | Self::Noted => Some(theme.note_line.add_modifier(Modifier::BOLD)),
        }
    }
}

/// How many notes the reader has and how many of them are adrift, which the
/// footer counts beside the position.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoteCount {
    /// Every note the pane draws, the ones leaving with it: the rows, not the store.
    pub total: usize,
    /// Those whose file is not in the diff, drawn nowhere.
    pub adrift: usize,
}

/// The footer's count of the notes: nothing without any, then `1 note`,
/// `2 notes`, and `2 notes · 1 adrift` once a file has left the diff.
#[must_use]
pub fn count_cell(notes: usize, adrift: usize) -> String {
    let counted = match notes {
        0 => return String::new(),
        1 => "1 note".to_owned(),
        n => format!("{n} notes"),
    };
    if adrift == 0 {
        counted
    } else {
        format!("{counted}{FACT_SEPARATOR}{adrift} adrift")
    }
}

impl Painter<'_> {
    /// `      ▎ use saturating_mul and drop the unwrap_or.               open`
    ///
    /// At the content origin, so the gutter runs on unbroken above and below it,
    /// in the chrome's dim weight so it never reads as a line of the diff.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn note_row(
        &mut self,
        glyphs: Rect,
        lead: NoteLead,
        text: &str,
        runs: &[Run],
        indent: usize,
        state: &str,
        last: bool,
        faded: bool,
        edged: bool,
    ) {
        let origin = line_origin(self.gutter);
        let room = usize::from(glyphs.width).saturating_sub(origin);
        if room == 0 {
            return;
        }
        let x = glyphs.x.saturating_add(origin as u16);
        let dim = if faded {
            Modifier::DIM
        } else {
            Modifier::empty()
        };
        let word = last.then_some(state);
        let state = self.theme.note_ink(state);
        // A row with no room for the frame draws none of it, the way the box
        // being typed in does. The walk hands the bar rung down here instead, so
        // this is a floor under a caller rather than a rung a reader meets.
        if matches!(lead, NoteLead::Top | NoteLead::Body | NoteLead::Bottom) && room <= BOX_FRAME {
            return;
        }
        match lead {
            NoteLead::Top => {
                let corners = self.corners(true);
                self.box_edge(
                    x,
                    glyphs.y,
                    room,
                    corners,
                    ("", ""),
                    state.add_modifier(dim),
                );
            }
            NoteLead::Body => {
                // Saturating, and the sides drawn last: a row narrower than the
                // frame it is asked for is a caller's mistake, and this pane
                // aborts on a panic, so it is drawn cramped rather than fatally.
                let inner = room.saturating_sub(BOX_FRAME);
                let frame = state.add_modifier(dim);
                self.put(x, glyphs.y, "│ ", 2, frame);
                self.put(
                    x + 2,
                    glyphs.y,
                    text,
                    inner,
                    self.theme.chrome.add_modifier(dim),
                );
                let right = x.saturating_add(room.saturating_sub(2) as u16);
                self.put(right, glyphs.y, " │", 2, frame);
            }
            NoteLead::Bottom => {
                let corners = self.corners(false);
                // The word rides the far end of the edge, set in from the corner
                // so it reads as a label on the frame rather than as the frame
                // running out.
                self.box_edge(
                    x,
                    glyphs.y,
                    room,
                    corners,
                    ("", &word_tail(text)),
                    state.add_modifier(dim),
                );
            }
            NoteLead::Bar | NoteLead::Reply | NoteLead::Blank => {
                let reply = self.theme.note_reply.add_modifier(dim);
                let (glyph, glyph_ink) = match lead {
                    NoteLead::Reply => (WRAPPED, reply),
                    NoteLead::Blank => (' ', reply),
                    _ => (NOTE_BAR, state.add_modifier(dim)),
                };
                // The word first, so the lead and the text are bounded by what it leaves.
                let taken = match word {
                    Some(word) => self.put_right(
                        Rect {
                            x,
                            width: room as u16,
                            ..glyphs
                        },
                        word,
                        state.add_modifier(dim),
                    ),
                    None => 0,
                };
                let left = room.saturating_sub(taken);
                let next = self.put(x, glyphs.y, &format!("{glyph} "), left, glyph_ink);
                let spent = usize::from(next - x);
                let body = match lead {
                    NoteLead::Reply | NoteLead::Blank => reply,
                    _ => self.theme.chrome_dim.add_modifier(dim),
                };
                let limit = left.saturating_sub(spent);
                if runs.is_empty() && indent == 0 {
                    self.put_marked(next, glyphs.y, text, limit, body);
                } else {
                    // Neovim's `'breakindent'`, paid out of the tail's own budget,
                    // which is `line_row`'s rule over a wrapped diff line.
                    let indent = indent.min(limit);
                    let mut painted = Vec::with_capacity(runs.len() + 2);
                    if indent > 0 {
                        painted.push((" ".repeat(indent), Style::new()));
                    }
                    painted.extend(self.note_runs(text, runs, body, dim));
                    let room = limit - indent;
                    self.put_runs_marked(next, glyphs.y, &painted, width_of(text) > room, limit);
                }
            }
        }
        // Over whatever the lead drew there, since the mark is what the pointer
        // is promising and the frame beneath it is not on offer.
        if edged {
            self.put(
                x,
                glyphs.y,
                DISMISS,
                1,
                self.theme.bar_hover.add_modifier(dim),
            );
        }
    }

    /// A note row's text as styled runs: the voice's own ink where the agent
    /// wrote words, and the diff's own syntax inks where it quoted code.
    ///
    /// A run that does not land on a character boundary ends the walk and the
    /// rest of the row takes the voice, because this draws under a panic hook
    /// that takes the pane down with it and a miscounted run is not worth that.
    fn note_runs(
        &self,
        text: &str,
        runs: &[Run],
        voice: Style,
        dim: Modifier,
    ) -> Vec<(String, Style)> {
        let mut out = Vec::with_capacity(runs.len() + 1);
        let mut at = 0usize;
        for run in runs {
            let end = (at + run.len).min(text.len());
            let Some(piece) = text.get(at..end) else {
                break;
            };
            if !piece.is_empty() {
                out.push((
                    piece.to_owned(),
                    match run.class {
                        Some(class) => self.theme.class(class).add_modifier(dim),
                        None => voice,
                    },
                ));
            }
            at = end;
        }
        if let Some(rest) = text.get(at..)
            && !rest.is_empty()
        {
            out.push((rest.to_owned(), voice));
        }
        out
    }

    /// ```text
    ///       ┌ note · src/watch.rs:5 ─────────────────────────────────┐
    ///       │ checked_mul on a Duration cannot overflow here; use    │
    ///       │ saturating_mul and drop the unwrap_or.▏                │
    ///       └ Enter sends · Esc cancels ─────────────────────────────┘
    /// ```
    ///
    /// At the content origin like a note's rows, across the content width, the
    /// frame and its labels in the note's own ink and the reader's text in the
    /// chrome's, so nothing in it reads as a line of the diff. The
    /// corners follow the glyph rung the sheet's do.
    pub(super) fn box_row(&mut self, glyphs: Rect, part: &BoxPart) {
        let origin = line_origin(self.gutter);
        let room = usize::from(glyphs.width).saturating_sub(origin);
        if room <= BOX_FRAME {
            return;
        }
        let x = glyphs.x.saturating_add(origin as u16);
        let frame = self.theme.note_frame;
        match part {
            BoxPart::Top { label, to } => {
                let corners = self.corners(true);
                // The label between the corners, with a rule after it: the whole
                // anchor, then the anchor alone, then the anchor's tail marked
                // the way a heading's path is, down to the mark by itself. Who
                // the note goes to rides after the anchor, its end cut first.
                let inner = room - 2;
                let named = format!(" note · {label} ");
                let bare = format!(" {label} ");
                let aimed = to.as_deref().and_then(|name| {
                    [named.trim_end(), bare.trim_end()]
                        .into_iter()
                        .find_map(|lead| {
                            let room = inner.checked_sub(width_of(lead) + BOX_TO.len() + 1)?;
                            (room >= crate::outbox::NAME_ROOM.min(width_of(name)))
                                .then(|| format!("{lead}{BOX_TO}{} ", elide_middle(name, room)))
                        })
                });
                let title = if let Some(aimed) = aimed {
                    aimed
                } else if width_of(&named) <= inner {
                    named
                } else if width_of(&bare) <= inner {
                    bare
                } else {
                    format!(" {} ", elide_head(label, inner - 2))
                };
                self.box_edge(x, glyphs.y, room, corners, (&title, ""), frame);
            }
            BoxPart::Body { text, caret } => {
                let inner = room - BOX_FRAME;
                self.put(x, glyphs.y, "│ ", 2, frame);
                self.put(x + 2, glyphs.y, text, inner, self.theme.chrome);
                self.put(x + (room - 2) as u16, glyphs.y, " │", 2, frame);
                // The editor's own caret: the cell it stands in, reversed, which
                // survives every rung a palette has.
                if let Some(column) = caret.filter(|column| *column < inner) {
                    let at = x + 2 + column as u16;
                    if let Some(cell) = self.buf.cell_mut((at, glyphs.y)) {
                        // A caret past the text stands on a blank in the text's ink,
                        // so it reads as the text's block wherever it is.
                        cell.set_style(cell.style().patch(self.theme.chrome));
                        cell.modifier.insert(Modifier::REVERSED);
                    }
                }
            }
            BoxPart::Bottom { aimed, enter } => {
                let corners = self.corners(false);
                let inner = room - 2;
                let rungs = match enter {
                    Enter::Keeps => &BOX_KEEP_RUNGS,
                    Enter::Saves => &BOX_SAVE_RUNGS,
                    Enter::Sends if *aimed => &BOX_AIM_RUNGS,
                    Enter::Sends => &BOX_HINT_RUNGS,
                };
                let hint = widest_fitting_or_last(rungs, inner);
                self.box_edge(x, glyphs.y, room, corners, (hint, ""), frame);
            }
        }
    }

    /// The corners a framed surface draws, rounded where the font carries them.
    pub(super) fn corners(&self, top: bool) -> (char, char) {
        match (matches!(self.glyphs, Glyphs::Block), top) {
            (true, true) => ('┌', '┐'),
            (true, false) => ('└', '┘'),
            (false, true) => ('╭', '╮'),
            (false, false) => ('╰', '╯'),
        }
    }

    /// One edge of a box: a corner, a label, the rule, and a second label
    /// against the far corner, which is where a committed note's word rides.
    pub(super) fn box_edge(
        &mut self,
        x: u16,
        y: u16,
        room: usize,
        corners: (char, char),
        labels: (&str, &str),
        frame: Style,
    ) {
        let (label, tail) = labels;
        let mut edge = String::with_capacity(room * 3);
        edge.push(corners.0);
        edge.push_str(label);
        let spent = width_of(label) + width_of(tail);
        for _ in 0..room.saturating_sub(2).saturating_sub(spent) {
            edge.push(RULE);
        }
        edge.push_str(tail);
        edge.push(corners.1);
        self.put(x, y, &edge, room, frame);
    }
}

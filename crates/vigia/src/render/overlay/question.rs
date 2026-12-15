//! A question over the pane: its box, and two answers of which the first changes
//! nothing.

use ratatui::layout::Rect;
use ratatui::style::Style;

use super::{MENU_EDGE_RULE, overlay_target, row_ink};
use crate::glyphs::Glyphs;
use crate::input::{Hovered, QuitCells, Token};
use crate::render::text::{widest_fitting_or_last, width_of};
use crate::render::{CARET, Painter};

/// The widest a question is, and the narrowest its answers fit in.
pub(super) const QUESTION: u16 = 48;
const NARROWEST: u16 = 26;

/// Its height with air and without.
pub(super) const ASK_ROWS: (u16, u16) = (8, 5);

/// What a question says.
pub(super) struct Question<'a> {
    /// On its top edge.
    pub(super) title: &'a str,
    pub(super) asks: &'a str,
    /// What follows from it, widest first.
    pub(super) means: &'a [String],
    pub(super) answers: [&'a str; 2],
    /// Its bottom edge, widest first.
    pub(super) hints: &'a [&'a str],
}

/// The cells of the two answers of a question drawn at `area`, each with its
/// caret's columns.
pub(super) fn answer_cells(area: Rect, labels: [&str; 2]) -> [Token; 2] {
    let row = area.y + area.height - if area.height == ASK_ROWS.0 { 3 } else { 2 };
    let second = if area.width == QUESTION { 19 } else { 16 };
    let answer = |from: u16, label: &str| Token {
        left: area.x + from,
        row,
        width: u16::try_from(width_of(label)).unwrap_or(0) + 2,
    };
    [answer(3, labels[0]), answer(second, labels[1])]
}

const STAY: [&str; 2] = ["Stay", "Quit"];

/// Where the question before quitting is drawn, or `None` on a pane that cannot
/// hold it.
pub(in crate::render) fn quit_area(
    area: Rect,
    footer_rows: u16,
    margins: (u16, u16),
) -> Option<Rect> {
    let body = area.height.checked_sub(1 + footer_rows)?;
    let room = area.width.saturating_sub(margins.0 + margins.1);
    let height = [ASK_ROWS.0, ASK_ROWS.1]
        .into_iter()
        .find(|rows| *rows <= body)?;
    if room < NARROWEST {
        return None;
    }
    let width = QUESTION.min(room);
    Some(Rect {
        x: area.x + margins.0 + (room - width) / 2,
        y: area.y + 1 + (body - height) / 3,
        width,
        height,
    })
}

/// The cells a pointer is told about.
pub(in crate::render) fn quit_target(area: Rect) -> QuitCells {
    QuitCells {
        area: overlay_target(area, (area.x, area.y)),
        answers: answer_cells(area, STAY),
    }
}

impl Painter<'_> {
    /// The question before quitting, its caret on `Quit` when `leaves`.
    pub(in crate::render) fn quit_question(&mut self, area: Rect, leaves: bool) {
        let pointed = match self.hovered {
            Some(Hovered::QuitAnswer(leaves)) => Some(leaves),
            _ => None,
        };
        let question = Question {
            title: " quit ",
            asks: "Quit vigia?",
            means: &["Your notes are kept.".to_owned()],
            answers: STAY,
            hints: &[
                " ←→ move · Space choose · q quit · Esc stay ",
                " ←→ · Space · q · Esc ",
                "",
            ],
        };
        self.question(area, &question, leaves, pointed);
    }

    /// `question` at `area`, its caret on the second answer when `second`.
    pub(super) fn question(
        &mut self,
        area: Rect,
        question: &Question<'_>,
        second: bool,
        pointed: Option<bool>,
    ) {
        let dim = self.theme.chrome_dim;
        let width = usize::from(area.width);
        self.blank(area, dim);
        let title = format!("─{}", question.title);
        self.box_edge(area.x, area.y, width, self.corners(true), (&title, ""), dim);
        if !matches!(self.glyphs, Glyphs::Block) {
            let room = question.title.len();
            self.put(area.x + 2, area.y, question.title, room, self.theme.chrome);
        }
        self.sheet_pipes_over(area, area.y + 1);
        let (x, room) = (area.x + 3, width.saturating_sub(5));
        let y = area.y + if area.height == ASK_ROWS.0 { 2 } else { 1 };
        self.put(x, y, question.asks, room, self.theme.path_current);
        self.put(
            x,
            y + 1,
            widest_fitting_or_last(question.means, room),
            room,
            dim,
        );
        let answers = answer_cells(area, question.answers).into_iter();
        for ((at, label), is_second) in answers.zip(question.answers).zip([false, true]) {
            let on = second == is_second;
            let mut ink: Style = row_ink(self.theme, on, pointed == Some(is_second));
            if is_second && on {
                ink = self.theme.removed;
            }
            if on {
                self.put(at.left, at.row, CARET, 1, ink);
            }
            self.put(at.left + 2, at.row, label, label.len(), ink);
        }
        let room = width.saturating_sub(2 + MENU_EDGE_RULE);
        let hint = widest_fitting_or_last(question.hints, room);
        let y = area.y + area.height - 1;
        self.box_edge(area.x, y, width, self.corners(false), (hint, ""), dim);
    }
}

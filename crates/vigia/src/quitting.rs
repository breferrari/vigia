//! The question `q` asks before the pane quits.

use ratatui::crossterm::event::{
    Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};

use crate::input::QuitCells;

/// What an event means to the open question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitRoute {
    /// Quit.
    Quit,
    /// Put the question away.
    Stay,
    /// Move the caret to the other answer.
    Move,
    /// The question took it, and nothing follows.
    Taken,
    /// It is the pane's.
    Through,
}

/// What `event` means while the question is up with its caret on `Quit` when
/// `leaves`. `cells` is where it is drawn, and `None` on a pane that has become
/// too small for it: then only `Esc` and `q` are the question's.
#[must_use]
pub fn quit_route(event: &Event, leaves: bool, cells: Option<&QuitCells>) -> QuitRoute {
    match event {
        Event::Key(key) if key.kind == KeyEventKind::Release => QuitRoute::Taken,
        Event::Key(key) if key.modifiers.contains(KeyModifiers::CONTROL) => match key.code {
            KeyCode::Char('c' | 'd' | 'l') => QuitRoute::Through,
            _ if cells.is_some() => QuitRoute::Taken,
            _ => QuitRoute::Through,
        },
        Event::Key(key) => match key.code {
            KeyCode::Char('q') => QuitRoute::Quit,
            KeyCode::Esc => QuitRoute::Stay,
            _ if cells.is_none() => QuitRoute::Through,
            KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down | KeyCode::Tab => {
                QuitRoute::Move
            }
            KeyCode::Char(' ') | KeyCode::Enter => answered(leaves),
            _ => QuitRoute::Taken,
        },
        // A pointer moving only lights what it is over, which the regions say.
        Event::Mouse(mouse) if mouse.kind == MouseEventKind::Moved => QuitRoute::Through,
        Event::Mouse(mouse) => match cells {
            Some(cells) if mouse.kind == MouseEventKind::Down(MouseButton::Left) => cells
                .answer_at(mouse.column, mouse.row)
                .map_or(QuitRoute::Taken, answered),
            Some(_) => QuitRoute::Taken,
            None => QuitRoute::Through,
        },
        _ => QuitRoute::Through,
    }
}

const fn answered(leaves: bool) -> QuitRoute {
    if leaves {
        QuitRoute::Quit
    } else {
        QuitRoute::Stay
    }
}

//! The worktree menu: the repository's worktrees, dropped from the header's name.

use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use crate::input::Sheet;

/// What one terminal event means while the menu is open.
///
/// The history list's shape: the bare arrows and `Esc` are the menu's, and every
/// other key reaches the pane underneath.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreesRoute {
    /// Move the caret by this many rows, negative for up.
    Move(isize),
    /// Put the menu away and do nothing else with the event.
    Close,
    /// The menu's own, and it means nothing.
    Inert,
    /// Not the menu's to answer.
    Through,
}

/// Where `event` goes while the menu is drawn over `over`. A press outside it
/// closes it, as it closes every other overlay.
#[must_use]
pub fn worktrees_route(event: &Event, over: Option<Sheet>) -> WorktreesRoute {
    match event {
        Event::Key(key) => key_route(key, over.is_some()),
        Event::Mouse(mouse) => mouse_route(mouse, over),
        _ => WorktreesRoute::Through,
    }
}

/// `drawn` keeps a menu the pane is too short to draw from taking the arrows.
fn key_route(key: &KeyEvent, drawn: bool) -> WorktreesRoute {
    if key.kind == KeyEventKind::Release {
        return WorktreesRoute::Inert;
    }
    if key
        .modifiers
        .intersects(KeyModifiers::SHIFT | KeyModifiers::CONTROL)
    {
        return WorktreesRoute::Through;
    }
    match key.code {
        KeyCode::Esc => WorktreesRoute::Close,
        _ if !drawn => WorktreesRoute::Through,
        KeyCode::Down => WorktreesRoute::Move(1),
        KeyCode::Up => WorktreesRoute::Move(-1),
        // Taken and unused until a worktree can be opened, so a reader's habit
        // from the other menus does not page the diff behind this one.
        KeyCode::Char(' ') | KeyCode::Enter => WorktreesRoute::Inert,
        _ => WorktreesRoute::Through,
    }
}

fn mouse_route(mouse: &MouseEvent, over: Option<Sheet>) -> WorktreesRoute {
    let Some(over) = over else {
        return WorktreesRoute::Through;
    };
    let inside = over.covers(mouse.column, mouse.row);
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) if inside => WorktreesRoute::Inert,
        MouseEventKind::Down(_) if !inside => WorktreesRoute::Close,
        _ => WorktreesRoute::Through,
    }
}

/// The menu as one frame draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeMenu {
    /// Where the reader is inside it.
    pub caret: crate::positions::Caret,
}

//! Where an event goes while a box with a caret has the keys.

use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEvent, MouseEventKind,
};

use crate::input::{Sheet, StripHit};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route<T> {
    Move(isize),
    Pick,
    Row(u16),
    Own(T),
    Close,
    Inert,
    Through,
}

pub(crate) fn route<T>(
    event: &Event,
    over: Option<Sheet>,
    own_key: impl FnOnce(&KeyEvent, bool) -> Option<T>,
    own_strip: impl FnOnce(StripHit) -> Option<T>,
    unowned: Route<T>,
) -> Route<T> {
    match event {
        Event::Key(key) if key.kind == KeyEventKind::Release => Route::Inert,
        Event::Key(key) => {
            let drawn = over.is_some();
            own_key(key, drawn).map_or_else(|| key_route(key, drawn, unowned), Route::Own)
        }
        Event::Mouse(mouse) => mouse_route(mouse, over, own_strip),
        _ => Route::Through,
    }
}

fn key_route<T>(key: &KeyEvent, drawn: bool, unowned: Route<T>) -> Route<T> {
    match key.code {
        KeyCode::Esc => Route::Close,
        // A box too big for the pane must not take the arrows: nothing on screen would
        // say why scrolling stopped.
        _ if !drawn => Route::Through,
        KeyCode::Down => Route::Move(1),
        KeyCode::Up => Route::Move(-1),
        KeyCode::Char(' ') | KeyCode::Enter => Route::Pick,
        _ => unowned,
    }
}

fn mouse_route<T>(
    mouse: &MouseEvent,
    over: Option<Sheet>,
    own_strip: impl FnOnce(StripHit) -> Option<T>,
) -> Route<T> {
    let Some(over) = over else {
        return Route::Through;
    };
    let (column, row) = (mouse.column, mouse.row);
    let inside = over.covers(column, row);
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) if inside => {
            if (column, row) == over.close {
                return Route::Close;
            }
            if let Some(own) = over.strip.hit(column, row).and_then(own_strip) {
                return Route::Own(own);
            }
            over.row_at(row).map_or(Route::Inert, Route::Row)
        }
        MouseEventKind::Down(_) if !inside => Route::Close,
        MouseEventKind::ScrollDown if inside => Route::Move(1),
        MouseEventKind::ScrollUp if inside => Route::Move(-1),
        _ => Route::Through,
    }
}

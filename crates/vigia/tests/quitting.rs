//! The question `q` asks before the pane quits.

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use vigia::{
    Action, App, Chrome, Glyphs, Hovered, Pointing, QuitRoute, Regions, Theme, action_for,
    body_layout, quit_route, regions, render,
};
use vigia_core::{Highlighter, History, Standing};

use support::{Scratch, materialise};

const FILES: usize = 3;

fn key(code: KeyCode) -> Event {
    Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn control(letter: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL))
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> Event {
    Event::Mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    })
}

fn chrome(app: &App) -> Chrome {
    app.chrome(
        "fixture",
        Some("main"),
        vigia::Stood {
            standing: &Standing::Current,
            now: 0,
        },
        Pointing::default(),
        Default::default(),
        "",
    )
}

/// A pane `width` by `height` after `actions`, as drawn, and its regions.
fn drawn(name: &str, width: u16, height: u16, actions: &[Action]) -> (App, String, Regions) {
    let scratch = Scratch::large_diff(name, FILES, 40);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let (mut app, at) = (App::new(), Rect::new(0, 0, width, height));
    for action in actions {
        assert!(
            app.apply(*action, &mut frame, 10).expect("apply"),
            "{action:?} quit"
        );
    }
    let chrome = chrome(&app);
    let body = body_layout(at, &chrome, FILES, FILES);
    let view = app
        .view(&mut frame, &mut Highlighter::eager(), &History::new(), body)
        .expect("view");
    let mut buf = Buffer::empty(at);
    render(
        &mut buf,
        at,
        &view,
        &Theme::default(),
        Glyphs::default(),
        &chrome,
    );
    let row = |y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>();
    let text = (0..height).map(row).collect::<Vec<_>>().join("\n");
    (app, text, regions(at, &chrome, &view))
}

#[test]
fn quit_asks() {
    assert_eq!(
        action_for(&key(KeyCode::Char('q')), Regions::default()),
        Some(Action::AskQuit)
    );
    let (app, text, laid) = drawn("quit-asks", 80, 24, &[Action::AskQuit]);
    assert_eq!(app.asks_to_quit(), Some(false), "the caret starts on Quit");
    assert!(laid.quit.is_some(), "{text}");
    insta::assert_snapshot!(text);
}

#[test]
fn quit_over_menu() {
    let (_, text, laid) = drawn(
        "quit-over-menu",
        80,
        24,
        &[Action::ToggleMenu, Action::AskQuit],
    );
    assert!(laid.menu().is_some(), "the menu closed");
    assert!(text.contains("Quit vigia?"), "{text}");
}

#[test]
fn quit_sizes() {
    // Drawn whole, or not at all.
    for (width, height) in [(40, 24), (30, 12), (200, 60), (80, 9), (26, 10)] {
        let name = format!("quit-size-{width}-{height}");
        let (_, text, laid) = drawn(&name, width, height, &[Action::AskQuit]);
        let whole = ["Quit vigia?", "Your notes are kept.", "Stay", "  Quit"];
        let seen = whole.iter().filter(|word| text.contains(**word)).count();
        assert_eq!(
            seen,
            if laid.quit.is_some() { whole.len() } else { 0 },
            "{width}x{height}:\n{text}"
        );
    }
    let (_, text, laid) = drawn("quit-size-none", 60, 5, &[Action::AskQuit]);
    assert!(laid.quit.is_none(), "{text}");
}

#[test]
fn keys_answer() {
    let (_, _, laid) = drawn("quit-keys", 80, 24, &[Action::AskQuit]);
    let cells = laid.quit.as_ref();
    let route = |event: &Event, leaves| quit_route(event, leaves, cells);
    for leaves in [false, true] {
        assert_eq!(route(&key(KeyCode::Char('q')), leaves), QuitRoute::Quit);
        assert_eq!(route(&key(KeyCode::Esc), leaves), QuitRoute::Stay);
        for chosen in [KeyCode::Enter, KeyCode::Char(' ')] {
            let want = [QuitRoute::Stay, QuitRoute::Quit][usize::from(leaves)];
            assert_eq!(route(&key(chosen), leaves), want, "{chosen:?}");
        }
        for moves in [KeyCode::Left, KeyCode::Right, KeyCode::Tab] {
            assert_eq!(route(&key(moves), leaves), QuitRoute::Move);
        }
        for other in [KeyCode::Char('j'), KeyCode::Char('?'), KeyCode::PageDown] {
            assert_eq!(route(&key(other), leaves), QuitRoute::Taken, "{other:?}");
        }
        for out in ['c', 'd', 'l'] {
            assert_eq!(route(&control(out), leaves), QuitRoute::Through, "{out}");
        }
    }
    // A pane that shrank under the question still has both ways on.
    for (code, want) in [
        (KeyCode::Char('q'), QuitRoute::Quit),
        (KeyCode::Esc, QuitRoute::Stay),
        (KeyCode::Char('j'), QuitRoute::Through),
    ] {
        assert_eq!(quit_route(&key(code), false, None), want);
    }
}

#[test]
fn clicks_answer() {
    let (_, text, laid) = drawn("quit-clicks", 80, 24, &[Action::AskQuit]);
    let cells = laid.quit.expect("drawn");
    let down = MouseEventKind::Down(MouseButton::Left);
    let [stay, quit] = cells.answers;
    let row = text.lines().nth(usize::from(quit.row)).expect("a row");
    assert!(row.contains("Stay") && row.contains("Quit"), "{row}");
    for (at, leaves, want) in [
        (stay, true, QuitRoute::Stay),
        (quit, false, QuitRoute::Quit),
    ] {
        let event = mouse(down, at.left + 2, at.row);
        assert_eq!(quit_route(&event, leaves, Some(&cells)), want);
        assert_eq!(
            laid.hover_at(at.left + 2, at.row),
            Some(Hovered::QuitAnswer(want == QuitRoute::Quit))
        );
    }
    for outside in [mouse(down, 0, 20), mouse(MouseEventKind::ScrollDown, 0, 20)] {
        assert_eq!(
            quit_route(&outside, true, Some(&cells)),
            QuitRoute::Taken,
            "{outside:?}"
        );
    }
    assert_eq!(laid.hover_at(3, 3), None, "a row under the question lit");
}

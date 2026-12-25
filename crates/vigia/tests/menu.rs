//! The config menu: `m`, the mode it opens, and the two things it must not do.

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use vigia::setup::{Fixed, Hook, Setup};
use vigia::{
    Action, App, Chrome, Glyphs, Hovered, MenuRoute, OverlayCells, Pointing, PositionsRoute, RESET,
    Regions, SETTINGS, Setting, Sheet, TABS, Theme, action_for, body_layout, menu::Row, menu_cell,
    menu_route, positions_route, regions, render, scroll_mark,
};
use vigia_core::{Frame, Highlighter, History, Standing};

use support::{Scratch, materialise};

const WIDE: u16 = 80;
const TALL: u16 = 24;
const FILES: usize = 3;

/// The word the menu's own title bar spells, restated rather than imported: a
/// gate that reads the constant it is checking cannot fail when the constant is
/// wrong.
const TITLE: &str = " config ";

/// The close control's glyph, restated for [`TITLE`]'s reason.
const CLOSE: char = '✕';

/// The mark on the row the caret is on, restated for [`TITLE`]'s reason.
const CARET: char = '▸';

fn area() -> Rect {
    Rect::new(0, 0, WIDE, TALL)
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

fn press(code: KeyCode) -> Event {
    Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn click(column: u16, row: u16) -> Event {
    Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    })
}

fn wheel(kind: MouseEventKind, column: u16, row: u16) -> Event {
    Event::Mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    })
}

/// Drive one action through the app, on a pane of the caller's choosing.
fn apply(app: &mut App, frame: &mut Frame<'_>, at: Rect, action: Action) {
    let height = body_layout(at, &chrome(app), FILES, FILES).diff;
    assert!(
        app.apply(action, frame, height).expect("apply"),
        "{action:?} asked the shell to quit"
    );
}

/// One painted frame at `at`, and the regions that frame published.
fn paint(
    app: &mut App,
    frame: &mut Frame<'_>,
    highlighter: &mut Highlighter,
    history: &History,
    at: Rect,
) -> (Buffer, Regions) {
    paint_on(app, frame, highlighter, history, at, Glyphs::default())
}

/// [`paint`] on one glyph rung.
fn paint_on(
    app: &mut App,
    frame: &mut Frame<'_>,
    highlighter: &mut Highlighter,
    history: &History,
    at: Rect,
    glyphs: Glyphs,
) -> (Buffer, Regions) {
    let chrome = chrome(app);
    let body = body_layout(at, &chrome, FILES, FILES);
    let view = app
        .view(frame, highlighter, history, body)
        .expect("collect a view");
    let mut buf = Buffer::empty(at);
    render(&mut buf, at, &view, &Theme::default(), glyphs, &chrome);
    let laid = regions(at, &chrome, &view);
    (buf, laid)
}

fn text_of(buf: &Buffer, at: Rect) -> String {
    (at.y..at.y + at.height)
        .map(|y| {
            (at.x..at.x + at.width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A fixture, an app and the machinery one paint needs.
struct Pane {
    scratch: Scratch,
    app: App,
    highlighter: Highlighter,
    history: History,
}

impl Pane {
    fn open(name: &str) -> Self {
        Self {
            scratch: Scratch::large_diff(name, FILES, 40),
            app: App::new(),
            highlighter: Highlighter::eager(),
            history: History::new(),
        }
    }

    /// Run `body` with a walked frame in hand.
    fn with<T>(
        &mut self,
        body: impl FnOnce(&mut App, &mut Frame<'_>, &mut Highlighter, &History) -> T,
    ) -> T {
        let worktree = self.scratch.worktree();
        let mut frame = worktree.frame();
        materialise(&mut frame);
        body(
            &mut self.app,
            &mut frame,
            &mut self.highlighter,
            &self.history,
        )
    }
}

/// The word the row carrying `label` ends in, frame and padding taken off.
///
/// Found by the label rather than by the word: a gate that locates its subject
/// by the value it expects cannot fail when the value is wrong.
fn state_of(text: &str, label: &str) -> String {
    text.lines()
        .find(|line| line.contains(label))
        .unwrap_or_else(|| panic!("no row for {label:?}:\n{text}"))
        .trim_end_matches(['\u{2502}', '|'])
        .trim_end()
        .rsplit(' ')
        .next()
        .expect("a row with a word in it")
        .to_owned()
}

/// The box's text on every tab under its strip, in tab order, at `at`.
fn every_tab(
    app: &mut App,
    frame: &mut Frame<'_>,
    highlighter: &mut Highlighter,
    history: &History,
    at: Rect,
) -> Vec<String> {
    (0..TABS.len())
        .map(|tab| {
            apply(app, frame, at, Action::MenuTabTo(tab));
            let (buf, laid) = paint(app, frame, highlighter, history, at);
            let text = drawn(&buf, &laid).0;
            text.lines().skip(2).collect::<Vec<_>>().join("\n")
        })
        .collect()
}

/// The box as it was painted, found in the buffer by its own frame, and held
/// against what `Regions` published.
///
/// Taking the rect from the region alone measures what the pointer is told and
/// says nothing about what was drawn. The two are built by separate calls, so a
/// gate reading only the region stays green while the drawn box moves under it:
/// `no_toggle_the_menu_draws_moves_the_box_it_is_drawn_in` did exactly that
/// against a mutation that tied the drawn box's height to the rail.
fn drawn(buf: &Buffer, laid: &Regions) -> (String, Rect) {
    let area = *buf.area();
    let corners =
        |x: u16, y: u16, of: [char; 2]| of.iter().any(|c| buf[(x, y)].symbol() == c.to_string());
    let (top, left) = (area.y..area.y + area.height)
        .flat_map(|y| (area.x..area.x + area.width).map(move |x| (y, x)))
        .find(|&(y, x)| {
            corners(x, y, ['┌', '╭'])
                && text_of(buf, Rect::new(x, y, area.width - x, 1)).contains(TITLE)
        })
        .expect("no config menu is painted anywhere on this screen");
    let width = (left + 1..area.x + area.width)
        .find(|&x| corners(x, top, ['┐', '╮']))
        .map(|right| right + 1 - left)
        .expect("the painted box has no closing corner on its title bar");
    let height = (top + 1..area.y + area.height)
        .find(|&y| corners(left, y, ['└', '╰']))
        .map(|bottom| bottom + 1 - top)
        .expect("the painted box has no bottom edge");
    let at = Rect::new(left, top, width, height);

    let menu = laid
        .menu()
        .expect("the menu was painted and published no region");
    assert_eq!(
        (menu.left, menu.top, menu.width, menu.height),
        (at.x, at.y, at.width, at.height),
        "the region the pointer is told about is not the box that was drawn"
    );
    (text_of(buf, at), at)
}

#[test]
fn m_is_what_opens_the_config_menu() {
    assert_eq!(
        action_for(&press(KeyCode::Char('m')), Regions::default()),
        Some(Action::ToggleMenu),
        "`m` is not bound to the config menu"
    );

    let mut pane = Pane::open("menu-open");
    pane.with(|app, frame, highlighter, history| {
        let (_, laid) = paint(app, frame, highlighter, history, area());
        assert!(
            laid.menu().is_none(),
            "the pane opened with a menu already up"
        );

        apply(app, frame, area(), Action::ToggleMenu);
        let (buf, laid) = paint(app, frame, highlighter, history, area());
        let (text, _) = drawn(&buf, &laid);
        assert!(text.contains(TITLE), "the box is not titled:\n{text}");
        assert!(
            text.contains(CLOSE),
            "the box carries no close control:\n{text}"
        );

        apply(app, frame, area(), Action::ToggleMenu);
        let (_, laid) = paint(app, frame, highlighter, history, area());
        assert!(laid.menu().is_none(), "`m` a second time left the menu up");
    });
}

#[test]
fn every_row_names_its_setting_in_at_most_three_words() {
    // A settings list names each setting, and prose describing what it does
    // is what these rows read as before.
    // The one row that reads as it does in the notes list.
    let named = SETTINGS.into_iter().filter(|it| *it != Setting::AutoSend);
    for label in named.map(Setting::label).chain([RESET]) {
        assert!(
            label.split_whitespace().count() <= 3,
            "{label:?} is a phrase, not a setting's name"
        );
        let mut chars = label.chars();
        assert!(
            chars.next().is_some_and(char::is_uppercase) && chars.all(|c| !c.is_uppercase()),
            "{label:?} is not in sentence case"
        );
    }
}

#[test]
fn menu_rows() {
    // Driven through the real `App` rather than a hand-built `Chrome`, so the
    // assignment that fills each row from the pane's own state is inside what
    // this gate can see.
    let mut pane = Pane::open("menu-rows");
    pane.with(|app, frame, highlighter, history| {
        apply(app, frame, area(), Action::ToggleMenu);
        for setting in SETTINGS.into_iter() {
            let held = TABS
                .iter()
                .flat_map(|(_, rows)| rows.iter())
                .filter(|row| **row == Row::Toggle(setting));
            assert_eq!(held.count(), 1, "{setting:?} is not on exactly one tab");
        }
        let tabs = every_tab(app, frame, highlighter, history, area());
        for (text, (name, rows)) in tabs.iter().zip(TABS) {
            for row in rows {
                assert!(
                    text.contains(row.label()),
                    "the {name} tab never draws {:?}:\n{text}",
                    row.label()
                );
            }
        }

        // The wire, not the painter: `f` is on at launch and `r` is off, so the
        // two words have to differ on the rows that carry them.
        let (view, look) = (&tabs[0], &tabs[1]);
        assert_eq!(
            state_of(view, Setting::Follow.label()),
            "on",
            "follow is on at launch and its row does not say so:\n{view}"
        );
        assert_eq!(
            state_of(look, Setting::Rail.label()),
            "off",
            "the rail is off at launch and its row does not say so:\n{look}"
        );

        // And it moves with the pane rather than being drawn once.
        apply(app, frame, area(), Action::ToggleRail);
        apply(app, frame, area(), Action::MenuTabTo(1));
        let (buf, laid) = paint(app, frame, highlighter, history, area());
        let (text, _) = drawn(&buf, &laid);
        assert_eq!(
            state_of(&text, Setting::Rail.label()),
            "on",
            "the rail was turned on and its row still reads off:\n{text}"
        );
    });
}

#[test]
fn every_settings_action_moves_its_own_row_and_no_other() {
    // `Setting` carries a label and an action in one table, and a row wired to its
    // neighbour's action is invisible to every per-row check: flipping it still
    // changes *a* setting, and the assertion that some state moved still passes.
    // Found by mutation, not by reading: pointing `Icons` at `Action::ToggleLinks`
    // left all twelve gates green.
    let mut pane = Pane::open("menu-wiring");
    pane.with(|app, frame, highlighter, _history| {
        let _ = highlighter;
        for setting in SETTINGS {
            let before = app.settings();
            apply(app, frame, area(), setting.action());
            let after = app.settings();
            for other in SETTINGS {
                let moved = other.of(before) != other.of(after);
                assert_eq!(
                    moved,
                    other == setting,
                    "flipping {:?} moved {:?}, so the two rows do not have                      disjoint state",
                    setting.label(),
                    other.label()
                );
            }
            // Back, so each setting is measured from the same pane.
            apply(app, frame, area(), setting.action());
            assert_eq!(
                app.settings(),
                before,
                "flipping {:?} twice did not put the pane back",
                setting.label()
            );
        }
    });
}

#[test]
fn the_caret_moves_and_space_flips_the_row_it_is_on() {
    let mut pane = Pane::open("menu-caret");
    pane.with(|app, frame, highlighter, history| {
        apply(app, frame, area(), Action::ToggleMenu);
        let (buf, laid) = paint(app, frame, highlighter, history, area());
        let (text, _) = drawn(&buf, &laid);
        let carets = |text: &str| {
            text.lines()
                .position(|line| line.contains(CARET))
                .expect("no caret is drawn")
        };
        let first = carets(&text);

        apply(app, frame, area(), Action::MenuMove(1));
        let (buf, laid) = paint(app, frame, highlighter, history, area());
        let (text, _) = drawn(&buf, &laid);
        assert_eq!(
            carets(&text),
            first + 1,
            "the caret did not move a row down:\n{text}"
        );

        // The second row is staged, which is off, and `Space` is what flips it.
        assert!(!app.settings().staged, "staged started on");
        apply(app, frame, area(), Action::MenuFlip);
        assert!(app.settings().staged, "the flip did not reach staged");

        // And it clamps rather than wrapping, on the last row a caret may sit on.
        for _ in 0..TABS[0].1.len() * 2 {
            apply(app, frame, area(), Action::MenuMove(1));
        }
        let (buf, laid) = paint(app, frame, highlighter, history, area());
        let (text, _) = drawn(&buf, &laid);
        assert_eq!(
            carets(&text),
            first + TABS[0].1.len() - 1,
            "the caret wrapped past the last row instead of stopping:\n{text}"
        );
    });
}

#[test]
fn menu_keys() {
    // A box on screen, because the keys below are the menu's only while one is
    // drawn: `a_menu_with_no_room_to_draw_takes_no_keys_but_still_closes` is the
    // other side of that.
    let over = Some(Sheet {
        left: 0,
        top: 1,
        width: 40,
        height: 13,
        close: (36, 1),
        ..Sheet::default()
    });
    for (code, route) in [
        (KeyCode::Char(' '), MenuRoute::Flip),
        (KeyCode::Enter, MenuRoute::Flip),
        (KeyCode::Down, MenuRoute::Move(1)),
        (KeyCode::Up, MenuRoute::Move(-1)),
        (KeyCode::Left, MenuRoute::Change(-1)),
        (KeyCode::Right, MenuRoute::Change(1)),
        (KeyCode::Tab, MenuRoute::Tab(1)),
        (KeyCode::Esc, MenuRoute::Close),
        (KeyCode::Char('m'), MenuRoute::Close),
        // The quit key still quits.
        (KeyCode::Char('q'), MenuRoute::Through),
        // The menu is modal, so a view key does nothing while it is drawn.
        (KeyCode::Char('r'), MenuRoute::Inert),
        (KeyCode::Char('j'), MenuRoute::Inert),
        (KeyCode::Char('?'), MenuRoute::Inert),
        (KeyCode::Char('a'), MenuRoute::Inert),
    ] {
        assert_eq!(menu_route(&press(code), over), route, "{code:?}");
    }
    let shift_tab = Event::Key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT));
    assert_eq!(
        menu_route(&shift_tab, over),
        MenuRoute::Tab(-1),
        "Shift-Tab"
    );
    for (code, held, route) in [
        (KeyCode::Down, KeyModifiers::SHIFT, MenuRoute::Move(1)),
        (KeyCode::Esc, KeyModifiers::SHIFT, MenuRoute::Close),
        (KeyCode::Down, KeyModifiers::CONTROL, MenuRoute::Inert),
        (KeyCode::Esc, KeyModifiers::CONTROL, MenuRoute::Inert),
        (KeyCode::Tab, KeyModifiers::CONTROL, MenuRoute::Tab(1)),
    ] {
        let event = Event::Key(KeyEvent::new(code, held));
        assert_eq!(menu_route(&event, over), route, "{held:?} {code:?}");
    }
    for (letter, route) in [
        ('c', MenuRoute::Through),
        ('d', MenuRoute::Through),
        ('l', MenuRoute::Through),
        ('u', MenuRoute::Inert),
    ] {
        let control = Event::Key(KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL));
        assert_eq!(menu_route(&control, over), route, "Ctrl-{letter}");
    }
}

#[test]
fn esc_closes_the_menu_and_not_the_program() {
    let mut pane = Pane::open("menu-esc");
    pane.with(|app, frame, highlighter, history| {
        apply(app, frame, area(), Action::ToggleMenu);
        let height = body_layout(area(), &chrome(app), FILES, FILES).diff;
        assert!(
            app.apply(Action::Escape, frame, height).expect("escape"),
            "Esc over the menu asked the shell to quit"
        );
        let (_, laid) = paint(app, frame, highlighter, history, area());
        assert!(laid.menu().is_none(), "Esc left the menu up");

        assert!(
            app.apply(Action::Escape, frame, height).expect("escape"),
            "Esc over a bare pane quit"
        );
    });
}

#[test]
fn a_click_anywhere_on_a_row_flips_that_row() {
    let mut pane = Pane::open("menu-click");
    pane.with(|app, frame, highlighter, history| {
        apply(app, frame, area(), Action::ToggleMenu);
        let (_, laid) = paint(app, frame, highlighter, history, area());
        let menu = laid.menu().expect("a menu region");

        // The second drawn row is staged. The name is the target, not the state
        // cell: three columns is a hostile thing to aim at.
        let row = menu.first + 1;
        let on_name = click(menu.left + 6, row);
        assert_eq!(
            menu_route(&on_name, Some(menu)),
            MenuRoute::Row(1),
            "a press on a row's name is not that row's"
        );

        apply(app, frame, area(), Action::MenuRow(1));
        assert!(app.settings().staged, "the click did not reach staged");
        // The caret follows the pointer, so arrowing after a click does not jump
        // somewhere stale.
        apply(app, frame, area(), Action::MenuFlip);
        assert!(!app.settings().staged, "the caret did not follow the click");
    });
}

#[test]
fn a_pointer_marks_the_row_it_rests_on_and_leaves_the_caret_where_it_was() {
    let mut pane = Pane::open("menu-hover");
    pane.with(|app, frame, highlighter, history| {
        apply(app, frame, area(), Action::ToggleMenu);
        let (_, laid) = paint(app, frame, highlighter, history, area());
        let menu = laid.menu().expect("a menu region");

        // The third drawn row, which the caret is not on.
        let row = menu.first + 2;
        let over = Regions {
            overlay: Some(OverlayCells::Menu(menu)),
            ..Regions::default()
        };
        assert_eq!(
            over.hover_at(menu.left + 6, row),
            Some(Hovered::MenuRow(row)),
            "a pointer resting on a row is not told it is over one"
        );
        // Its own variant, so a listed file underneath the overlay is not marked
        // by a pointer that is nowhere near the list.
        assert_ne!(
            over.hover_at(menu.left + 6, row),
            Some(Hovered::Row(row)),
            "the menu's rows report themselves as listed files"
        );
        // And the frame is not a row.
        assert_eq!(
            over.hover_at(menu.left, menu.top + 1),
            None,
            "the box's own frame reports itself as a row"
        );

        let mut ink = |hovered: Option<Hovered>| {
            let chrome = Chrome {
                hovered,
                ..chrome(app)
            };
            let body = body_layout(area(), &chrome, FILES, FILES);
            let view = app
                .view(frame, highlighter, history, body)
                .expect("collect a view");
            let mut buf = Buffer::empty(area());
            render(
                &mut buf,
                area(),
                &view,
                &Theme::default(),
                Glyphs::default(),
                &chrome,
            );
            buf[(menu.left + 6, row)]
                .modifier
                .contains(Modifier::UNDERLINED)
        };
        // A row is underlined only while the pointer is on it.
        assert!(
            ink(Some(Hovered::MenuRow(row))),
            "a pointer resting on a row does not underline it"
        );
        assert!(!ink(None), "a row is underlined with no pointer on it");
    });
}

#[test]
fn a_press_outside_closes_it_and_the_control_closes_it() {
    let mut pane = Pane::open("menu-dismiss");
    pane.with(|app, frame, highlighter, history| {
        apply(app, frame, area(), Action::ToggleMenu);
        let (_, laid) = paint(app, frame, highlighter, history, area());
        let menu = laid.menu().expect("a menu region");

        assert_eq!(
            menu_route(&click(menu.close.0, menu.close.1), Some(menu)),
            MenuRoute::Close,
            "the close control does not close it"
        );
        assert_eq!(
            menu_route(&click(0, 0), Some(menu)),
            MenuRoute::Close,
            "a press outside it does not close it"
        );
        // Its own frame is inert: a press there is not a row and is not a dismissal.
        assert_eq!(
            menu_route(&click(menu.left, menu.top + 1), Some(menu)),
            MenuRoute::Inert,
            "a press on the box's own frame did something"
        );
    });
}

#[test]
fn no_toggle_the_menu_draws_moves_the_box_it_is_drawn_in() {
    // Spec §11.2 B22's "nothing moves the box", as a gate rather than a
    // sentence. `render::menu_plan` takes the pane and the footer's height, and
    // never the body's split, so a toggle that reshapes the body underneath
    // cannot reach it. The two most likely to be pressed from a menu, `r` and
    // `o`, are exactly the two that reshape it.
    let mut pane = Pane::open("menu-still");
    pane.with(|app, frame, highlighter, history| {
        apply(app, frame, area(), Action::ToggleMenu);
        let (buf, laid) = paint(app, frame, highlighter, history, area());
        // Off the painted cells, not off the published region: the region is where
        // the pointer is told the box is, and the claim is about where it was drawn.
        let (_, first) = drawn(&buf, &laid);

        for setting in SETTINGS {
            apply(app, frame, area(), setting.action());
            let (buf, laid) = paint(app, frame, highlighter, history, area());
            let (_, now) = drawn(&buf, &laid);
            assert_eq!(
                now,
                first,
                "flipping {:?} moved the box under the reader's hand",
                setting.label()
            );
            // Put it back, so each toggle is measured from the same pane.
            apply(app, frame, area(), setting.action());
        }
    });
}

#[test]
fn short_pane_scrolls() {
    let mut pane = Pane::open("menu-short");
    pane.with(|app, frame, highlighter, history| {
        // Tall enough for a box, too short for a whole tab of rows.
        let short = Rect::new(0, 0, WIDE, 7);
        apply(app, frame, short, Action::ToggleMenu);
        let rows = TABS[0].1.len();
        let (buf, laid) = paint(app, frame, highlighter, history, short);
        let (text, _) = drawn(&buf, &laid);
        let first = TABS[0].1[0].label();
        let last = TABS[0].1[rows - 1].label();
        assert!(
            text.contains(first) && !text.contains(last),
            "the pane was not short enough to hide a row:\n{text}"
        );
        assert!(
            text.contains(&format!("of {rows}")),
            "the menu is hiding rows and its title bar does not say so:\n{text}"
        );

        // And the window follows the caret rather than dropping what is under it.
        for _ in 0..rows {
            apply(app, frame, short, Action::MenuMove(1));
        }
        let (buf, laid) = paint(app, frame, highlighter, history, short);
        let (text, _) = drawn(&buf, &laid);
        assert!(
            text.contains(last),
            "the caret reached the last row and the window did not follow:\n{text}"
        );
        assert!(
            text.contains(CARET),
            "the caret is off the drawn window:\n{text}"
        );
    });
}

#[test]
fn wheel_moves_caret() {
    let mut pane = Pane::open("menu-wheel");
    pane.with(|app, frame, highlighter, history| {
        apply(app, frame, area(), Action::ToggleMenu);
        let (_, laid) = paint(app, frame, highlighter, history, area());
        let over = laid.menu().expect("the menu is drawn");
        assert!(!over.overflow, "the rows do not fit, so this tests nothing");
        let last = TABS[0].1.len() - 1;
        let mut turn = |kind, steps: usize| {
            for _ in 0..steps {
                match menu_route(&wheel(kind, over.left + 2, over.top + 2), Some(over)) {
                    MenuRoute::Move(by) => apply(app, frame, area(), Action::MenuMove(by)),
                    other => panic!("{kind:?} over the box is {other:?}"),
                }
            }
            chrome(app).menu().expect("the menu is open").caret.at
        };
        assert_eq!(turn(MouseEventKind::ScrollDown, 1), 1, "one step down");
        assert_eq!(turn(MouseEventKind::ScrollUp, 1), 0, "one step up");
        assert_eq!(turn(MouseEventKind::ScrollUp, 1), 0, "past the first row");
        assert_eq!(
            turn(MouseEventKind::ScrollDown, last + 2),
            last,
            "past the last row"
        );
        for kind in [MouseEventKind::ScrollDown, MouseEventKind::ScrollUp] {
            assert_eq!(
                menu_route(&wheel(kind, 0, 0), Some(over)),
                MenuRoute::Through,
                "{kind:?} outside the box did not reach the diff"
            );
        }
    });
}

#[test]
fn forty_columns() {
    let mut pane = Pane::open("menu-narrow");
    pane.with(|app, frame, highlighter, history| {
        let narrow = Rect::new(0, 0, 40, TALL);
        apply(app, frame, narrow, Action::ToggleMenu);
        let (buf, laid) = paint(app, frame, highlighter, history, narrow);
        let (text, at) = drawn(&buf, &laid);
        assert!(
            at.x + at.width <= narrow.width,
            "the box runs off a forty-column pane"
        );
        // I6's floor takes the legend's shorter rung rather than dropping it.
        assert!(
            text.lines().last().is_some_and(|edge| edge.contains("Esc")),
            "the bottom edge names no keys at forty columns:\n{text}"
        );
        let tabs = every_tab(app, frame, highlighter, history, narrow);
        for (text, (_, rows)) in tabs.iter().zip(TABS) {
            for row in rows {
                assert!(
                    text.contains(row.short()),
                    "{:?} is cut at forty columns:\n{text}",
                    row.short()
                );
            }
        }
    });
}

/// Every pane the box could be asked to draw in, including the ones below its
/// floor.
///
/// The bounds are the drawer's, not the product's: the spec's I6 names forty
/// columns, and `menu_plan` is asked for a box at every size a terminal can be,
/// so the region below forty is exactly where an underflow or a rect past the
/// buffer would hide from every other gate here. Zero is in both ranges because a
/// pane can be reported at zero between a resize and the frame after it.
const SWEEP_WIDTHS: std::ops::RangeInclusive<u16> = 0..=160;
const SWEEP_HEIGHTS: std::ops::RangeInclusive<u16> = 0..=48;

#[test]
fn the_box_never_leaves_the_pane_at_any_size_a_terminal_can_be() {
    let mut pane = Pane::open("menu-sweep");
    pane.with(|app, frame, highlighter, history| {
        apply(app, frame, area(), Action::ToggleMenu);
        let (mut drew, mut declined) = (0usize, 0usize);
        for w in SWEEP_WIDTHS {
            for h in SWEEP_HEIGHTS {
                let at = Rect::new(0, 0, w, h);
                let (buf, laid) = paint(app, frame, highlighter, history, at);
                let Some(menu) = laid.menu() else {
                    declined += 1;
                    continue;
                };
                drew += 1;
                assert!(
                    menu.left + menu.width <= w && menu.top + menu.height <= h,
                    "at {w}x{h} the box runs from ({}, {}) for {}x{}, past the pane",
                    menu.left,
                    menu.top,
                    menu.width,
                    menu.height
                );
                // The header owns row zero and the footer owns the rows under the
                // body, so a box over either is a box the reader cannot read past.
                assert!(menu.top >= 1, "at {w}x{h} the box covers the header row");
                // And what was published is what was painted, which is `drawn`'s
                // own assertion. It also proves the box is really on the screen
                // rather than only in a rect.
                let (_, painted) = drawn(&buf, &laid);
                assert_eq!(
                    (painted.x, painted.y, painted.width, painted.height),
                    (menu.left, menu.top, menu.width, menu.height),
                    "at {w}x{h} the painted box is not the published one"
                );
            }
        }
        // Non-vacuity, both ways: a sweep that drew nothing would pass every
        // assertion above, and one that drew everywhere would never reach the
        // floor this is aimed at.
        assert!(
            drew > 0 && declined > 0,
            "the sweep drew {drew} boxes and declined {declined}, so it never              crossed the floor it exists to cross"
        );
    });
}

#[test]
fn a_menu_with_no_room_to_draw_takes_no_keys_but_still_closes() {
    // A pane too short for the box keeps the request, the way `rail on` below 134
    // columns does. What it may not do is take the arrows: a reader who pressed
    // `m`, saw nothing, and then found scrolling gone has no way to learn why.
    let mut pane = Pane::open("menu-no-room");
    pane.with(|app, frame, highlighter, history| {
        let cramped = Rect::new(0, 0, WIDE, 5);
        apply(app, frame, cramped, Action::ToggleMenu);
        let (_, laid) = paint(app, frame, highlighter, history, cramped);
        assert!(
            laid.menu().is_none(),
            "this pane is not short enough to refuse the box, so the assertions \n             below are about a pane that draws one"
        );
        assert!(app.menu_open(), "the request did not survive the short pane");

        for code in [
            KeyCode::Down,
            KeyCode::Up,
            KeyCode::Char(' '),
            KeyCode::Enter,
        ] {
            assert_eq!(
                menu_route(&press(code), laid.menu()),
                MenuRoute::Through,
                "{code:?} was taken by a menu that is not on screen"
            );
        }
        // And the state is still reachable, or a reader would be holding a mode
        // they can neither see nor put down.
        assert_eq!(menu_route(&press(KeyCode::Esc), laid.menu()), MenuRoute::Close);

        // The same keys are the menu's again the moment there is room for it.
        let (_, laid) = paint(app, frame, highlighter, history, area());
        assert!(
            laid.menu().is_some(),
            "the request did not come back with the room"
        );
        assert_eq!(
            menu_route(&press(KeyCode::Down), laid.menu()),
            MenuRoute::Move(1)
        );
    });
}

#[test]
fn a_row_whose_walk_failed_goes_back_rather_than_lying() {
    // `a` is the one row that changes what the frame walks, and a walk can fail.
    // Before the menu nothing on screen said which run was drawn, so the state
    // could disagree with the pane in silence; a row spelling `on` over a run the
    // pane is not drawing is the disagreement the word makes visible.
    let mut pane = Pane::open("menu-walk-fails");
    let root = pane.scratch.root().to_owned();
    pane.with(|app, frame, _highlighter, _history| {
        apply(app, frame, area(), Action::ToggleMenu);
        assert!(!app.settings().staged, "the staged run started drawn");
        // Off the first row, or the restore below has nothing to restore.
        apply(app, frame, area(), Action::File(1));
        let deep = app.position();
        assert_ne!(deep, Default::default(), "the fixture has one file");

        // A repository with no HEAD is one `Frame::advance` cannot walk.
        std::fs::remove_file(root.join(".git/HEAD")).expect("remove HEAD");
        let height = body_layout(area(), &chrome(app), FILES, FILES).diff;
        app.apply(Setting::Staged.action(), frame, height)
            .expect("a failed walk is not a reason to quit");

        assert!(
            !app.settings().staged,
            "the walk failed and the row still reads on, so the menu is telling \n             the reader about a run the pane is not drawing"
        );
        assert!(
            app.notice().is_some(),
            "the walk failed and the footer says nothing"
        );
        assert_eq!(
            app.position(),
            deep,
            "the walk failed and the reader was sent to the top of a frame they              were already reading"
        );
    });
}

#[test]
fn the_menus_own_actions_move_nothing_but_the_menu() {
    // Every new variant answers three exhaustive tables, and an exhaustive match
    // only proves an arm exists. These are the answers.
    let every = [
        Action::ToggleMenu,
        Action::CloseMenu,
        Action::MenuMove(1),
        Action::MenuFlip,
        Action::MenuRow(0),
        Action::ToggleIcons,
        Action::ToggleLinks,
        Action::ToggleAutoSend,
    ];
    for action in every {
        assert!(
            !action.is_manual_scroll(),
            "{action:?} counts as the reader moving the viewport, so it would \n             disengage follow"
        );
        assert!(
            !action.needs_height(),
            "{action:?} asks the shell for a height, which walks the diff to \n             answer a question about a box drawn over it"
        );
        assert_eq!(
            scroll_mark(action, Regions::default()),
            None,
            "{action:?} lights a scrollbar it does not move"
        );
    }
    // The caret steps, so `n` presses is one action carrying `n`; the rest repeat
    // as themselves.
    assert_eq!(Action::MenuMove(1).repeated(3), Action::MenuMove(3));
    assert_eq!(Action::MenuFlip.repeated(3), Action::MenuFlip);
    assert_eq!(Action::ToggleMenu.repeated(3), Action::ToggleMenu);

    // And follow survives the menu, which is what `is_manual_scroll` above buys:
    // I5's promise is about the pane, and opening a box over it changes nothing.
    let mut pane = Pane::open("menu-follow");
    pane.with(|app, frame, _highlighter, _history| {
        assert!(app.following(), "the pane did not start following");
        for action in [
            Action::ToggleMenu,
            Action::MenuMove(1),
            Action::MenuRow(0),
            Action::CloseMenu,
        ] {
            apply(app, frame, area(), action);
            assert!(
                app.following(),
                "{action:?} disengaged follow, which is I5's promise about a pane \n                 nobody scrolled"
            );
        }
    });
}

/// Whether a region answers for the cell at a column and row.
type Answers = fn(Regions, u16, u16) -> bool;

#[test]
fn an_overlay_swallows_the_bars_and_the_gutter_under_it() {
    // The menu is drawn over the regions, so a press it does not answer must not
    // fall through to one: a step button under the box would arm a repeat that
    // scrolls a region the reader cannot see, and a grab is worse, since the drag
    // that follows ignores the column by design.
    //
    // The cells are found rather than guessed. A cell chosen by hand is usually
    // one the bare pane answers `None` for anyway, and then every assertion below
    // passes whatever the guard does: a narrow pane is what puts the box over the
    // bar at all.
    let mut pane = Pane::open("menu-swallows");
    pane.with(|app, frame, highlighter, history| {
        let narrow = Rect::new(0, 0, 40, 40);
        let (_, bare) = paint(app, frame, highlighter, history, narrow);
        apply(app, frame, narrow, Action::ToggleMenu);
        let (_, laid) = paint(app, frame, highlighter, history, narrow);
        let menu = laid.menu().expect("a menu region");

        let answers: [(&str, Answers); 4] = [
            ("a step button", |r, x, y| r.step_at(x, y).is_some()),
            ("a bar to grab", |r, x, y| r.grab_at(x, y).is_some()),
            ("a note gutter", |r, x, y| r.gutter_at(x, y).is_some()),
            ("a note's left side", |r, x, y| r.note_edge_at(x, y).is_some()),
        ];
        let mut swallowed = 0usize;
        for (what, answered) in answers {
            let under = (menu.top..menu.top + menu.height)
                .flat_map(|y| (menu.left..menu.left + menu.width).map(move |x| (x, y)))
                .filter(|&(x, y)| answered(bare, x, y))
                .collect::<Vec<_>>();
            for (x, y) in &under {
                assert!(
                    !answered(laid, *x, *y),
                    "({x}, {y}) is {what} under the box, and the pane still \n                     answers for it"
                );
            }
            swallowed += under.len();
        }
        // Non-vacuity: a box covering none of the four would pass every assertion
        // above without the guard doing anything at all.
        assert!(
            swallowed > 0,
            "the box covers no cell the bare pane answers for, so this gate is \n             about a pane where the guard cannot fire"
        );
    });
}

#[test]
fn tab_steps() {
    // Tab and Shift-Tab step the tabs and wrap at both ends, and each tab draws
    // only its own rows.
    let mut pane = Pane::open("menu-tabs");
    pane.with(|app, frame, highlighter, history| {
        apply(app, frame, area(), Action::ToggleMenu);
        let mut seen = Vec::with_capacity(TABS.len() + 1);
        for _ in 0..=TABS.len() {
            let (buf, laid) = paint(app, frame, highlighter, history, area());
            seen.push(drawn(&buf, &laid).0);
            apply(app, frame, area(), Action::MenuTab(1));
        }
        assert_eq!(
            seen[0],
            seen[TABS.len()],
            "Tab past the last tab is not the first"
        );
        assert!(
            seen[0].contains(Setting::Follow.label()) && !seen[0].contains(Setting::Rail.label()),
            "the first tab does not draw only its own rows:\n{}",
            seen[0]
        );
        assert!(
            seen[1].contains(Setting::Rail.label()) && !seen[1].contains(Setting::Follow.label()),
            "Tab did not move to the second tab:\n{}",
            seen[1]
        );
        apply(app, frame, area(), Action::MenuTabTo(0));
        apply(app, frame, area(), Action::MenuTab(-1));
        let (buf, laid) = paint(app, frame, highlighter, history, area());
        assert!(
            drawn(&buf, &laid).0.contains(RESET),
            "Shift-Tab on the first tab is not the last"
        );
    });
}

#[test]
fn reset_to_defaults_puts_every_row_back_including_remembering() {
    // The one row that throws something away. It puts remembering back too, or a
    // reset with it still on would write the shipped pane over the reader's file
    // without being asked a second time.
    let mut pane = Pane::open("menu-reset");
    pane.with(|app, frame, _highlighter, _history| {
        let shipped = app.settings();
        for setting in SETTINGS {
            apply(app, frame, area(), setting.action());
        }
        assert_ne!(
            app.settings(),
            shipped,
            "nothing moved, so the reset below has nothing to undo"
        );
        apply(app, frame, area(), Action::MenuReset);
        assert_eq!(
            app.settings(),
            shipped,
            "the reset did not put the pane back where it shipped"
        );
    });
}

#[test]
fn press_off_rows() {
    // A press inside the box that is on no row moves nothing. With the file
    // written on every change, a press that flipped nothing would still write the
    // reader's file, clobbering a hand edit with a click that showed no sign of
    // happening.
    let mut pane = Pane::open("menu-furniture");
    pane.with(|app, frame, highlighter, history| {
        apply(app, frame, area(), Action::ToggleMenu);
        let (_, laid) = paint(app, frame, highlighter, history, area());
        let menu = laid.menu().expect("a menu region");
        let rows = u16::try_from(TABS[0].1.len()).expect("a short tab");

        let before = app.settings();
        let mut pressed = 0;
        for screen in menu.top + 1..menu.top + menu.height - 1 {
            if (menu.first..menu.first + rows).contains(&screen) {
                continue;
            }
            match menu_route(&click(menu.left + 6, screen), Some(menu)) {
                MenuRoute::Row(offset) => {
                    apply(app, frame, area(), Action::MenuRow(offset));
                    pressed += 1;
                }
                MenuRoute::Inert | MenuRoute::Tab(_) | MenuRoute::TabTo(_) => {}
                route => panic!("a press on row {screen} inside the box is {route:?}"),
            }
            apply(app, frame, area(), Action::MenuTabTo(0));
            assert_eq!(
                app.settings(),
                before,
                "a press on row {screen}, which is no setting's, moved a setting"
            );
        }
        assert!(
            pressed > 0,
            "no empty slot reported a row, so the loop above never pressed one"
        );

        // Non-vacuity: the same press on a row does move one.
        apply(app, frame, area(), Action::MenuRow(1));
        assert_ne!(
            app.settings(),
            before,
            "no press in this box moves anything, so the assertions above prove \
             nothing"
        );
    });
}

#[test]
fn every_label_is_one_column_per_byte() {
    // `render::MENU_LABEL` sizes the label field with `str::len`, which is bytes,
    // because `width_of` is not const. That is only the same number while every
    // label is ASCII, and this is what says so.
    for setting in SETTINGS {
        assert!(
            setting.label().is_ascii(),
            "{:?} is not ASCII, so the label field is sized in bytes and drawn in \
             columns",
            setting.label()
        );
    }
}

/// The reset is an act rather than a state, and the menu's one motion is a
/// flipped cell.
#[test]
fn the_reset_spells_no_state_and_no_receipt_runs_over_it() {
    // Spec §11.1 draws the reset "as the act it is and with no state cell", and
    // the receipt is planned from the row the caret is on. Asked for on this row it
    // answers with three blank cells at the right margin, which is a flash over
    // nothing on the one press that changes every other row.
    let mut pane = Pane::open("menu-reset-cell");
    pane.with(|app, frame, highlighter, history| {
        apply(app, frame, area(), Action::ToggleMenu);
        assert!(
            menu_cell(area(), &chrome(app), FILES).is_some(),
            "the menu opens on a toggle, and that row's receipt has no cell to run \
             over, so the assertion below is about the wrong thing"
        );

        apply(app, frame, area(), Action::MenuTabTo(TABS.len() - 1));
        apply(app, frame, area(), Action::MenuMove(2));
        let (buf, laid) = paint(app, frame, highlighter, history, area());
        let (text, _) = drawn(&buf, &laid);
        let row = text
            .lines()
            .find(|line| line.contains(RESET))
            .expect("the menu draws no reset row");
        assert_eq!(
            row.trim_matches(['│', ' ', CARET]),
            RESET,
            "the reset row spells something beside its own label: {row:?}"
        );
        assert!(
            menu_cell(area(), &chrome(app), FILES).is_none(),
            "a receipt is planned over a row that draws no state"
        );
    });
}

#[test]
fn refresh_over_overlays() {
    // `Ctrl-L` redraws under any overlay and closes none, and walks nothing.
    let mut pane = Pane::open("menu-refresh");
    pane.with(|app, frame, _, _| {
        app.set_listable(true);
        for (open, shown, _) in OVERLAYS {
            apply(app, frame, area(), open);
            assert!(shown(app), "{open:?} opened nothing");
            let walks = frame.stats().walks;
            apply(app, frame, area(), Action::Refresh);
            assert!(shown(app), "Ctrl-L closed what {open:?} opened");
            assert_eq!(frame.stats().walks, walks, "Ctrl-L walked");
            apply(app, frame, area(), Action::Escape);
        }
    });
}

/// The menu as a reader first sees it, for `docs/CONFIG.md`.
#[test]
fn menu_frame() {
    insta::assert_snapshot!(menu());
}

fn menu() -> String {
    let mut pane = Pane::open("menu-frame");
    pane.with(|app, frame, highlighter, history| {
        apply(app, frame, area(), Action::ToggleMenu);
        let (buf, _) = paint_on(app, frame, highlighter, history, area(), Glyphs::default());
        text_of(&buf, area())
    })
}

#[test]
fn collapsed_arrows_hold() {
    // On a pane too narrow for the whole strip, the arrows stay in the same
    // cells on every tab, so a second click lands where the first did.
    let mut pane = Pane::open("menu-collapsed-arrows");
    pane.with(|app, frame, highlighter, history| {
        let narrow = Rect::new(0, 0, 40, TALL);
        apply(app, frame, narrow, Action::ToggleMenu);
        let mut steps = Vec::with_capacity(TABS.len());
        for tab in 0..TABS.len() {
            apply(app, frame, narrow, Action::MenuTabTo(tab));
            let (_, laid) = paint(app, frame, highlighter, history, narrow);
            steps.push(laid.menu().expect("a menu region").strip.steps);
        }
        assert!(
            steps[0].is_some(),
            "the strip is whole at forty columns, so this is about nothing"
        );
        assert!(
            steps.iter().all(|at| *at == steps[0]),
            "the arrows move between tabs: {steps:?}"
        );
    });
}

#[test]
fn row_labels() {
    let labels: Vec<&str> = TABS
        .iter()
        .flat_map(|(_, rows)| rows.iter().map(|row| row.label()))
        .collect();
    for noun in ["Notes", "Update check"] {
        assert!(labels.contains(&noun), "no row reads {noun:?}: {labels:?}");
    }
    for verb in ["Show notes", "Check for updates"] {
        assert!(!labels.contains(&verb), "a row still reads {verb:?}");
    }
}

/// The receipt runs over the whole word the row draws, not the value column.
#[test]
fn receipt_cell() {
    let mut pane = Pane::open("menu-receipt-cell");
    pane.app = App::configured_in(&vigia::Config::default(), |_| None);
    pane.app.detected_glyphs(Glyphs::Block);
    pane.with(|app, frame, highlighter, history| {
        apply(app, frame, area(), Action::ToggleMenu);
        apply(app, frame, area(), Action::MenuTabTo(1));
        for _ in 0..4 {
            apply(app, frame, area(), Action::MenuMove(1));
        }
        let (buf, _) = paint(app, frame, highlighter, history, area());
        let cell = menu_cell(area(), &chrome(app), FILES).expect("the Glyphs row has a value");
        assert_eq!(
            text_of(&buf, cell).trim(),
            "auto (block)",
            "the receipt cell is not the word the row drew"
        );
    });
}

#[test]
fn glyph_row() {
    let mut pane = Pane::open("menu-glyphs");
    pane.app = App::configured_in(&vigia::Config::default(), |_| None);
    pane.app.detected_glyphs(Glyphs::Block);
    pane.with(|app, frame, highlighter, history| {
        apply(app, frame, area(), Action::ToggleMenu);
        apply(app, frame, area(), Action::MenuTabTo(1));
        let look = |app: &mut App, frame: &mut Frame<'_>, highlighter: &mut Highlighter| {
            let (buf, laid) = paint(app, frame, highlighter, history, area());
            drawn(&buf, &laid).0
        };
        let text = look(app, frame, highlighter);
        let order = [
            "Left rail",
            "File icons",
            "Path links",
            "Wrap lines",
            "Glyphs",
        ]
        .map(|label| {
            text.find(label)
                .unwrap_or_else(|| panic!("no {label}:\n{text}"))
        });
        assert!(order.is_sorted(), "the Look tab is out of order:\n{text}");
        let row = |text: &str| {
            text.lines()
                .find(|l| l.contains("Glyphs"))
                .unwrap_or_default()
                .to_owned()
        };
        assert!(
            row(&text).contains("auto (block)"),
            "auto does not name what it picked:\n{text}"
        );
        assert_eq!(app.glyphs(), Glyphs::Block);

        for _ in 0..4 {
            apply(app, frame, area(), Action::MenuMove(1));
        }
        apply(app, frame, area(), Action::MenuFlip);
        assert_eq!(
            app.glyphs(),
            Glyphs::Braille,
            "the row did not change the pane's glyphs"
        );
        let text = look(app, frame, highlighter);
        assert_eq!(state_of(&text, "Glyphs"), "braille", "{text}");
        assert_eq!(
            app.config().glyphs,
            1,
            "the choice is not what the file is told"
        );
    });
}

#[test]
fn glyph_row_held() {
    let mut pane = Pane::open("menu-glyphs-held");
    let env = |key: &str| (key == vigia::GLYPHS_VAR).then(|| "octant".to_owned());
    pane.app = App::configured_in(&vigia::Config::default(), env);
    pane.with(|app, frame, _, _| {
        apply(app, frame, area(), Action::ToggleMenu);
        apply(app, frame, area(), Action::MenuTabTo(1));
        for _ in 0..4 {
            apply(app, frame, area(), Action::MenuMove(1));
        }
        apply(app, frame, area(), Action::MenuFlip);
        assert_eq!(
            app.glyphs(),
            Glyphs::Octant,
            "VIGIA_GLYPHS did not hold the row"
        );
    });
}

#[test]
fn protocol_auto_row() {
    use ratatui_image::picker::ProtocolType;
    use vigia::pictures::Picked;
    let mut pane = Pane::open("menu-protocol-auto");
    pane.with(|app, frame, highlighter, history| {
        let row_at =
            |app: &mut App, frame: &mut Frame<'_>, highlighter: &mut Highlighter, at: Rect| {
                let (buf, laid) = paint(app, frame, highlighter, history, at);
                let text = drawn(&buf, &laid).0;
                let row = text
                    .lines()
                    .find(|line| line.contains("Protocol"))
                    .unwrap_or_default()
                    .to_owned();
                (row, text)
            };
        apply(app, frame, area(), Action::ToggleMenu);
        apply(app, frame, area(), Action::MenuTabTo(2));
        let (row, text) = row_at(app, frame, highlighter, area());
        assert!(
            row.trim_end_matches(['│', ' ']).ends_with(" auto"),
            "before the terminal answers the row is bare auto:\n{text}"
        );

        // The answer arrives, and the next paint names it.
        app.detected_protocol(Picked::Drawn(ProtocolType::Kitty));
        let (row, text) = row_at(app, frame, highlighter, area());
        assert!(
            row.contains("auto (kitty)"),
            "the answer did not redraw the row:\n{text}"
        );

        app.detected_protocol(Picked::Nothing);
        let (row, text) = row_at(app, frame, highlighter, area());
        assert!(row.contains("auto (none)"), "{text}");
        assert!(
            text.contains("Nothing this terminal can draw."),
            "auto (none) does not say why:\n{text}"
        );

        // The widest value fits whole at the menu's narrowest width.
        app.detected_protocol(Picked::Drawn(ProtocolType::Halfblocks));
        let narrow = Rect::new(0, 0, 40, TALL);
        let (row, text) = row_at(app, frame, highlighter, narrow);
        assert!(
            row.contains("auto (halfblocks)"),
            "cut at forty columns:\n{text}"
        );
    });
}

#[test]
fn protocol_auto_words() {
    use ratatui_image::picker::ProtocolType;
    use vigia::pictures::Picked;
    let word = |truecolour, protocol| Picked::of(truecolour, protocol).auto_word();
    assert_eq!(word(false, ProtocolType::Sixel), "auto (sixel)");
    assert_eq!(word(true, ProtocolType::Halfblocks), "auto (halfblocks)");
    assert_eq!(
        word(false, ProtocolType::Halfblocks),
        "auto (none)",
        "half-blocks below truecolour draw nothing"
    );
}

/// The App tab's cleanup row sits above the reset, says how many lines would go,
/// and is an act: the arrows reach it and change nothing.
#[test]
fn cleanup_row() {
    let app_tab = TABS.len() - 1;
    assert_eq!(
        vigia::menu::rows(app_tab),
        [
            vigia::menu::Row::Updates,
            vigia::menu::Row::Cleanup,
            vigia::menu::Row::Reset
        ]
    );
    let mut pane = Pane::open("menu-cleanup");
    pane.with(|app, frame, highlighter, history| {
        apply(app, frame, area(), Action::ToggleMenu);
        apply(app, frame, area(), Action::MenuTabTo(app_tab));
        apply(app, frame, area(), Action::MenuMove(1));
        assert_eq!(app.menu_row(), Some(vigia::menu::Row::Cleanup));
        let refused = vigia::config::unused_in("wrap = on\nwrap = off\n")
            .expect_err("a repeated key parses")
            .to_string();
        // The last state is the file parsing again after it did not.
        for (state, word, says) in [
            (
                Ok(3),
                "3 lines",
                "Remove lines this version does not use: newer keys and typos.",
            ),
            (
                Ok(1),
                "1 line",
                "Remove lines this version does not use: newer keys and typos.",
            ),
            (Ok(0), "none", "Nothing to remove: every line is in use."),
            (
                Err(refused.clone()),
                "Clean up config",
                "line 2: wrap was already set",
            ),
            (
                Ok(2),
                "2 lines",
                "Remove lines this version does not use: newer keys and typos.",
            ),
        ] {
            app.set_unused(state.clone());
            let (buf, laid) = paint(app, frame, highlighter, history, area());
            let (text, _) = drawn(&buf, &laid);
            let row = text
                .lines()
                .find(|line| line.contains("Clean up config"))
                .expect("the menu draws no cleanup row");
            assert!(
                row.trim_end_matches(['│', ' ']).ends_with(word),
                "{state:?} did not draw {word:?}: {row:?}"
            );
            // The slot wraps a description onto two rows.
            let flat = text
                .replace('│', " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            assert!(flat.contains(says), "{state:?} did not say {says:?}");
        }
        // A file that does not parse holds the row: its label dims and a press does nothing.
        let label_ink = |app: &mut App, frame: &mut Frame<'_>, highlighter: &mut Highlighter| {
            let (buf, _) = paint(app, frame, highlighter, history, area());
            let at = buf.area();
            (at.y..at.y + at.height)
                .flat_map(|y| (at.x..at.x + at.width).map(move |x| (x, y)))
                .find(|&(x, y)| {
                    (0..15).all(|i| {
                        x + i < at.x + at.width
                            && buf[(x + i, y)].symbol()
                                == &"Clean up config"[i as usize..=i as usize]
                    })
                })
                .map(|cell| buf[cell].fg)
                .expect("the menu draws no cleanup label")
        };
        app.set_unused(Ok(2));
        let live = label_ink(app, frame, highlighter);
        app.set_unused(Err(refused));
        assert_ne!(
            label_ink(app, frame, highlighter),
            live,
            "a refused row is not dim"
        );
        apply(app, frame, area(), Action::MenuFlip);
        assert!(
            !app.take_cleanup(),
            "a press on a refused row asked for a cleanup"
        );
        app.set_unused(Ok(3));
        let before = app.settings();
        apply(app, frame, area(), Action::MenuChange(1));
        apply(app, frame, area(), Action::MenuChange(-1));
        assert_eq!(
            app.settings(),
            before,
            "an arrow changed something on the cleanup row"
        );
        assert_eq!(app.menu_row(), Some(vigia::menu::Row::Cleanup));
        assert!(!app.take_cleanup(), "an arrow asked for a cleanup");
        // A click below the rows lands on no row and leaves the caret where it is.
        apply(app, frame, area(), Action::MenuRow(u16::MAX));
        assert!(!app.take_cleanup(), "a click on no row asked for a cleanup");
        apply(app, frame, area(), Action::MenuFlip);
        assert!(
            app.take_cleanup(),
            "Space on the row did not ask for a cleanup"
        );
        assert!(!app.take_cleanup(), "one press asked for two cleanups");
    });
}

/// A setup whose four lines read `works`, in order.
fn setup(works: [bool; 4]) -> Setup {
    let mut setup = Setup::default();
    [setup.reads, setup.reaches, setup.mentions, setup.follows] = works;
    setup
}

/// Answer a read of the setup.
fn answer(app: &mut App, setup: Setup, fixed: Option<Fixed>) {
    let asked = app.ask_claude();
    app.set_claude(asked, setup, fixed);
}

/// The box's text with its frame and wrapping taken out.
fn flat(text: &str) -> String {
    text.replace('│', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The menu open on the Notes tab with the caret on the `Claude Code` row.
fn on_claude(app: &mut App, frame: &mut Frame<'_>) {
    let tab = TABS
        .iter()
        .position(|(name, _)| *name == "Notes")
        .expect("a Notes tab");
    apply(app, frame, area(), Action::ToggleMenu);
    apply(app, frame, area(), Action::MenuTabTo(tab));
    let at = TABS[tab].1.iter().position(|row| *row == Row::Claude);
    let down = isize::try_from(at.expect("a Claude Code row")).expect("a row");
    apply(app, frame, area(), Action::MenuMove(down));
    assert_eq!(app.menu_row(), Some(Row::Claude));
}

/// The four lines, restated so a changed word is noticed.
const CLAUDE_LINES: [&str; 4] = [
    "The agent can read your notes",
    "A note reaches a running session",
    "Open notes are mentioned at each prompt",
    "Notes follow the agent to its worktree",
];

/// The colour the last letter of the row carrying `label` is drawn in.
fn word_ink(buf: &Buffer, label: &str) -> ratatui::style::Color {
    let at = *buf.area();
    let y = (at.y..at.y + at.height)
        .find(|&y| text_of(buf, Rect::new(at.x, y, at.width, 1)).contains(label))
        .unwrap_or_else(|| panic!("no row for {label:?}"));
    (at.x..at.x + at.width)
        .rev()
        .map(|x| &buf[(x, y)])
        .find(|cell| cell.symbol().chars().all(|c| c.is_ascii_alphanumeric()))
        .expect("a word")
        .fg
}

/// The `Claude Code` row with nothing missing.
#[test]
fn claude_frame() {
    insta::assert_snapshot!(claude_ready());
}

fn claude_ready() -> String {
    let mut pane = Pane::open("menu-claude-frame");
    pane.with(|app, frame, highlighter, history| {
        on_claude(app, frame);
        answer(app, setup([true; 4]), None);
        let (buf, _) = paint_on(app, frame, highlighter, history, area(), Glyphs::default());
        text_of(&buf, area())
    })
}

#[test]
fn claude_states() {
    let mut pane = Pane::open("menu-claude-states");
    pane.with(|app, frame, highlighter, history| {
        on_claude(app, frame);
        let (buf, laid) = paint(app, frame, highlighter, history, area());
        let (text, _) = drawn(&buf, &laid);
        assert_eq!(
            state_of(&text, "Claude Code"),
            "Code",
            "a value before the first read"
        );
        assert!(
            !text.contains(CLAUDE_LINES[0]),
            "lines before the first read:\n{text}"
        );

        let theme = Theme::default();
        let (good, bad) = (theme.added.fg.unwrap(), theme.removed.fg.unwrap());
        let mut off = setup([true, false, false, false]);
        off.hooks_off = true;
        for (setup, word, ink) in [
            (setup([true; 4]), "ready", good),
            (setup([false, true, true, true]), "1 to fix", bad),
            (setup([false, true, false, false]), "3 to fix", bad),
            (setup([false; 4]), "not set up", bad),
            (off, "hooks off", bad),
        ] {
            answer(app, setup.clone(), None);
            let (buf, laid) = paint(app, frame, highlighter, history, area());
            let (text, _) = drawn(&buf, &laid);
            let row = text
                .lines()
                .find(|line| line.contains("Claude Code"))
                .expect("the row");
            assert!(
                row.trim_end_matches(['│', ' ']).ends_with(word),
                "{row:?} is not {word:?}"
            );
            assert_eq!(word_ink(&buf, "Claude Code"), ink, "{word}");
            let works = [setup.reads, setup.reaches, setup.mentions, setup.follows];
            for (line, works) in CLAUDE_LINES.into_iter().zip(works) {
                assert_eq!(
                    state_of(&text, line),
                    if works { "yes" } else { "no" },
                    "{line}:\n{text}"
                );
                assert_eq!(
                    word_ink(&buf, line),
                    if works { good } else { bad },
                    "{line}"
                );
            }
        }
    });
}

#[test]
fn claude_lines_own_tab() {
    let mut pane = Pane::open("menu-claude-tab");
    pane.with(|app, frame, highlighter, history| {
        apply(app, frame, area(), Action::ToggleMenu);
        answer(app, setup([false; 4]), None);
        let tabs = every_tab(app, frame, highlighter, history, area());
        for (text, (name, _)) in tabs.iter().zip(TABS) {
            for line in CLAUDE_LINES {
                assert_eq!(text.contains(line), name == "Notes", "{name}:\n{text}");
            }
        }
    });
}

#[test]
fn claude_says() {
    let mut pane = Pane::open("menu-claude-says");
    pane.with(|app, frame, highlighter, history| {
        on_claude(app, frame);
        let fixed = |server, hooks: &[Hook], refused: &[&str]| Fixed {
            server,
            hooks: hooks.to_vec(),
            refused: refused.iter().map(|why| (*why).to_owned()).collect(),
        };
        let mut off = setup([true, false, false, false]);
        off.hooks_off = true;
        let mut bare = setup([false; 4]);
        bare.hooks_off = true;
        let mut broken = setup([true; 4]);
        broken.trouble = Some("settings.json does not parse".to_owned());
        for (setup, fixed, says) in [
            (setup([true; 4]), None, "Your notes reach the agent."),
            (
                setup([false; 4]),
                None,
                "Space fixes it. Adds what is missing to Claude Code's settings.",
            ),
            (
                off.clone(),
                None,
                "Hooks are turned off in Claude Code's settings.",
            ),
            (
                bare,
                None,
                "Hooks are turned off in Claude Code's settings. Space adds the server.",
            ),
            (
                off,
                Some(fixed(true, &[], &[])),
                "Fixed. Agents you start from now on have it.",
            ),
            (broken, None, "settings.json does not parse"),
            (
                setup([true; 4]),
                Some(fixed(false, &[Hook::Start], &[])),
                "Fixed.",
            ),
            (
                setup([true; 4]),
                Some(fixed(true, &[], &[])),
                "Fixed. Agents you start from now on have it.",
            ),
            (
                setup([false, true, true, true]),
                Some(fixed(false, &[Hook::Prompt], &["claude is not installed"])),
                "claude is not installed",
            ),
        ] {
            answer(app, setup, fixed);
            let (buf, laid) = paint(app, frame, highlighter, history, area());
            let said = flat(&drawn(&buf, &laid).0);
            assert!(said.contains(says), "{says:?} is not in {said:?}");
            assert_eq!(
                said.contains("from now on"),
                says.contains("from now on"),
                "{said:?}"
            );
        }

        // What a press came to goes when the menu opens again.
        answer(app, setup([true; 4]), Some(fixed(true, &[], &[])));
        apply(app, frame, area(), Action::ToggleMenu);
        on_claude(app, frame);
        let (buf, laid) = paint(app, frame, highlighter, history, area());
        let said = flat(&drawn(&buf, &laid).0);
        assert!(said.contains("Your notes reach the agent."), "{said:?}");
    });
}

#[test]
fn claude_press() {
    let mut pane = Pane::open("menu-claude-press");
    pane.with(|app, frame, highlighter, history| {
        on_claude(app, frame);
        apply(app, frame, area(), Action::MenuFlip);
        assert!(!app.take_claude(), "a press before the first read asked");
        answer(app, setup([true; 4]), None);
        apply(app, frame, area(), Action::MenuFlip);
        assert!(!app.take_claude(), "a press with nothing missing asked");

        answer(app, setup([false, true, true, true]), None);
        apply(app, frame, area(), Action::MenuChange(1));
        assert!(!app.take_claude(), "an arrow asked");
        apply(app, frame, area(), Action::MenuFlip);
        assert!(app.take_claude(), "Space did not ask");
        apply(app, frame, area(), Action::MenuFlip);
        assert!(
            !app.take_claude(),
            "a second press asked while the first runs"
        );

        // A click on the row, on a line that reads `no`, and on one that works.
        for (label, asks) in [
            ("Claude Code", true),
            (CLAUDE_LINES[0], true),
            (CLAUDE_LINES[1], false),
        ] {
            answer(app, setup([false, true, true, true]), None);
            apply(app, frame, area(), Action::MenuMove(-9));
            let (buf, laid) = paint(app, frame, highlighter, history, area());
            let (text, at) = drawn(&buf, &laid);
            let y = text.lines().position(|line| line.contains(label));
            let y = at.y + u16::try_from(y.expect("the line")).expect("a row");
            let MenuRoute::Row(offset) = menu_route(&click(at.x + 8, y), laid.menu()) else {
                panic!("{label:?} is not a row to the pointer");
            };
            apply(app, frame, area(), Action::MenuRow(offset));
            assert_eq!(app.take_claude(), asks, "a click on {label:?}");
            let on_row = app.menu_row() == Some(Row::Claude);
            assert_eq!(on_row, asks, "where a click on {label:?} left the caret");
        }

        // The caret stops on rows only.
        apply(app, frame, area(), Action::MenuMove(9));
        assert_eq!(app.menu_row(), Some(Row::Claude));
    });
}

#[test]
fn claude_stale() {
    let mut pane = Pane::open("menu-claude-stale");
    pane.with(|app, frame, highlighter, history| {
        on_claude(app, frame);
        answer(app, setup([false; 4]), None);
        let mut says = |app: &mut App, frame: &mut Frame<'_>| {
            let (buf, laid) = paint(app, frame, highlighter, history, area());
            flat(&drawn(&buf, &laid).0)
        };
        let opened = app.ask_claude();
        apply(app, frame, area(), Action::MenuFlip);
        assert!(app.take_claude() && app.fixing_claude());
        // The value says so too: a short pane draws no description.
        let said = says(app, frame);
        assert!(said.contains("Claude Code adding"), "{said:?}");
        let pressed = app.ask_claude();
        // The read from opening ends after the press.
        app.set_claude(opened, setup([false; 4]), None);
        assert!(app.fixing_claude(), "an older read ended the press");
        let said = says(app, frame);
        assert!(said.contains("Adding what is missing."), "{said:?}");
        app.set_claude(pressed, setup([true; 4]), Some(Fixed::default()));
        assert!(!app.fixing_claude());
        let said = says(app, frame);
        assert!(said.contains("Claude Code ready"), "{said:?}");
    });
}

#[test]
fn claude_refusal_said() {
    // For the footer: a short pane draws no description.
    let mut pane = Pane::open("menu-claude-refusal");
    pane.with(|app, frame, _, _| {
        on_claude(app, frame);
        let mut fixed = Fixed::default();
        fixed.refused.push("claude is not on PATH".to_owned());
        let asked = app.ask_claude();
        let said = app.set_claude(asked, setup([false; 4]), Some(fixed.clone()));
        assert_eq!(said.as_deref(), Some("claude is not on PATH"));
        let said = app.set_claude(asked + 1, setup([false; 4]), Some(fixed));
        assert_eq!(said, None, "a read nobody waits for was said");
        let said = app.set_claude(asked, setup([true; 4]), Some(Fixed::default()));
        assert_eq!(said, None, "a press that worked was said to fail");
    });
}

#[test]
fn claude_next_menu() {
    // After the footer's `m to fix`, one `m` opens the menu on the row.
    let mut pane = Pane::open("menu-claude-next");
    pane.with(|app, frame, _, _| {
        app.point_at_claude(true);
        apply(app, frame, area(), Action::ToggleMenu);
        assert_eq!(app.menu_row(), Some(Row::Claude));
        apply(app, frame, area(), Action::ToggleMenu);
        apply(app, frame, area(), Action::ToggleMenu);
        assert_eq!(app.menu_row(), Some(TABS[0].1[0]), "the second `m` too");
        apply(app, frame, area(), Action::ToggleMenu);
        app.point_at_claude(true);
        app.point_at_claude(false);
        apply(app, frame, area(), Action::ToggleMenu);
        assert_eq!(app.menu_row(), Some(TABS[0].1[0]), "a later note arrived");
        // Said with the menu open, closing it does not use the advice up.
        app.point_at_claude(true);
        apply(app, frame, area(), Action::ToggleMenu);
        apply(app, frame, area(), Action::ToggleMenu);
        assert_eq!(app.menu_row(), Some(Row::Claude));
    });
}

#[test]
fn claude_room() {
    // As the pane gets shorter the description goes, then the blank rows, then
    // the four lines together, and only then do the rows scroll.
    let mut pane = Pane::open("menu-claude-room");
    pane.with(|app, frame, highlighter, history| {
        on_claude(app, frame);
        answer(app, setup([false; 4]), None);
        let rows = TABS
            .iter()
            .find(|(name, _)| *name == "Notes")
            .expect("Notes")
            .1;
        let mut seen = Vec::new();
        for height in (4..=TALL).rev() {
            let at = Rect::new(0, 0, WIDE, height);
            let (buf, laid) = paint(app, frame, highlighter, history, at);
            if laid.menu().is_none() {
                continue;
            }
            let (text, _) = drawn(&buf, &laid);
            let drawn = CLAUDE_LINES
                .iter()
                .filter(|line| text.contains(**line))
                .count();
            assert!(
                drawn == 0 || drawn == 4,
                "{drawn} of the lines at {height}:\n{text}"
            );
            // The strip above the rows says `Notes` too.
            let under = text.lines().skip(2).collect::<String>();
            let blank = |line: &str| line.trim_matches(['│', ' ']).is_empty();
            assert!(
                drawn == 4 || !text.lines().nth(2).is_some_and(blank),
                "the blank rows outlived the lines at {height}:\n{text}"
            );
            let stage = (
                flat(&text).contains("Space fixes it."),
                drawn == 4,
                rows.iter().all(|row| under.contains(row.label())),
            );
            if seen.last() != Some(&stage) {
                seen.push(stage);
            }
        }
        assert_eq!(
            seen,
            [
                (true, true, true),
                (false, true, true),
                (false, false, true),
                (false, false, false)
            ]
        );

        // Narrower, a line is cut and keeps its word.
        let (mut cut, mut whole) = (0, 0);
        for width in 24..=WIDE {
            let at = Rect::new(0, 0, width, TALL);
            let (buf, laid) = paint(app, frame, highlighter, history, at);
            if laid.menu().is_none() {
                continue;
            }
            let (text, _) = drawn(&buf, &laid);
            for line in CLAUDE_LINES {
                let row = text
                    .lines()
                    .find(|row| row.contains(&line[..12]))
                    .expect("the line");
                let row = row.trim_end_matches(['│', ' ']);
                assert!(row.ends_with(" no"), "at {width}: {row:?}");
                if row.contains(line) {
                    whole += 1;
                } else {
                    assert!(row.contains('…'), "cut without a mark at {width}: {row:?}");
                    cut += 1;
                }
            }
        }
        assert!(cut > 0 && whole > 0, "cut {cut}, whole {whole}");
    });
}

type Opened = (Action, fn(&App) -> bool, Option<Action>);

const OVERLAYS: [Opened; 5] = [
    (Action::ToggleMenu, App::menu_open, Some(Action::CloseMenu)),
    (
        Action::ToggleSheet,
        |app| app.sheet_page().is_some(),
        Some(Action::CloseSheet),
    ),
    (
        Action::TogglePositions,
        App::positions_open,
        Some(Action::ClosePositions),
    ),
    (
        Action::ToggleWorktrees,
        App::worktrees_open,
        Some(Action::CloseWorktrees),
    ),
    (Action::ToggleNotesList, App::notes_list_open, None),
];

#[test]
fn own_close() {
    let mut pane = Pane::open("menu-close-own");
    pane.with(|app, frame, _, _| {
        app.set_listable(true);
        for (open, up, own) in OVERLAYS {
            apply(app, frame, area(), open);
            assert!(up(app), "{open:?} opened nothing");
            for close in OVERLAYS.into_iter().filter_map(|(_, _, close)| close) {
                if Some(close) != own {
                    apply(app, frame, area(), close);
                    assert!(up(app), "{close:?} closed what {open:?} opened");
                }
            }
            apply(app, frame, area(), Action::Escape);
            assert!(!up(app), "Esc left what {open:?} opened");
        }
    });
}

#[test]
fn unlisted_overlays() {
    let mut pane = Pane::open("menu-unlisted");
    pane.with(|app, frame, _, _| {
        for (open, up, _) in OVERLAYS {
            app.set_listable(true);
            apply(app, frame, area(), open);
            app.set_listable(false);
            assert_eq!(
                up(app),
                open != Action::ToggleWorktrees,
                "{open:?}: only the worktree menu closes"
            );
            apply(app, frame, area(), Action::Escape);
        }
    });
}

#[test]
fn found_over_overlay() {
    let mut pane = Pane::open("menu-found-late");
    pane.with(|app, frame, _, _| {
        app.set_listable(true);
        for (open, up, _) in OVERLAYS {
            apply(app, frame, area(), open);
            app.worktrees_found();
            assert!(up(app), "the found menu closed what {open:?} opened");
            apply(app, frame, area(), Action::Escape);
        }
    });
}

#[test]
fn previous_over_overlay() {
    let mut pane = Pane::open("menu-previous-list");
    pane.with(|app, frame, _, _| {
        app.set_listable(true);
        app.set_previous(Some("a".into()));
        for (open, up, _) in OVERLAYS {
            if matches!(open, Action::ToggleMenu | Action::ToggleSheet) {
                continue;
            }
            apply(app, frame, area(), open);
            apply(app, frame, area(), Action::WorktreesPrevious);
            assert!(app.take_switch().is_some(), "`-` did nothing over {open:?}");
            assert_eq!(
                up(app),
                open != Action::ToggleWorktrees,
                "{open:?}: only the worktree menu closes"
            );
            apply(app, frame, area(), Action::Escape);
        }
    });
}

#[test]
fn pointed_box() {
    type Boxed = fn(&Regions) -> Option<Sheet>;
    let boxes: [(Action, Boxed); 5] = [
        (Action::ToggleMenu, |laid| laid.menu()),
        (Action::ToggleSheet, |laid| laid.sheet()),
        (Action::TogglePositions, |laid| laid.positions()),
        (Action::ToggleWorktrees, |laid| laid.worktrees()),
        (Action::ToggleNotesList, |laid| {
            laid.notes().map(|notes| notes.list)
        }),
    ];
    let mut pane = Pane::open("menu-pointed-box");
    pane.with(|app, frame, highlighter, history| {
        app.set_listable(true);
        for at in [(80, 24), (100, 40), (44, 30)].map(|(w, h)| Rect::new(0, 0, w, h)) {
            for (open, boxed) in boxes {
                let (bare, _) = paint(app, frame, highlighter, history, at);
                apply(app, frame, at, open);
                let (buf, laid) = paint(app, frame, highlighter, history, at);
                let over = boxed(&laid).unwrap_or_else(|| panic!("{open:?} at {at}: no box"));
                // Under the header, whose token changes too, and over the footer.
                let changed = (1..at.height - 2)
                    .flat_map(|y| (0..at.width).map(move |x| (x, y)))
                    .filter(|&cell| buf[cell].symbol() != bare[cell].symbol())
                    .map(|(x, y)| Rect::new(x, y, 1, 1))
                    .reduce(Rect::union)
                    .expect("the overlay changed no cell");
                assert_eq!(
                    changed,
                    Rect::new(over.left, over.top, over.width, over.height),
                    "{open:?} at {at}: the box drawn is not the box pointed at\n{}\n{}",
                    text_of(&bare, at),
                    text_of(&buf, at)
                );
                apply(app, frame, at, Action::Escape);
            }
        }
    });
}

#[test]
fn undrawn_menu_keys() {
    for code in [
        KeyCode::Down,
        KeyCode::Tab,
        KeyCode::BackTab,
        KeyCode::Char('m'),
    ] {
        assert_eq!(
            menu_route(&press(code), None),
            MenuRoute::Through,
            "{code:?}"
        );
    }
    assert_eq!(menu_route(&press(KeyCode::Esc), None), MenuRoute::Close);
    let control = Event::Key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    assert_eq!(menu_route(&control, None), MenuRoute::Through, "Ctrl-u");
}

#[test]
fn one_overlay_at_a_time() {
    let mut pane = Pane::open("menu-one-overlay");
    pane.with(|app, frame, _, _| {
        app.set_listable(true);
        for (first, _, _) in OVERLAYS {
            for (second, shown, close) in OVERLAYS {
                if first == second {
                    continue;
                }
                apply(app, frame, area(), first);
                apply(app, frame, area(), second);
                let open = OVERLAYS.iter().filter(|(_, shown, _)| shown(app)).count();
                assert!(shown(app), "{second:?} after {first:?} opened nothing");
                assert_eq!(
                    open, 1,
                    "{second:?} after {first:?} left {open} overlays open"
                );
                let close = close.unwrap_or(Action::Escape);
                apply(app, frame, area(), close);
                assert!(
                    OVERLAYS.iter().all(|(_, shown, _)| !shown(app)),
                    "{close:?} left an overlay open"
                );
            }
        }
    });
}

#[test]
fn worktrees_need_another() {
    // With no other worktree `W` opens nothing and closes nothing, and an open
    // menu closes when the last one goes.
    let mut pane = Pane::open("menu-worktrees-alone");
    pane.with(|app, frame, _, _| {
        apply(app, frame, area(), Action::ToggleMenu);
        apply(app, frame, area(), Action::ToggleWorktrees);
        let shown = chrome(app);
        assert!(
            shown.worktrees().is_none(),
            "W opened a menu with nothing to list"
        );
        assert!(
            shown.menu().is_some(),
            "W with nothing to list closed the config menu"
        );
        apply(app, frame, area(), Action::CloseMenu);

        app.set_listable(true);
        apply(app, frame, area(), Action::ToggleWorktrees);
        assert!(chrome(app).worktrees().is_some(), "W did not open the menu");
        app.set_listable(false);
        assert!(
            chrome(app).worktrees().is_none(),
            "the menu stayed open with nothing to list"
        );
    });
}

#[test]
fn cursor_held() {
    // The cursor stays on its worktree when the rows move under it.
    use std::path::PathBuf;
    let keys = |names: &[&str]| {
        names
            .iter()
            .map(|name| vigia::worktrees::MenuRow {
                key: PathBuf::from(name),
                name: (*name).to_owned(),
                reason: None,
                sessions: Vec::new(),
                activity: None,
                tally: None,
                drift: None,
                uncounted: false,
                own: false,
            })
            .collect::<Vec<_>>()
    };
    let now = std::time::Instant::now();
    let mut pane = Pane::open("menu-cursor-held");
    pane.with(|app, frame, _, _| {
        app.set_listable(true);
        app.set_worktree_rows(keys(&["main", "a", "b", "c"]), now);
        apply(app, frame, area(), Action::ToggleWorktrees);
        apply(app, frame, area(), Action::WorktreesMove(2));
        let at = |app: &App| chrome(app).worktrees().expect("the menu is open").caret.at;
        assert_eq!(at(app), 2, "two steps down is not `b`");

        app.set_worktree_rows(keys(&["main", "0", "a", "b", "c"]), now);
        assert_eq!(at(app), 3, "a row added above moved the cursor off `b`");

        app.set_worktree_rows(keys(&["main", "a", "c"]), now);
        assert_eq!(at(app), 2, "with `b` gone the cursor did not stay in place");

        apply(app, frame, area(), Action::WorktreesMove(9));
        assert_eq!(at(app), 2, "the cursor stepped past the last row");
    });
}

#[test]
fn files_shape() {
    // The cursor's file lines change how tall the menu is, so a click in the
    // same batch is judged against the menu as it is now drawn.
    use std::path::PathBuf;
    let rows: Vec<_> = ["main", "a", "b"]
        .iter()
        .map(|name| vigia::worktrees::MenuRow {
            key: PathBuf::from(name),
            name: (*name).to_owned(),
            reason: None,
            sessions: Vec::new(),
            activity: None,
            tally: None,
            drift: None,
            uncounted: false,
            own: false,
        })
        .collect();
    let file = |path: &str| vigia_core::FileRow {
        path: path.to_owned(),
        kind: vigia_core::ChangeKind::Modified,
        churn: Some((1, 0)),
    };
    let mut pane = Pane::open("menu-files-shape");
    pane.with(|app, frame, _, _| {
        app.set_listable(true);
        app.set_worktree_rows(rows.clone(), std::time::Instant::now());
        apply(app, frame, area(), Action::ToggleWorktrees);
        apply(app, frame, area(), Action::WorktreesMove(1));
        app.set_worktree_files(Some(vigia_core::Files {
            key: PathBuf::from("a"),
            rows: vec![file("x.rs"), file("y.rs")],
            more: 1,
        }));
        assert_eq!(
            app.worktree_rows(),
            Some((3, 3)),
            "the file lines were not counted"
        );
        apply(app, frame, area(), Action::WorktreesMove(1));
        assert_eq!(
            app.worktree_rows(),
            Some((3, 0)),
            "a worktree the cursor left still counted its files"
        );
    });
}

#[test]
fn worktrees_fold() {
    // Worktrees with nothing changed fold into one line that opens in place.
    use std::path::PathBuf;
    use std::time::Instant;
    let now = Instant::now();
    let row = |name: &str, tally: Option<(u32, u32, u32, u32)>, last: Option<Instant>| {
        vigia::worktrees::MenuRow {
            key: PathBuf::from(name),
            name: name.to_owned(),
            reason: None,
            sessions: Vec::new(),
            activity: Some(vigia_core::Activity {
                cells: [0; 8],
                last,
            }),
            tally: tally.map(|(added, removed, ahead, files)| vigia_core::Tally {
                added,
                removed,
                ahead,
                files,
            }),
            drift: None,
            uncounted: false,
            own: name == "main",
        }
    };
    let rows = |c_last: Option<Instant>| {
        vec![
            row("main", Some((0, 0, 0, 0)), None),
            row("a", Some((1, 0, 0, 1)), None),
            row("b", Some((0, 0, 0, 0)), None),
            row("c", Some((0, 0, 0, 0)), c_last),
            row("d", None, None),
            row("e", Some((0, 0, 2, 0)), None),
            // A binary file changes no lines and is still a change.
            row("f", Some((0, 0, 0, 1)), None),
            vigia::worktrees::MenuRow {
                sessions: vec!["agent".to_owned()],
                ..row("g", Some((0, 0, 0, 0)), None)
            },
        ]
    };
    let mut pane = Pane::open("menu-worktrees-fold");
    pane.with(|app, frame, _, _| {
        app.set_listable(true);
        app.set_worktree_rows(rows(None), now);
        apply(app, frame, area(), Action::ToggleWorktrees);
        let shown = |app: &App| {
            let shown = chrome(app);
            let menu = shown.worktrees().expect("the menu is open");
            let names: Vec<String> = menu.rows.iter().map(|row| row.name.clone()).collect();
            (names.join(" "), menu.folded, menu.caret.at)
        };
        assert_eq!(
            shown(app),
            ("main a d e f g".into(), 2, 0),
            "the quiet worktrees did not fold"
        );

        apply(app, frame, area(), Action::WorktreesMove(9));
        assert_eq!(shown(app).2, 6, "the caret did not stop on the folded line");
        assert_eq!(app.worktree_at(), None, "the folded line named a worktree");

        apply(app, frame, area(), Action::WorktreesPick);
        assert_eq!(
            shown(app),
            ("main a d e f g b c".into(), 0, 6),
            "the folded line did not open in place with the caret on its first row"
        );
        app.set_worktree_rows(rows(None), now);
        assert_eq!(
            shown(app),
            ("main a d e f g b c".into(), 0, 6),
            "the opened rows moved on the next read"
        );

        apply(app, frame, area(), Action::ToggleWorktrees);
        apply(app, frame, area(), Action::ToggleWorktrees);
        assert_eq!(shown(app).1, 2, "the menu did not fold again when reopened");

        app.set_worktree_rows(rows(Some(now)), now);
        assert_eq!(
            shown(app),
            ("main a c d e f g".into(), 1, 0),
            "a folded worktree being written did not unfold"
        );

        apply(app, frame, area(), Action::WorktreesMove(2));
        app.set_worktree_rows(rows(None), now);
        assert_eq!(
            app.worktree_at(),
            Some(std::path::Path::new("c")),
            "the row under the caret folded"
        );
    });
}

/// A worktree's row with nothing changed, `ahead` and `behind` when counted.
fn clean_row(name: &str, drift: Option<(u32, u32)>) -> vigia::worktrees::MenuRow {
    vigia::worktrees::MenuRow {
        key: name.into(),
        name: name.to_owned(),
        reason: None,
        sessions: Vec::new(),
        activity: None,
        tally: Some(vigia_core::Tally::default()),
        drift: drift.map(|(ahead, behind)| vigia_core::Drift::counted(name, ahead, behind)),
        uncounted: false,
        own: name == "main",
    }
}

/// The names the open menu lists, and how many it folds.
fn listed(app: &App) -> (Vec<String>, usize) {
    let shown = chrome(app);
    let menu = shown.worktrees().expect("the menu is open");
    let names = menu.rows.iter().map(|row| row.name.clone()).collect();
    (names, menu.folded)
}

#[test]
fn marked_row_listed() {
    let rows = vec![
        clean_row("main", None),
        clean_row("ahead", Some((1, 0))),
        clean_row("behind", Some((0, 1))),
        clean_row("level", Some((0, 0))),
        clean_row("none", None),
    ];
    let mut pane = Pane::open("menu-marks-fold");
    pane.with(|app, frame, _, _| {
        app.set_listable(true);
        app.set_worktree_rows(rows, std::time::Instant::now());
        apply(app, frame, area(), Action::ToggleWorktrees);
        let (names, folded) = listed(app);
        assert_eq!(names, ["main", "ahead", "behind"], "a mark keeps its row");
        assert_eq!(folded, 2, "a level one, and one with no upstream, fold");
    });
}

/// The menu draws before the marks are counted, and folds nothing on their
/// absence.
#[test]
fn menu_opens_unmarked() {
    let mut pane = Pane::open("menu-marks-late");
    pane.with(|app, frame, highlighter, history| {
        app.set_listable(true);
        let mut side = clean_row("side", None);
        side.uncounted = true;
        let rows = vec![clean_row("main", None), side];
        app.set_worktree_rows(rows, std::time::Instant::now());
        apply(app, frame, area(), Action::ToggleWorktrees);
        let (buf, laid) = paint(app, frame, highlighter, history, area());
        assert!(laid.worktrees().is_some(), "the menu waited for the count");
        assert!(text_of(&buf, area()).contains("side"));
        assert_eq!(listed(app).1, 0, "a row not yet counted folded");
    });
}

#[test]
fn wheel_moves_worktrees() {
    // The wheel takes the arrows' stops, the folded line among them.
    use std::path::PathBuf;
    let row = |name: &str, added: u32| vigia::worktrees::MenuRow {
        key: PathBuf::from(name),
        name: name.to_owned(),
        reason: None,
        sessions: Vec::new(),
        activity: None,
        tally: Some(vigia_core::Tally {
            added,
            removed: 0,
            ahead: 0,
            files: u32::from(added > 0),
        }),
        drift: None,
        uncounted: false,
        own: name == "main",
    };
    let mut pane = Pane::open("menu-wheel-worktrees");
    pane.with(|app, frame, highlighter, history| {
        app.set_listable(true);
        app.set_worktree_rows(
            vec![row("main", 0), row("a", 1), row("b", 0)],
            std::time::Instant::now(),
        );
        apply(app, frame, area(), Action::ToggleWorktrees);
        let (_, laid) = paint(app, frame, highlighter, history, area());
        let over = laid.worktrees().expect("the menu is drawn");
        let mut turn = |kind| {
            match positions_route(&wheel(kind, over.left + 2, over.top + 2), Some(over)) {
                PositionsRoute::Move(by) => apply(app, frame, area(), Action::WorktreesMove(by)),
                other => panic!("{kind:?} over the box is {other:?}"),
            }
            chrome(app).worktrees().expect("the menu is open").caret.at
        };
        assert_eq!(turn(MouseEventKind::ScrollUp), 0, "past the first row");
        assert_eq!(turn(MouseEventKind::ScrollDown), 1, "onto `a`");
        assert_eq!(turn(MouseEventKind::ScrollDown), 2, "onto the folded line");
        assert_eq!(turn(MouseEventKind::ScrollDown), 2, "past the folded line");
        assert_eq!(turn(MouseEventKind::ScrollUp), 1, "back onto `a`");
        for kind in [MouseEventKind::ScrollDown, MouseEventKind::ScrollUp] {
            assert_eq!(
                positions_route(&wheel(kind, 0, area().height - 1), Some(over)),
                PositionsRoute::Through,
                "{kind:?} outside the box did not reach the diff"
            );
        }
    });
}

#[test]
fn fold_caret_held() {
    // The row under the caret does not fold, and a caret on the folded line
    // stays on it when the rows above change.
    use std::path::PathBuf;
    use std::time::Instant;
    let now = Instant::now();
    let row = |name: &str, added: u32| vigia::worktrees::MenuRow {
        key: PathBuf::from(name),
        name: name.to_owned(),
        reason: None,
        sessions: Vec::new(),
        activity: None,
        tally: Some(vigia_core::Tally {
            added,
            removed: 0,
            ahead: 0,
            files: u32::from(added > 0),
        }),
        drift: None,
        uncounted: false,
        own: name == "main",
    };
    let mut pane = Pane::open("menu-fold-caret-held");
    pane.with(|app, frame, _, _| {
        app.set_listable(true);
        app.set_worktree_rows(vec![row("main", 0), row("a", 1), row("b", 0)], now);
        apply(app, frame, area(), Action::ToggleWorktrees);
        apply(app, frame, area(), Action::WorktreesMove(1));
        let at = |app: &App| chrome(app).worktrees().expect("the menu is open").caret.at;
        assert_eq!(at(app), 1, "the caret is not on `a`");

        app.set_worktree_rows(vec![row("main", 0), row("a", 0), row("b", 0)], now);
        assert_eq!(at(app), 1, "the caret left `a`");
        assert_eq!(
            app.worktree_rows(),
            Some((3, 0)),
            "the row under the caret folded"
        );

        apply(app, frame, area(), Action::WorktreesMove(1));
        app.set_worktree_rows(
            vec![row("main", 0), row("0", 3), row("a", 0), row("b", 0)],
            now,
        );
        assert_eq!(
            at(app),
            2,
            "the caret left the folded line when a row came above it"
        );
        assert_eq!(
            app.worktree_at(),
            None,
            "the caret is not on the folded line"
        );
    });
}

#[test]
fn worktree_opens() {
    // Space opens another readable worktree; the pane's own and a missing one
    // stay put.
    use std::path::PathBuf;
    use std::time::Instant;
    let now = Instant::now();
    let row = |name: &str, last: Option<Instant>, reason: Option<&'static str>| {
        vigia::worktrees::MenuRow {
            key: PathBuf::from(name),
            name: name.to_owned(),
            reason,
            sessions: Vec::new(),
            activity: Some(vigia_core::Activity {
                cells: [0; 8],
                last,
            }),
            tally: Some(vigia_core::Tally {
                added: 1,
                removed: 0,
                ahead: 0,
                files: 1,
            }),
            drift: None,
            uncounted: false,
            own: name == "main",
        }
    };
    let rows = vec![
        row("main", Some(now), None),
        row("a", None, None),
        row("gone", Some(now), Some("missing")),
        row("live", Some(now), None),
    ];
    let mut pane = Pane::open("menu-worktree-opens");
    pane.with(|app, frame, _, _| {
        app.set_listable(true);
        // As the shell does: the rows are emptied while the menu is closed and
        // arrive after it opens.
        app.set_worktree_rows(Vec::new(), now);
        apply(app, frame, area(), Action::ToggleWorktrees);
        app.set_worktree_rows(rows.clone(), now);
        let caret = |app: &App| chrome(app).worktrees().map(|menu| menu.caret.at);
        assert_eq!(
            caret(app),
            Some(3),
            "the caret did not start on the first written worktree"
        );
        app.set_worktree_rows(rows.clone(), now);
        assert_eq!(caret(app), Some(3), "the next read moved the caret");

        for (at, what) in [(0, "the pane's own"), (2, "a missing worktree")] {
            apply(app, frame, area(), Action::WorktreesAt(at));
            assert_eq!(app.take_switch(), None, "{what} opened");
            assert!(app.worktrees_open(), "{what} closed the menu");
        }

        apply(app, frame, area(), Action::WorktreesMove(-1));
        apply(app, frame, area(), Action::WorktreesPick);
        assert_eq!(
            app.take_switch(),
            Some(PathBuf::from("a")),
            "Space did not open a"
        );
        assert!(!app.worktrees_open(), "the menu stayed open after a opened");
        assert_eq!(
            app.take_switch(),
            None,
            "the opened worktree was taken twice"
        );
    });
}

#[test]
fn leave_resets_watch() {
    // A lost watch and its alert belong to the worktree the pane leaves.
    let mut pane = Pane::open("menu-leave-resets");
    pane.with(|app, _, _, _| {
        app.watch_lost();
        app.warn("not watching: too many watches");
        app.leave_worktree();
        let chrome = chrome(app);
        assert_eq!(
            chrome.mode,
            vigia::Mode::Watching,
            "the lost watch carried over"
        );
        assert_eq!(chrome.notice, None, "the old worktree's alert carried over");
    });
}

#[test]
fn leave_forgets_agents() {
    // An agent of the worktree the pane leaves must not get the next one's notes.
    let mut pane = Pane::open("menu-leave-agents");
    pane.with(|app, _, _, _| {
        app.outbox_mut().set_agents(vec![vigia::outbox::Agent {
            outdated: false,
            id: "s1".to_owned(),
            name: "first".to_owned(),
            elsewhere: None,
        }]);
        assert!(app.outbox().target().is_some());
        app.leave_worktree();
        assert!(app.outbox().target().is_none());
        assert!(
            app.outbox().recipient().is_err(),
            "a send did not wait for the new worktree's agents"
        );
    });
}

#[test]
fn worktree_previous() {
    // `-` opens the worktree the pane was in before, and nothing while the
    // config menu or the keys sheet is up.
    use std::path::PathBuf;
    let mut pane = Pane::open("menu-worktree-previous");
    pane.with(|app, frame, _, _| {
        apply(app, frame, area(), Action::WorktreesPrevious);
        assert_eq!(
            app.take_switch(),
            None,
            "`-` opened something with no previous"
        );

        app.set_previous(Some(PathBuf::from("a")));
        for (open, what) in [
            (Action::ToggleMenu, "the config menu"),
            (Action::ToggleSheet, "the keys sheet"),
        ] {
            apply(app, frame, area(), open);
            apply(app, frame, area(), Action::WorktreesPrevious);
            assert_eq!(app.take_switch(), None, "`-` switched over {what}");
            apply(app, frame, area(), open);
        }
        apply(app, frame, area(), Action::WorktreesPrevious);
        assert_eq!(
            app.take_switch(),
            Some(PathBuf::from("a")),
            "`-` did not open the previous worktree"
        );
    });
}

#[test]
fn previous_after() {
    use std::path::{Path, PathBuf};
    use vigia::worktrees::previous_after;
    let path = |name: &str| PathBuf::from(name);
    assert_eq!(
        previous_after(None, path("a"), Path::new("b"), false),
        Some(path("a")),
        "a switch did not remember the worktree left"
    );
    assert_eq!(
        previous_after(Some(path("a")), path("b"), Path::new("a"), false),
        Some(path("b")),
        "going back did not swap the two"
    );
    assert_eq!(
        previous_after(Some(path("c")), path("b"), Path::new("home"), true),
        Some(path("c")),
        "a removal forgot the previous"
    );
    assert_eq!(
        previous_after(Some(path("home")), path("b"), Path::new("home"), true),
        None,
        "home became its own previous"
    );
    assert_eq!(
        previous_after(Some(path("a")), path("b"), Path::new("b"), false),
        Some(path("a")),
        "reopening the same worktree moved the previous"
    );
}

#[test]
fn worktrees_asked() {
    // `W` with nothing listed asks for a listing, and the menu opens when it
    // finds a worktree, unless another overlay opened meanwhile.
    let mut pane = Pane::open("menu-worktrees-asked");
    pane.with(|app, frame, _, _| {
        apply(app, frame, area(), Action::ToggleWorktrees);
        assert!(
            !app.worktrees_open(),
            "`W` opened a menu with nothing listed"
        );
        assert!(app.take_worktrees_asked(), "`W` asked for no listing");
        assert!(!app.take_worktrees_asked(), "the ask was taken twice");

        app.set_listable(true);
        apply(app, frame, area(), Action::ToggleMenu);
        app.worktrees_found();
        assert!(
            !app.worktrees_open(),
            "the found menu closed the config menu"
        );
        apply(app, frame, area(), Action::ToggleMenu);
        app.worktrees_found();
        assert!(
            app.worktrees_open(),
            "a listing found did not open the menu"
        );
    });
}

/// A session's agents in two worktrees, read from their records: each menu line
/// names the session within the agent column.
#[test]
fn agent_label_fits() {
    use vigia::worktrees::{MenuRow, Names, add_agents, agents_here, finished_last};
    let scratch = Scratch::new("menu-agent-label");
    scratch.write("a.txt", "a\n");
    scratch.commit_all("first");
    scratch.git(&["worktree", "add", "-q", "-b", "one", "one"]);
    let one = scratch.path_of("one");
    let state = support::TempDir::new("menu-agent-state");
    let id = "3f2a9c1e-0000";
    vigia_core::Registry::open(state.path(), scratch.root())
        .and_then(|registry| registry.put(&support::registration(id, "s.sock")))
        .expect("register");
    vigia_core::Whereabouts::open(state.path())
        .set(id, scratch.root(), "")
        .expect("place");
    let agents = vigia_core::Subagents::open(state.path());
    for (agent, kind) in [
        ("aaaa1", "Explore"),
        ("aaaa2", "Explore"),
        ("a3333", "Plan"),
    ] {
        assert!(agents.start(agent, id, kind, &one, "").expect("start"));
        std::thread::sleep(std::time::Duration::from_millis(3));
    }

    let names = Names::of(Vec::new(), Vec::new());
    let mut rows = [MenuRow {
        key: one.clone(),
        name: "one".to_owned(),
        reason: None,
        sessions: vec!["its own".to_owned()],
        activity: None,
        tally: None,
        drift: None,
        uncounted: false,
        own: false,
    }];
    agents.finish("a3333").expect("finish");
    add_agents(&mut rows, &names, |_| agents.shown());
    let label = "↳ session 3f2a";
    assert_eq!(rows[0].sessions, ["its own", label, label]);
    assert_eq!(label.chars().count(), 14, "it does not fit the column");

    let here = agents_here(&agents.shown(), &names);
    let here: Vec<&str> = here.iter().map(|it| it.label.as_str()).collect();
    let alike = [
        "Explore aaaa2 of session 3f2a",
        "Explore aaaa1 of session 3f2a",
    ];
    assert_eq!(here, alike, "not told apart, or not the last one first");
    let last = agents.shown();
    assert_eq!(finished_last(&last).map(|it| it.id.as_str()), Some("a3333"));
}

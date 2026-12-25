//! The notes list: the header's count, the keys and the pointer, and what it draws.

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use std::time::{Duration, Instant, UNIX_EPOCH};

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use vigia::notes_list::{Lead, Routed, Wish};
use vigia::outbox::{Agent, Entry, Post, To};
use vigia::{
    Action, App, Chrome, Glyphs, Hovered, Pointing, Regions, Theme, action_for, body_layout,
    notes_list_cell, regions, render,
};
use vigia_core::{Frame, Highlighter, History, Holder, Note, Side, Standing, Status};

use support::{Scratch, materialise};

const FILES: usize = 3;

/// Lines each fixture file has, every one changed.
const LINES: u32 = 30;

fn fixture(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    let text = |word: &str| {
        (1..=LINES)
            .map(|n| format!("{word} {n}\n"))
            .collect::<String>()
    };
    for file in ["auth.rs", "cart.rs", "db.rs"] {
        scratch.write(&format!("src/{file}"), text("old"));
    }
    scratch.commit_all("base");
    for file in ["auth.rs", "cart.rs", "db.rs"] {
        scratch.write(&format!("src/{file}"), text("new"));
    }
    scratch
}

fn entry(id: &str, path: &str, line: u32, post: Post) -> Entry {
    Entry {
        note: Note {
            id: id.to_owned(),
            path: format!("src/{path}"),
            side: Side::New,
            line,
            text: format!("new {line}"),
            first: None,
            body: format!("about {id}"),
            status: Status::Open,
            reply: None,
            written: UNIX_EPOCH + Duration::from_secs(u64::from(line)),
        },
        post,
    }
}

fn with(session: &str) -> Post {
    Post::With {
        agent: Holder {
            session: session.to_owned(),
            name: format!("agent-{session}"),
        },
        ended: false,
    }
}

fn agents() -> Vec<Agent> {
    let agent = |id: &str, elsewhere: Option<&str>| Agent {
        id: id.to_owned(),
        name: format!("agent-{id}"),
        elsewhere: elsewhere.map(str::to_owned),
        outdated: false,
    };
    vec![
        agent("1", None),
        agent("2", None),
        agent("3", Some("other-tree")),
        Agent {
            outdated: true,
            ..agent("4", Some("api"))
        },
    ]
}

/// Two that wait, then two the first agent has.
fn four() -> Vec<Entry> {
    vec![
        entry("a5", "auth.rs", 5, Post::Held),
        entry("d20", "db.rs", 20, Post::Held),
        entry("c9", "cart.rs", 9, with("1")),
        entry("c2", "cart.rs", 2, with("1")),
    ]
}

/// A pane over the fixture, driven the way the loop drives one.
struct Pane<'w> {
    app: App,
    frame: Frame<'w>,
    highlighter: Highlighter,
    history: History,
    at: Rect,
    hovered: Option<Hovered>,
    laid: Regions,
    now: Instant,
}

impl<'w> Pane<'w> {
    fn new(worktree: &'w vigia_core::Worktree, width: u16, height: u16) -> Self {
        let mut frame = worktree.frame();
        materialise(&mut frame);
        Self {
            app: App::new(),
            frame,
            highlighter: Highlighter::new(),
            history: History::default(),
            at: Rect::new(0, 0, width, height),
            hovered: None,
            laid: Regions::default(),
            now: Instant::now(),
        }
    }

    fn filled(mut self, entries: Vec<Entry>) -> Self {
        let notes = entries.iter().map(|entry| entry.note.clone()).collect();
        self.app.set_notes(notes);
        self.app.outbox_mut().fill(entries, agents());
        self
    }

    fn chrome(&self) -> Chrome {
        self.app.chrome(
            "fixture",
            Some("main"),
            vigia::Stood {
                standing: &Standing::Current,
                now: 0,
            },
            Pointing {
                hovered: self.hovered,
                ..Pointing::default()
            },
            Default::default(),
            "",
        )
    }

    fn paint(&mut self) -> Vec<String> {
        self.buffer(&Theme::default()).1
    }

    fn buffer(&mut self, theme: &Theme) -> (Buffer, Vec<String>) {
        self.app.settle_notes_list();
        let body = body_layout(self.at, &self.chrome(), FILES, FILES);
        let view = self
            .app
            .view(&mut self.frame, &mut self.highlighter, &self.history, body)
            .expect("view");
        let chrome = self.chrome();
        let mut buf = Buffer::empty(self.at);
        render(&mut buf, self.at, &view, theme, Glyphs::default(), &chrome);
        self.laid = regions(self.at, &chrome, &view);
        if let Some(cells) = self.laid.notes() {
            self.app.notes_list_drawn(cells);
        }
        let rows = (0..self.at.height)
            .map(|y| {
                let cells = (0..self.at.width).map(|x| buf[(x, y)].symbol());
                cells.collect::<String>().trim_end().to_owned()
            })
            .collect();
        (buf, rows)
    }

    /// One event, then the frame after it.
    fn send(&mut self, event: &Event) -> Routed {
        self.hovered = vigia::hover_after(event, self.laid, self.hovered);
        let cells = self.laid.notes();
        let routed = self.app.notes_list_event(event, cells, self.now);
        self.paint();
        routed
    }

    fn key(&mut self, code: KeyCode) -> Routed {
        self.send(&Event::Key(KeyEvent::new(code, KeyModifiers::NONE)))
    }

    fn click(&mut self, column: u16, row: u16) -> Routed {
        self.send(&mouse(MouseEventKind::Down(MouseButton::Left), column, row))
    }

    fn open(&mut self) {
        self.paint();
        self.app
            .apply(Action::ToggleNotesList, &mut self.frame, 0)
            .expect("open");
        // Opening asks for the agents again, and here is the answer.
        let agents = self.app.outbox().agents().to_vec();
        if !agents.is_empty() {
            self.app.outbox_mut().set_agents(agents);
        }
        self.paint();
    }

    /// The row whose text carries `said`, and the column it starts at.
    fn find(&mut self, said: &str) -> (u16, u16) {
        let rows = self.paint();
        for (y, row) in rows.iter().enumerate() {
            if let Some(at) = row.find(said) {
                let x = row[..at].chars().count();
                return (x as u16, y as u16);
            }
        }
        panic!("{said:?} is not drawn:\n{}", rows.join("\n"));
    }

    /// The row the list's caret is on.
    fn caret(&mut self) -> String {
        let left = self.laid.notes().expect("the list is drawn").list.left;
        let rows = self.paint();
        rows.into_iter()
            .map(|row| row.chars().skip(usize::from(left)).collect::<String>())
            .find(|row| row.starts_with("│ ▸ "))
            .expect("no caret is drawn")
    }
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> Event {
    Event::Mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    })
}

fn asked(wish: Wish) -> Routed {
    Routed::Wish(wish)
}

/// The fixture's pane over `four`, opened.
macro_rules! pane {
    ($pane:ident, $name:literal, $width:tt x $height:literal, $entries:expr) => {
        let scratch = fixture($name);
        let worktree = scratch.worktree();
        let mut $pane = Pane::new(&worktree, $width, $height).filled($entries);
        $pane.open();
    };
    ($pane:ident, $name:literal) => {
        pane!($pane, $name, 80 x 24, four());
    };
}

#[test]
fn list_frame() {
    pane!(pane, "notes-list-frame");
    insta::assert_snapshot!(pane.paint().join("\n"));
}

/// The list as the README shows it.
#[test]
fn readme_frame() {
    insta::assert_snapshot!(readme_list());
}

fn readme_list() -> String {
    let bodies = [
        "return an error, not a panic",
        "cache this query",
        "round to whole cents",
        "is this still needed?",
    ];
    let mut entries = four();
    for (entry, body) in entries.iter_mut().zip(bodies) {
        entry.note.body = body.to_owned();
    }
    pane!(pane, "notes-list-readme", 80 x 17, entries);
    pane.paint().join("\n")
}

#[test]
fn agents_frame() {
    pane!(pane, "notes-list-agents");
    pane.key(KeyCode::Tab);
    insta::assert_snapshot!(pane.paint().join("\n"));
}

#[test]
fn question_frame() {
    pane!(pane, "notes-list-question");
    pane.key(KeyCode::Down);
    pane.key(KeyCode::Char(' '));
    insta::assert_snapshot!(pane.paint().join("\n"));
}

#[test]
fn narrow_frame() {
    pane!(pane, "notes-list-narrow", 40 x 20, four());
    insta::assert_snapshot!(pane.paint().join("\n"));
}

#[test]
fn caret_opens() {
    pane!(pane, "notes-list-opens");
    assert!(pane.caret().contains("Send 2 notes"));
    pane!(sent, "notes-list-opens-sent", 80 x 24, four().split_off(2));
    assert!(
        sent.caret().contains("about c9"),
        "with nothing to send the caret is not on the first note"
    );
    assert!(sent.paint().join("\n").contains("Nothing new to send"));
}

/// The count gives way to the position and the totals, never the reverse.
#[test]
fn tray_widths() {
    let scratch = fixture("notes-list-widths");
    let worktree = scratch.worktree();
    let mut narrowest = [u16::MAX; 2];
    for width in (24..=100).rev() {
        let mut bare = Pane::new(&worktree, width, 12);
        let mut pane = Pane::new(&worktree, width, 12).filled(four());
        let (without, with) = (bare.paint()[0].clone(), pane.paint()[0].clone());
        for kept in ["current ▾", "+90", "-90"] {
            assert!(
                with.contains(kept) || !without.contains(kept),
                "at {width} the count cost the header {kept:?}:\n{without}\n{with}"
            );
        }
        let whole = with.contains("2 to send ▾");
        let drawn = pane.laid.tray;
        assert_eq!(
            drawn.is_some(),
            whole || with.contains("2 ▾"),
            "at {width} the pointer and the header disagree:\n{with}"
        );
        if let Some(token) = drawn {
            let cells: String = with
                .chars()
                .skip(usize::from(token.left))
                .take(usize::from(token.width))
                .collect();
            assert_eq!(cells, if whole { "2 to send ▾" } else { "2 ▾" });
            let rung = &mut narrowest[usize::from(!whole)];
            assert!(width < *rung, "at {width} the count grew back:\n{with}");
            *rung = width;
        }
    }
    assert!(
        narrowest[1] < narrowest[0] && narrowest[1] <= 40,
        "the count does not shorten, or is gone by forty columns: {narrowest:?}"
    );
}

#[test]
fn tray_counts() {
    let scratch = fixture("notes-list-counts");
    let worktree = scratch.worktree();
    for (entries, said) in [
        (four(), "2 to send ▾"),
        (four().split_off(2), "2 notes ▾"),
        (four().split_off(3), "1 note ▾"),
    ] {
        let mut pane = Pane::new(&worktree, 80, 12).filled(entries);
        assert!(pane.paint()[0].contains(said), "{:?}", pane.paint()[0]);
    }
    let mut none = Pane::new(&worktree, 80, 12);
    assert!(none.paint()[0].contains("  notes ▾  "));
}

#[test]
fn opens_from_header() {
    let scratch = fixture("notes-list-token");
    let worktree = scratch.worktree();
    let mut pane = Pane::new(&worktree, 80, 24).filled(four());
    pane.paint();
    let token = pane.laid.tray.expect("the count is drawn");
    let press = mouse(MouseEventKind::Down(MouseButton::Left), token.left, 0);
    assert_eq!(action_for(&press, pane.laid), Some(Action::ToggleNotesList));
    assert_eq!(pane.laid.hover_at(token.left, 0), Some(Hovered::Tray));
}

#[test]
fn keys_ask() {
    pane!(pane, "notes-list-keys");
    assert_eq!(pane.key(KeyCode::Char(' ')), asked(Wish::Send));
    assert_eq!(pane.key(KeyCode::Char('x')), Routed::Taken);
    assert_eq!(pane.key(KeyCode::Char('s')), Routed::Taken);
    pane.key(KeyCode::Down);
    pane.key(KeyCode::Down);
    assert_eq!(pane.key(KeyCode::Char(' ')), asked(Wish::Open("a5".into())));
    assert_eq!(
        pane.key(KeyCode::Char('x')),
        asked(Wish::Remove("a5".into()))
    );
    assert_eq!(
        pane.key(KeyCode::Char('s')),
        asked(Wish::SendOne("a5".into()))
    );
    pane.key(KeyCode::Down);
    pane.key(KeyCode::Down);
    assert_eq!(
        pane.key(KeyCode::Char('s')),
        Routed::Taken,
        "a note was sent again to the agent that has it"
    );
    for _ in 0..9 {
        pane.key(KeyCode::Down);
    }
    assert!(pane.caret().contains("Send each note as I write it"));
    assert_eq!(pane.key(KeyCode::Char(' ')), asked(Wish::AutoSend));
    assert_eq!(pane.key(KeyCode::Right), asked(Wish::AutoSend));
    pane.key(KeyCode::Up);
    assert!(pane.caret().contains("Show notes in the code"));
    assert_eq!(pane.key(KeyCode::Char(' ')), asked(Wish::Shown));
    assert_eq!(pane.key(KeyCode::Left), asked(Wish::Shown));
    assert_eq!(pane.key(KeyCode::Esc), asked(Wish::Close));
}

/// A key the list does not take still reaches the pane under it.
#[test]
fn others_pass() {
    pane!(pane, "notes-list-pass");
    assert_eq!(pane.key(KeyCode::Char('r')), Routed::Through);
    let quit = Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert_eq!(pane.send(&quit), Routed::Through);
    pane.key(KeyCode::Down);
    pane.key(KeyCode::Char(' '));
    assert_eq!(
        pane.send(&quit),
        Routed::Through,
        "the question held Ctrl+C"
    );
    let half = Event::Key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
    assert_eq!(
        pane.send(&half),
        Routed::Taken,
        "Ctrl+D scrolled the diff under the question"
    );
}

#[test]
fn question_keeps() {
    pane!(pane, "notes-list-keeps");
    pane.key(KeyCode::Down);
    assert_eq!(pane.key(KeyCode::Enter), Routed::Taken, "it did not ask");
    assert_eq!(
        pane.key(KeyCode::Enter),
        Routed::Taken,
        "a second Enter cleared the notes"
    );
    pane.key(KeyCode::Enter);
    assert_eq!(pane.key(KeyCode::Char('x')), Routed::Taken);
    assert_eq!(pane.key(KeyCode::Esc), Routed::Taken);
    assert!(
        pane.app.notes_list_open(),
        "Esc on the question closed the list"
    );
    pane.key(KeyCode::Enter);
    pane.key(KeyCode::Right);
    assert_eq!(pane.key(KeyCode::Esc), Routed::Taken, "Esc cleared");
    pane.key(KeyCode::Enter);
    pane.key(KeyCode::Right);
    assert_eq!(pane.key(KeyCode::Enter), asked(Wish::Clear));
}

#[test]
fn question_clicks() {
    pane!(pane, "notes-list-answers");
    pane.key(KeyCode::Down);
    pane.key(KeyCode::Enter);
    let (x, y) = pane.find("Clear them");
    assert_eq!(pane.click(0, 20), Routed::Taken, "a press outside answered");
    assert!(pane.paint().join("\n").contains("Clear 4 notes?"));
    assert_eq!(pane.click(x, y), asked(Wish::Clear));
}

#[test]
fn clicks_ask() {
    pane!(pane, "notes-list-clicks");
    let (x, y) = pane.find("about d20");
    assert_eq!(pane.click(x, y), asked(Wish::Open("d20".into())));
    let word = pane.find("to send  │").0;
    pane.send(&mouse(MouseEventKind::Moved, word, y));
    assert!(
        pane.paint()[usize::from(y)].contains("   send  │"),
        "the word does not say what a click on it does"
    );
    assert_eq!(pane.click(word, y), asked(Wish::SendOne("d20".into())));
    let (x, y) = pane.find("sent  │");
    assert_eq!(
        pane.click(x, y),
        asked(Wish::Open("c9".into())),
        "a sent note's word took a click of its own"
    );
    assert_eq!(pane.click(0, 20), asked(Wish::Close));
}

#[test]
fn wheel_moves() {
    pane!(pane, "notes-list-wheel");
    let (x, y) = pane.find("Send 2 notes");
    let down = mouse(MouseEventKind::ScrollDown, x, y);
    assert_eq!(pane.send(&down), Routed::Taken);
    assert!(pane.caret().contains("Clear 4 notes"));
    let outside = mouse(MouseEventKind::ScrollDown, 0, 20);
    assert_eq!(pane.send(&outside), Routed::Through);
}

#[test]
fn agent_picked() {
    pane!(pane, "notes-list-pick");
    pane.key(KeyCode::Tab);
    pane.key(KeyCode::Down);
    pane.key(KeyCode::Down);
    assert_eq!(pane.key(KeyCode::Char(' ')), asked(Wish::Chose));
    assert_eq!(*pane.app.outbox().to(), To::Named("2".into()));
    let drawn = pane.paint().join("\n");
    for said in [
        "Send 4 notes, 2 from another agent",
        "to agent-2 ▾",
        "with agent-1",
    ] {
        assert!(drawn.contains(said), "{said:?} is not drawn:\n{drawn}");
    }
    let chrome = pane.chrome();
    let body = body_layout(pane.at, &chrome, FILES, FILES);
    let view = pane
        .app
        .view(&mut pane.frame, &mut pane.highlighter, &pane.history, body)
        .expect("view");
    let cell = notes_list_cell(pane.at, &chrome, &view)
        .expect("the agent's word has no cells to arrive over");
    let at = pane.find("to agent-2");
    assert_eq!((cell.x, cell.y), at);
    assert_eq!(cell.width, 10);
}

#[test]
fn move_all() {
    pane!(pane, "notes-list-move", 80 x 24, four().split_off(2));
    pane.app.outbox_mut().choose(To::Named("2".into()));
    assert!(pane.paint().join("\n").contains("Move 2 notes"));
}

#[test]
fn elsewhere_named() {
    // Nobody works here, and the note is with an agent in another folder.
    let sent = vec![entry("a5", "auth.rs", 5, with("3"))];
    pane!(pane, "notes-list-elsewhere-named", 80 x 24, sent);
    pane.app.outbox_mut().set_agents(agents().split_off(2));
    let drawn = pane.paint().join("\n");
    assert!(drawn.contains("no agent here"), "{drawn}");
    assert!(drawn.contains("with agent-3"), "{drawn}");
    pane.app.outbox_mut().choose(To::Named("3".into()));
    let drawn = pane.paint().join("\n");
    assert!(!drawn.contains("with agent-3"), "{drawn}");
}

#[test]
fn elsewhere_clicked() {
    pane!(pane, "notes-list-elsewhere");
    let (x, y) = pane.find("auto: agent-1");
    assert_eq!(pane.click(x, y), Routed::Taken);
    let (x, y) = pane.find("Elsewhere");
    assert_eq!(pane.click(x, y), Routed::Taken);
    assert_eq!(*pane.app.outbox().to(), To::Auto, "the heading was picked");
    let (x, y) = pane.find("agent-3");
    assert_eq!(pane.click(x, y), asked(Wish::Chose));
    assert_eq!(*pane.app.outbox().to(), To::Named("3".into()));
}

/// An agent whose server is an older one is shown and cannot be picked.
#[test]
fn outdated_not_picked() {
    pane!(pane, "notes-list-outdated");
    pane.key(KeyCode::Tab);
    let (x, y) = pane.find("agent-4");
    assert_eq!(pane.click(x, y), Routed::Taken);
    for key in [KeyCode::Char(' '), KeyCode::Enter] {
        assert_eq!(pane.key(key), Routed::Taken);
    }
    assert_eq!(*pane.app.outbox().to(), To::Auto);
    let drawn = pane.paint().join("\n");
    assert!(drawn.contains("needs a new session"), "{drawn}");
    assert!(!drawn.contains("Space pick"), "{drawn}");
    pane.key(KeyCode::Up);
    assert_eq!(pane.key(KeyCode::Char(' ')), asked(Wish::Chose));
    assert_eq!(*pane.app.outbox().to(), To::Named("3".into()));
}

/// The Auto row gives up its reason before the agent's name.
#[test]
fn auto_names_agent() {
    let long = "ae81 Review the unread tests";
    for (name, wide, narrow) in [
        (long, "ae81 Review the unre›", "ae81 Review th›"),
        ("ae81 Review it", "ae81 Review it ", "ae81 Review it "),
    ] {
        pane!(at_80, "notes-list-auto-wide");
        pane!(at_40, "notes-list-auto-narrow", 40 x 20, four());
        for (mut pane, drawn) in [(at_80, wide), (at_40, narrow)] {
            let mut listed = agents();
            listed.truncate(1);
            listed[0].name = name.to_owned();
            pane.app.outbox_mut().set_agents(listed);
            pane.key(KeyCode::Tab);
            let rows = pane.paint();
            let auto = rows.iter().find(|row| row.contains("Auto"));
            let auto = auto.expect("no Auto row");
            assert!(auto.contains(drawn), "{auto}");
            assert!(!auto.contains("active"), "{auto}");
        }
    }
}

#[test]
fn double_click_keeps() {
    pane!(pane, "notes-list-double");
    let (x, y) = pane.find("auto: agent-1");
    pane.click(x, y);
    pane.click(x, y);
    assert!(
        pane.paint().join("\n").contains("Elsewhere"),
        "a double click opened the agents and closed them again"
    );
    pane.now += Duration::from_secs(1);
    pane.click(x, y);
    assert!(!pane.paint().join("\n").contains("Elsewhere"));
}

#[test]
fn window_scrolls() {
    let many = (1..=23)
        .map(|line| entry(&format!("n{line}"), "auth.rs", line, Post::Held))
        .collect();
    pane!(pane, "notes-list-scroll", 80 x 24, many);
    assert!(pane.paint().join("\n").contains(" 1-8 of 23 ┘"));
    for _ in 0..24 {
        pane.key(KeyCode::Down);
    }
    assert!(pane.caret().contains("about n23"));
    assert!(pane.paint().join("\n").contains(" 16-23 of 23 ┘"));
    pane.key(KeyCode::Down);
    let drawn = pane.paint().join("\n");
    assert!(
        drawn.contains(" 16-23 of 23 ┘") && drawn.contains("▸ Show notes"),
        "the setting's row moved the notes:\n{drawn}"
    );
}

/// The caret stays with its note when the order changes, and on its line when
/// that note was sent from it.
#[test]
fn caret_follows() {
    pane!(pane, "notes-list-follows");
    for _ in 0..3 {
        pane.key(KeyCode::Down);
    }
    assert!(pane.caret().contains("about d20"));
    let mut more = four();
    more.push(entry("a1", "auth.rs", 1, Post::Held));
    pane.app.outbox_mut().fill(more.clone(), agents());
    assert!(pane.caret().contains("about d20"));

    pane.key(KeyCode::Up);
    assert!(pane.caret().contains("about a5"));
    // The shell sends before it draws again, so no frame falls between.
    let cells = pane.laid.notes();
    let press = Event::Key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE));
    assert_eq!(
        pane.app.notes_list_event(&press, cells, pane.now),
        asked(Wish::SendOne("a5".into()))
    );
    let mut sent = more.remove(0);
    sent.post = with("1");
    more.push(sent);
    pane.app.outbox_mut().fill(more.clone(), agents());
    assert!(
        pane.caret().contains("about d20"),
        "the next note to send is not under the caret"
    );

    more.retain(|it| it.note.id == "c9");
    pane.app.outbox_mut().fill(more, agents());
    assert!(pane.caret().contains("about c9"));
    pane.app.outbox_mut().fill(Vec::new(), agents());
    assert!(
        pane.caret().contains("No notes yet"),
        "the list closed under the reader, or lost its caret"
    );
}

#[test]
fn note_reached() {
    pane!(pane, "notes-list-jump");
    let note = four()[1].note.clone();
    pane.app.close_notes_list();
    assert!(pane.app.show_note(&note, &mut pane.frame).expect("jump"));
    let drawn = pane.paint().join("\n");
    assert!(
        drawn.contains("new 20") && drawn.contains("about d20"),
        "the note's line is not on screen:\n{drawn}"
    );
    let mut gone = note;
    gone.path = "src/none.rs".into();
    assert!(!pane.app.show_note(&gone, &mut pane.frame).expect("jump"));
}

#[test]
fn exits_reset_agent() {
    pane!(pane, "notes-list-exits");
    pane.app.set_listable(true);
    for exit in [
        Action::Escape,
        Action::ToggleNotesList,
        Action::ToggleMenu,
        Action::ToggleSheet,
        Action::TogglePositions,
        Action::ToggleWorktrees,
    ] {
        pane.app.outbox_mut().choose(To::Named("2".into()));
        pane.app.apply(exit, &mut pane.frame, 0).expect("exit");
        assert!(!pane.app.notes_list_open(), "{exit:?} left the list up");
        assert_eq!(*pane.app.outbox().to(), To::Auto, "{exit:?} kept the agent");
        pane.app
            .apply(Action::Escape, &mut pane.frame, 0)
            .expect("escape");
        pane.open();
    }
    pane.app.outbox_mut().choose(To::Named("2".into()));
    pane.app.close_notes_list();
    assert_eq!(*pane.app.outbox().to(), To::Auto, "closing kept the agent");
}

/// A pane too small to draw the list gives it no key but `Esc`.
#[test]
fn undrawn_is_inert() {
    pane!(pane, "notes-list-short", 80 x 7, four());
    assert!(pane.laid.notes().is_none());
    assert_eq!(pane.key(KeyCode::Down), Routed::Through);
    assert_eq!(pane.key(KeyCode::Char(' ')), Routed::Through);
    assert_eq!(pane.key(KeyCode::Esc), asked(Wish::Close));
}

/// Every size draws inside the pane, with the caret on screen, whatever is open.
#[test]
fn sizes_hold() {
    let scratch = fixture("notes-list-sizes");
    let worktree = scratch.worktree();
    for (width, height) in [(28, 30), (30, 13), (34, 12), (40, 11), (60, 10), (140, 60)] {
        for open in [None, Some(KeyCode::Tab), Some(KeyCode::Down)] {
            let mut pane = Pane::new(&worktree, width, height).filled(four());
            pane.open();
            if let Some(code) = open {
                pane.key(code);
                if code == KeyCode::Down {
                    pane.key(KeyCode::Enter);
                }
            }
            let drawn = pane.paint().join("\n");
            let Some(cells) = pane.laid.notes() else {
                assert!(width < 30 || height < 13, "{width}x{height} drew no list");
                continue;
            };
            for over in [Some(cells.list), cells.agents].into_iter().flatten() {
                assert!(
                    over.left + over.width <= width && over.top + over.height < height,
                    "{width}x{height} drew past the pane:\n{drawn}"
                );
            }
            assert!(drawn.contains("▸ "), "{width}x{height}:\n{drawn}");
        }
    }
}

/// A chosen agent that ends is named as ended, and no other takes its place.
#[test]
fn ended_choice() {
    pane!(pane, "notes-list-ended");
    pane.app.outbox_mut().choose(To::Named("2".into()));
    let mut left = agents();
    left.remove(1);
    pane.app.outbox_mut().set_agents(left);
    let drawn = pane.paint().join("\n");
    assert!(drawn.contains("agent-2 ended ▾"), "{drawn}");
    pane.key(KeyCode::Tab);
    let drawn = pane.paint().join("\n");
    assert!(
        !drawn.contains('✓'),
        "an ended choice ticked another:\n{drawn}"
    );
    assert_eq!(pane.key(KeyCode::Char(' ')), asked(Wish::Chose));
    assert_eq!(
        *pane.app.outbox().to(),
        To::Auto,
        "Auto could not be picked"
    );
}

/// Until the agents are read the row does not say there are none.
#[test]
fn unread_agents() {
    let scratch = fixture("notes-list-unread");
    let worktree = scratch.worktree();
    let mut pane = Pane::new(&worktree, 80, 24);
    pane.app.outbox_mut().set_entries(four());
    pane.open();
    assert!(pane.paint().join("\n").contains("  auto ▾"));
    pane.app.outbox_mut().set_agents(Vec::new());
    assert!(pane.paint().join("\n").contains("no agent here ▾"));
}

/// Agents that change places under the caret do not change who it is on.
#[test]
fn agents_reorder() {
    pane!(pane, "notes-list-reorder");
    let mut turned = agents();
    turned.swap(0, 1);
    pane.key(KeyCode::Tab);
    pane.key(KeyCode::Down);
    pane.app.outbox_mut().set_agents(turned.clone());
    pane.key(KeyCode::Char(' '));
    assert_eq!(*pane.app.outbox().to(), To::Named("1".into()));

    // A press on a row drawn before they changed places.
    pane.app.outbox_mut().choose(To::Auto);
    pane.key(KeyCode::Tab);
    let (x, y) = pane.find("agent-3");
    pane.app.outbox_mut().set_agents(agents());
    assert_eq!(pane.click(x, y - 3), asked(Wish::Chose));
    assert_eq!(*pane.app.outbox().to(), To::Named("1".into()));
}

/// The caret of an agent that ends goes to Auto, and nothing is chosen for it.
#[test]
fn agent_ends_picked() {
    pane!(pane, "notes-list-ends");
    pane.key(KeyCode::Tab);
    pane.key(KeyCode::Down);
    pane.key(KeyCode::Down);
    let (x, y) = pane.find("agent-2");
    let mut left = agents();
    left.remove(1);
    pane.app.outbox_mut().set_agents(left.clone());
    assert_eq!(pane.click(x, y), Routed::Taken);
    assert_eq!(*pane.app.outbox().to(), To::Auto);

    pane.app.outbox_mut().set_agents(agents());
    pane.key(KeyCode::Tab);
    pane.key(KeyCode::Down);
    pane.key(KeyCode::Down);
    pane.app.outbox_mut().set_agents(left);
    assert!(pane.paint().join("\n").contains("▸ Auto"));
    assert_eq!(pane.key(KeyCode::Char(' ')), Routed::Taken);
    assert_eq!(*pane.app.outbox().to(), To::Auto);
}

/// Notes read again since the frame: a press takes the one drawn, and a key the
/// one the caret was on.
#[test]
fn notes_reorder() {
    pane!(pane, "notes-list-stale");
    let (x, y) = pane.find("about d20");
    let word = pane.find("to send  │").0;
    let mut more = four();
    more.push(entry("a1", "auth.rs", 1, Post::Held));
    pane.app.outbox_mut().fill(more.clone(), agents());
    assert_eq!(pane.click(word, y), asked(Wish::SendOne("d20".into())));

    more.retain(|it| it.note.id != "a1");
    pane.app.outbox_mut().fill(more.clone(), agents());
    pane.paint();
    more.retain(|it| it.note.id != "d20");
    pane.app.outbox_mut().fill(more, agents());
    assert_eq!(pane.click(x, y), Routed::Taken, "a press took another note");

    pane.app.outbox_mut().fill(four(), agents());
    pane.paint();
    let (x, y) = pane.find("about a5");
    pane.click(x, y);
    let mut more = four();
    more.push(entry("a1", "auth.rs", 1, Post::Held));
    pane.app.outbox_mut().fill(more, agents());
    assert_eq!(
        pane.key(KeyCode::Char('x')),
        asked(Wish::Remove("a5".into()))
    );
}

/// The caret on the setting stays there when a note arrives.
#[test]
fn setting_keeps_caret() {
    pane!(pane, "notes-list-setting");
    let mut more = four();
    for (up, said) in ["Send each note", "Show notes"].into_iter().enumerate() {
        for _ in 0..9 {
            pane.key(KeyCode::Down);
        }
        for _ in 0..up {
            pane.key(KeyCode::Up);
        }
        assert!(pane.caret().contains(said));
        more.push(entry(&format!("a{up}"), "auth.rs", 1, Post::Held));
        pane.app.outbox_mut().fill(more.clone(), agents());
        assert!(pane.caret().contains(said));
    }
}

#[test]
fn empty_frame() {
    pane!(wide, "notes-list-empty", 80 x 16, Vec::new());
    let closed = wide.paint().join("\n");
    wide.key(KeyCode::Tab);
    let agents = wide.paint().join("\n");
    pane!(narrow, "notes-list-empty-narrow", 40 x 16, Vec::new());
    let narrow = narrow.paint().join("\n");
    insta::assert_snapshot!([closed, agents, narrow].join("\n\n"));
}

/// The entry takes the place of the changed count, and of nothing else.
#[test]
fn entry_widths() {
    let scratch = fixture("notes-list-entry");
    let worktree = scratch.worktree();
    let mut drawn = Vec::new();
    let mut pane = Pane::new(&worktree, 80, 12);
    let mut header = |width: u16| {
        pane.at.width = width;
        let flip = Action::ToggleNotes;
        pane.app.apply(flip, &mut pane.frame, 0).expect("flip");
        (pane.paint()[0].clone(), pane.laid.tray)
    };
    for width in 1..=120 {
        let (without, none) = header(width);
        let (with, token) = header(width);
        assert!(!without.contains("notes") && none.is_none());
        let Some(token) = token else {
            assert_eq!(with, without, "at {width}");
            continue;
        };
        let cells = with.chars().enumerate();
        let entry = usize::from(token.left)..usize::from(token.left + token.width);
        let (said, rest): (Vec<_>, Vec<_>) = cells.partition(|(x, _)| entry.contains(x));
        let text = |cells: Vec<(usize, char)>| cells.into_iter().map(|it| it.1).collect::<String>();
        assert_eq!(text(said), "notes ▾", "at {width}");
        let rest = text(rest);
        for part in ["main", "current ▾", "+", "-"] {
            assert!(
                rest.contains(part) || !without.contains(part),
                "it cost {part} at {width}: {with}"
            );
        }
        assert!(
            rest.contains("fixture"),
            "it cut the name at {width}: {with}"
        );
        drawn.push((width, rest.contains("changed"), without.contains("changed")));
    }
    let widths: Vec<u16> = drawn.iter().map(|it| it.0).collect();
    let all: Vec<u16> = (widths[0]..=120).collect();
    assert_eq!(widths, all, "a wider header lost it");
    assert!(widths[0] <= 40, "not at 40, first at {}", widths[0]);
    assert!(
        drawn.contains(&(40, false, true)) && drawn.contains(&(80, true, true)),
        "the changed count did not give way at 40 alone: {drawn:?}"
    );
}

#[test]
fn entry_is_dim() {
    let scratch = fixture("notes-list-dim");
    let worktree = scratch.worktree();
    let mut pane = Pane::new(&worktree, 80, 12);
    let theme = Theme::default();
    let ink = |pane: &mut Pane| {
        let (buf, _) = pane.buffer(&theme);
        let token = pane.laid.tray.expect("the entry");
        buf[(token.left, 0)].style().fg
    };
    assert_eq!(ink(&mut pane), theme.chrome_dim.fg);
    pane.hovered = Some(Hovered::Tray);
    assert_eq!(ink(&mut pane), theme.path_hover.fg);
}

/// A pane of a past commit takes no notes, so it offers none, and `N` with none
/// leaves another overlay open.
#[test]
fn entry_not_on_commit() {
    let scratch = fixture("notes-list-commit");
    let at = scratch.git(&["rev-parse", "HEAD"]);
    let at = at.trim().parse().expect("an id");
    let worktree = scratch.worktree();
    let mut pane = Pane::new(&worktree, 80, 24);
    let offered = |pane: &Pane, standing: &Standing| {
        let stood = vigia::Stood { standing, now: 0 };
        let chrome = pane.app.chrome(
            "fixture",
            Some("main"),
            stood,
            Pointing::default(),
            Default::default(),
            "",
        );
        chrome.tray.offered
    };
    let named = "abc1234".to_owned();
    let since = Standing::Since {
        at,
        named: named.clone(),
    };
    let only = Standing::Only { at, named };
    assert!(offered(&pane, &Standing::Current) && offered(&pane, &since));
    assert!(!offered(&pane, &only));

    pane.open();
    pane.app.close_notes_list();
    pane.frame.stand(only);
    pane.frame.advance().expect("walk");
    for action in [Action::ToggleMenu, Action::ToggleNotesList] {
        pane.app.apply(action, &mut pane.frame, 0).expect("apply");
    }
    assert!(!pane.app.opens_notes(pane.frame.is_live()));
    assert!(
        pane.chrome().menu().is_some(),
        "the menu closed for nothing"
    );

    // One opened there with notes goes with the last of them.
    pane.app.outbox_mut().fill(four(), agents());
    pane.open();
    assert!(pane.app.notes_list_open());
    pane.app.outbox_mut().fill(Vec::new(), agents());
    pane.paint();
    assert!(!pane.app.notes_list_open(), "it says how to write one");
}

/// Turning the notes off in the list keeps the list, and its entry until it closes.
#[test]
fn notes_off_keeps_list() {
    pane!(pane, "notes-list-off", 80 x 16, Vec::new());
    pane.key(KeyCode::Down);
    assert!(pane.caret().contains("Show notes in the code"));
    assert_eq!(pane.key(KeyCode::Char(' ')), asked(Wish::Shown));
    let flip = |pane: &mut Pane| {
        let hide = Action::ToggleNotes;
        pane.app.apply(hide, &mut pane.frame, 0).expect("flip");
    };
    flip(&mut pane);
    assert!(pane.caret().trim_end().contains("  off  "));
    assert!(pane.paint()[0].contains("┌notes ▴┐"));
    flip(&mut pane);
    assert!(pane.caret().trim_end().contains("  on  "));
    flip(&mut pane);
    pane.app.close_notes_list();
    assert!(!pane.paint()[0].contains("notes"));
    pane.open();
    assert!(pane.app.notes_list_open(), "N no longer opens it");
}

/// Every key in the list with no notes: each does what the bottom edge says, and
/// none sends or removes.
#[test]
fn empty_keys() {
    pane!(pane, "notes-list-empty-keys", 80 x 16, Vec::new());
    for key in ['s', 'x'] {
        assert_eq!(pane.key(KeyCode::Char(key)), Routed::Taken);
    }
    let edge = |pane: &mut Pane| {
        let rows = pane.paint();
        rows.into_iter()
            .rfind(|row| row.contains("Esc"))
            .expect("an edge")
    };
    assert!(edge(&mut pane).contains(" ↑↓ move · Tab changes who · Esc close "));
    for key in [KeyCode::Char(' '), KeyCode::Enter, KeyCode::Tab] {
        pane.key(key);
        assert!(pane.paint().join("\n").contains("active last"), "{key:?}");
        assert_eq!(pane.key(KeyCode::Esc), Routed::Taken);
    }
    // The line that says how to write one is no stop.
    for said in ["Show notes in the code", "Send each note as I write it"] {
        pane.key(KeyCode::Down);
        assert!(pane.caret().contains(said));
        assert!(edge(&mut pane).contains(" ↑↓ move · Space change · Esc close "));
    }
    assert_eq!(pane.key(KeyCode::Char(' ')), asked(Wish::AutoSend));
    pane.key(KeyCode::Up);
    pane.key(KeyCode::Up);
    assert!(pane.caret().contains("No notes yet"));
    assert_eq!(pane.key(KeyCode::Esc), asked(Wish::Close));
}

#[test]
fn empty_clicks() {
    pane!(pane, "notes-list-empty-clicks", 80 x 16, Vec::new());
    let (x, y) = pane.find("Click a line number");
    assert_eq!(pane.click(x, y), Routed::Taken);
    assert!(pane.caret().contains("No notes yet"));
    let (x, y) = pane.find("Send each note");
    assert_eq!(pane.click(x, y), asked(Wish::AutoSend));
    for said in ["No notes yet", "auto: agent-1"] {
        let (x, y) = pane.find(said);
        assert_eq!(pane.click(x, y), Routed::Taken);
        let (x, y) = pane.find("agent-2");
        assert_eq!(pane.click(x, y), asked(Wish::Chose));
        assert_eq!(*pane.app.outbox().to(), To::Named("2".into()));
        assert!(pane.caret().contains("to agent-2 ▾"));
        pane.app.outbox_mut().choose(To::Auto);
    }
    assert_eq!(pane.click(0, 14), asked(Wish::Close));
}

/// The agent is in the same cells with notes and without.
#[test]
fn agent_stays_put() {
    for width in [80, 40] {
        pane!(pane, "notes-list-put", width x 24, Vec::new());
        let empty = pane.find("auto: agent-1 ▾");
        pane.app.outbox_mut().fill(four(), agents());
        assert_eq!(pane.find("auto: agent-1 ▾"), empty, "at {width}");
    }
}

/// With notes kept to send, the agent is chosen here too, and the box names it.
#[test]
fn held_notes_choose() {
    pane!(pane, "notes-list-empty-held", 80 x 24, Vec::new());
    pane.app
        .apply(Action::ToggleAutoSend, &mut pane.frame, 0)
        .expect("off");
    pane.find("auto: agent-1 ▾");
    assert!(pane.caret().contains("No notes yet"));
    assert_eq!(pane.key(KeyCode::Tab), Routed::Taken);
    assert!(pane.paint().join("\n").contains("agent-2"), "no agents");
    pane.app.outbox_mut().choose(To::Named("2".into()));
    pane.app.close_notes_list();
    pane.paint();
    assert_eq!(*pane.app.outbox().to(), To::Named("2".into()), "dropped");
    let row = pane.laid.diff.top + 2;
    let anchor = {
        let body = body_layout(pane.at, &pane.chrome(), FILES, FILES);
        let view = pane
            .app
            .view(&mut pane.frame, &mut pane.highlighter, &pane.history, body)
            .expect("view");
        let at = usize::from(row - pane.laid.diff.top);
        (at..).find_map(|at| view.anchor_at(at)).expect("a line")
    };
    pane.app.open_box(anchor, None);
    let open = pane.app.note_box().expect("a box").stand_in();
    assert_eq!(open.to.as_deref(), Some("agent-2"));
    assert_eq!(open.enter, vigia::Enter::Keeps, "sent with sending off");
}

/// With no agent and Claude Code not connected, the row leads to where it is.
#[test]
fn unconnected_points_at_menu() {
    for (width, said) in [
        (80, "connect Claude Code"),
        (40, "connect Claude Code"),
        (34, "connect"),
    ] {
        pane!(pane, "notes-list-connect", width x 16, Vec::new());
        let setup = |in_use| {
            let mut setup = vigia::setup::Setup::default();
            setup.in_use = in_use;
            setup
        };
        let asks = pane.app.ask_claude();
        pane.app.set_claude(asks, setup(true), None);
        assert!(pane.paint().join("\n").contains("agent-1"), "one is there");
        pane.app.outbox_mut().set_agents(Vec::new());
        let lead = pane.chrome().notes_list().map(|menu| menu.list.lead);
        assert_eq!(lead, Some(Lead::Connect), "drawn a frame late");
        pane.find(said);
        let hint = pane.paint().join("\n");
        assert!(hint.contains("· Space") && !hint.contains("Tab"), "{hint}");
        assert_eq!(pane.key(KeyCode::Tab), Routed::Taken);
        assert_eq!(pane.key(KeyCode::Char(' ')), asked(Wish::Connect));
        let (x, y) = pane.find(said);
        assert_eq!(pane.click(x, y), asked(Wish::Connect));
        let asks = pane.app.ask_claude();
        pane.app.set_claude(asks, setup(false), None);
        assert!(
            !pane.paint().join("\n").contains("connect"),
            "not in use here"
        );
        let asks = pane.app.ask_claude();
        pane.app.set_claude(asks, setup(true), None);
        pane.app.close_notes_list();
        pane.open();
        assert!(
            !pane.paint().join("\n").contains("connect"),
            "said before the agents were read"
        );
    }
}

#[test]
fn no_agent_still_opens() {
    pane!(pane, "notes-list-nobody", 80 x 16, Vec::new());
    pane.app.outbox_mut().set_agents(agents().split_off(2));
    pane.find("no agent here ▾");
    pane.key(KeyCode::Tab);
    pane.find("Elsewhere");
}

/// A press aimed at the first row before the first note came sends nothing.
#[test]
fn first_note_under_press() {
    pane!(pane, "notes-list-first", 80 x 16, Vec::new());
    let (x, y) = pane.find("No notes yet");
    let click = mouse(MouseEventKind::Down(MouseButton::Left), x, y);
    let (x, y) = pane.find("auto: ");
    let agent = mouse(MouseEventKind::Down(MouseButton::Left), x, y);
    let space = Event::Key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
    pane.app.outbox_mut().fill(four(), agents());
    for event in [click, agent, space] {
        let routed = pane
            .app
            .notes_list_event(&event, pane.laid.notes(), pane.now);
        assert_eq!(routed, Routed::Taken, "{event:?}");
    }
    assert!(!pane.paint().join("\n").contains("Elsewhere"), "it opened");
    assert_eq!(pane.key(KeyCode::Char(' ')), asked(Wish::Send));
}

/// A press aimed at what the last note took with it changes no setting and opens
/// nothing.
#[test]
fn last_note_under_press() {
    let gone = |pane: &mut Pane, aimed: &[(u16, u16)]| {
        let cells = pane.laid.notes();
        pane.app.outbox_mut().fill(Vec::new(), agents());
        for (x, y) in aimed {
            let click = mouse(MouseEventKind::Down(MouseButton::Left), *x, *y);
            let routed = pane.app.notes_list_event(&click, cells, pane.now);
            assert_eq!(routed, Routed::Taken, "at {x}, {y}");
        }
        assert!(!pane.paint().join("\n").contains("Elsewhere"), "it opened");
    };
    pane!(pane, "notes-list-last", 80 x 16, four());
    pane.key(KeyCode::Up);
    pane.key(KeyCode::Up);
    let aimed = [pane.find("Clear 4 notes"), pane.find("auto: ")];
    gone(&mut pane, &aimed);

    for notes in 1..=4 {
        let some = four().into_iter().take(notes).collect();
        pane!(pane, "notes-list-last-asked", 80 x 16, some);
        for _ in 0..notes + 2 {
            pane.key(KeyCode::Up);
        }
        pane.key(KeyCode::Down);
        assert!(pane.caret().contains("Clear"), "{}", pane.caret());
        pane.key(KeyCode::Enter);
        let aimed = [pane.find("Keep them"), pane.find("Clear them")];
        gone(&mut pane, &aimed);
    }
}

/// The question goes with the last note.
#[test]
fn question_ends_empty() {
    pane!(pane, "notes-list-asked");
    pane.key(KeyCode::Down);
    pane.key(KeyCode::Enter);
    pane.app.outbox_mut().fill(Vec::new(), agents());
    let drawn = pane.paint().join("\n");
    assert!(
        !drawn.contains("Keep them") && drawn.contains("No notes yet"),
        "{drawn}"
    );
    assert_eq!(pane.key(KeyCode::Esc), asked(Wish::Close));
}

/// One chosen with no notes is for the next one, whose box names it.
#[test]
fn choice_kept_for_next() {
    pane!(pane, "notes-list-next", 80 x 24, Vec::new());
    pane.app.outbox_mut().choose(To::Named("2".into()));
    pane.app.close_notes_list();
    pane.paint();
    let row = pane.laid.diff.top + 2;
    let anchor = {
        let body = body_layout(pane.at, &pane.chrome(), FILES, FILES);
        let view = pane
            .app
            .view(&mut pane.frame, &mut pane.highlighter, &pane.history, body)
            .expect("view");
        let at = usize::from(row - pane.laid.diff.top);
        (at..).find_map(|at| view.anchor_at(at)).expect("a line")
    };
    pane.app.open_box(anchor.clone(), None);
    let named = |pane: &Pane| {
        let open = pane.app.note_box().expect("a box");
        open.aim().map(|to| to.label.clone())
    };
    assert_eq!(named(&pane).as_deref(), Some("agent-2"));
    // Named though it is the only one here.
    pane.app.set_box_sessions(vec![vigia::Recipient {
        id: "2".into(),
        label: "agent-2".into(),
    }]);
    assert_eq!(named(&pane).as_deref(), Some("agent-2"));

    // It went on as another session, then that one ended.
    let mut left = agents();
    left[1].id = "2b".into();
    pane.app.outbox_mut().set_agents(left.clone());
    assert_eq!(pane.app.settle_choice(Some("2b".into()), true), None);
    assert_eq!(*pane.app.outbox().to(), To::Named("2b".into()));
    left.remove(1);
    pane.app.outbox_mut().set_agents(left);
    assert_eq!(
        pane.app.settle_choice(None, false),
        None,
        "not known to have ended"
    );
    assert_eq!(
        pane.app.settle_choice(None, true).as_deref(),
        Some("agent-2 ended; back to Auto")
    );
    assert_eq!(pane.app.settle_choice(None, true), None, "said twice");
    assert_eq!(*pane.app.outbox().to(), To::Auto);
}

/// A press in a list laid out again since it was drawn takes the drawn row.
#[test]
fn press_after_scroll() {
    let many = (1..=23)
        .map(|line| entry(&format!("n{line}"), "auth.rs", line, Post::Held))
        .collect();
    pane!(pane, "notes-list-press", 80 x 24, many);
    let (x, y) = pane.find("about n5 ");
    let mut cells = *pane.laid.notes().expect("the list is drawn");
    cells.layout.top += 2;
    let press = mouse(MouseEventKind::Down(MouseButton::Left), x, y);
    assert_eq!(
        pane.app.notes_list_event(&press, Some(&cells), pane.now),
        asked(Wish::Open("n5".into()))
    );
}

/// A note kept under a file's old name is drawn, so the list goes to it.
#[test]
fn renamed_note_reached() {
    let scratch = fixture("notes-list-renamed");
    scratch.commit_all("changed");
    let text = std::fs::read_to_string(scratch.root().join("src/auth.rs")).expect("read");
    scratch.write("src/login.rs", text.replace("new 20\n", "newer 20\n"));
    std::fs::remove_file(scratch.root().join("src/auth.rs")).expect("remove");
    scratch.git(&["add", "-N", "src/login.rs"]);
    let worktree = scratch.worktree();
    let held = vec![entry("a21", "auth.rs", 21, Post::Held)];
    let mut pane = Pane::new(&worktree, 80, 24).filled(held.clone());
    let files = pane.frame.files();
    assert!(
        files.len() == 1 && files[0].paths().count() == 2,
        "the fixture is not a rename: {files:?}"
    );
    let reached = pane.app.show_note(&held[0].note, &mut pane.frame);
    assert!(
        reached.expect("jump"),
        "a renamed file's note is not reached"
    );
}

/// The row says where the setting stands, and its word is what arrives.
#[test]
fn auto_send_row() {
    pane!(pane, "notes-list-auto-send");
    for _ in 0..9 {
        pane.key(KeyCode::Down);
    }
    assert!(pane.caret().trim_end().contains("  on  "));
    pane.app
        .apply(Action::ToggleAutoSend, &mut pane.frame, 0)
        .expect("flip");
    assert!(pane.caret().contains(" off  "));
    let chrome = pane.chrome();
    let body = body_layout(pane.at, &chrome, FILES, FILES);
    let view = pane
        .app
        .view(&mut pane.frame, &mut pane.highlighter, &pane.history, body)
        .expect("view");
    let cell = notes_list_cell(pane.at, &chrome, &view).expect("the word has no cells");
    let (_, y) = pane.find("Send each note");
    assert_eq!((cell.y, cell.width), (y, 3));

    pane!(narrow, "notes-list-auto-narrow", 34 x 20, four());
    narrow.find("Send as I write");
}

/// A note in each state, with the agent Send names, with another and with two
/// that have ended.
fn every_state() -> Vec<Entry> {
    let by = |id: &str, line: u32, session: &str, name: &str, status: Status, reply: bool| {
        let agent = Holder {
            session: session.to_owned(),
            name: name.to_owned(),
        };
        let mut made = entry(
            id,
            "cart.rs",
            line,
            Post::With {
                agent,
                ended: false,
            },
        );
        made.note.status = status;
        made.note.reply = reply.then(|| "done".to_owned());
        made
    };
    vec![
        entry("n1", "auth.rs", 5, Post::Held),
        by("n2", 20, "gone", "session 1a2b", Status::Open, false),
        by("n3", 18, "1", "agent-1", Status::Open, false),
        by("n4", 16, "1", "agent-1", Status::Seen, true),
        by("n5", 14, "2", "agent-2", Status::Open, false),
        by("n6", 12, "2", "agent-2", Status::Seen, false),
        by("n7", 10, "2", "agent-2", Status::Seen, true),
        by("n8", 8, "gone", "session 1a2b", Status::Seen, true),
    ]
}

/// The rows of notes of a list holding [`every_state`], `width` columns wide.
fn state_rows(width: u16) -> String {
    pane!(pane, "notes-list-states", width x 30, every_state());
    let gone = ["gone".to_owned()].into();
    pane.app.outbox_mut().set_ended(&gone);
    let drawn = pane.paint();
    let rows = drawn.iter().filter(|row| row.contains("about n"));
    rows.cloned().collect::<Vec<_>>().join("\n")
}

#[test]
fn states_drawn() {
    insta::assert_snapshot!(format!("{}\n\n{}", state_rows(80), state_rows(40)));
}

/// A note the agent closed stays listed while the pane draws it.
#[test]
fn resolved_row() {
    let scratch = fixture("list-resolved");
    let worktree = scratch.worktree();
    let mut entries = four();
    entries[3].note.status = Status::Resolved;
    entries[3].note.reply = Some("done".to_owned());
    let mut pane = Pane::new(&worktree, 80, 30).filled(entries);
    pane.open();
    let rows = pane.paint();
    let shown = rows.iter().find(|row| row.contains("about c2"));
    let shown = shown.expect("the resolved note is not listed");
    assert!(
        shown.contains("cart.rs:2") && shown.contains("resolved"),
        "{shown}"
    );
    assert!(
        rows.iter().any(|row| row.contains("Send 2 notes")),
        "{rows:#?}"
    );

    let (_, row) = pane.find("about c2");
    pane.app.outbox_mut().choose(To::Named("2".to_owned()));
    for _ in 0..5 {
        pane.key(KeyCode::Down);
    }
    let rows = pane.paint();
    assert!(rows[usize::from(row)].contains("▸ about c2"), "{rows:#?}");
    assert!(!rows.iter().any(|row| row.contains("s send")), "{rows:#?}");
    assert_eq!(pane.key(KeyCode::Char('s')), Routed::Taken, "it was sent");
    assert_eq!(
        pane.key(KeyCode::Char('x')),
        Routed::Wish(Wish::Remove("c2".to_owned()))
    );

    pane.app.outbox_mut().forget(&["c2".to_owned()]);
    let rows = pane.paint();
    assert!(
        !rows.iter().any(|row| row.contains("about c2")),
        "{rows:#?}"
    );
}

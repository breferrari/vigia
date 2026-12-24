//! A paste into the real binary, through a terminal that marks it as one.
//! `SPEC.md` §11.2 B21 and the takeover in §6.
#![cfg(unix)]

#[path = "pty/mod.rs"]
mod pty;
#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use std::fs::File;
use std::io::{Read, Write};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use vigia::{App, Glyphs, Pointing, Theme, body_layout, regions, render};
use vigia_core::{Highlighter, History, Standing, Store};

use support::{Scratch, TempDir, numbered_lines};

const PANE: Rect = Rect::new(0, 0, 100, 40);

/// What the pane writes when it asks for bracketed paste.
const ASKED: &str = "\x1b[?2004h";

/// The line the box opens under. One word: the terminal is sent no cell that
/// is already blank, so a space never shows in what it reads.
const EDITED: &str = "pinned_note_line";

fn fixture(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write("a.txt", numbered_lines(12));
    scratch.commit_all("baseline");
    scratch.edit_line("a.txt", 4, EDITED);
    scratch
}

/// The real binary on `scratch`, with nothing of the reader's around it.
fn pane(scratch: &Scratch, home: &TempDir) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vigia"));
    command
        .arg(scratch.root())
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env("TERM", "xterm-256color")
        .env("VIGIA_UPDATE", "off")
        .env("VIGIA_PICTURES", "halfblocks")
        .env_remove("TMUX");
    command
}

fn script() -> pty::Script<'static> {
    pty::Script {
        quiet: true,
        size: Some((PANE.width, PANE.height, 1000, 800)),
        ..pty::Script::default()
    }
}

/// Everything the terminal shows, read on a thread of its own.
fn reader(mut master: File) -> Arc<Mutex<Vec<u8>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let into = Arc::clone(&seen);
    std::thread::spawn(move || {
        let mut buffer = [0u8; 65536];
        while let Ok(read) = master.read(&mut buffer) {
            if read == 0 {
                return;
            }
            into.lock()
                .expect("seen")
                .extend_from_slice(&buffer[..read]);
        }
    });
    seen
}

/// Wait until the terminal has shown `needle`, failing after `limit`.
fn shown(seen: &Arc<Mutex<Vec<u8>>>, needle: &str, limit: Duration) {
    let until = Instant::now() + support::ceiling(limit);
    while Instant::now() < until {
        if String::from_utf8_lossy(&seen.lock().expect("seen")).contains(needle) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let seen = String::from_utf8_lossy(&seen.lock().expect("seen")).into_owned();
    let tail: String = seen
        .chars()
        .rev()
        .take(4000)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    panic!("the pane never wrote {needle:?}; it last wrote {tail:?}");
}

/// A paste, marked the way a terminal marks it for a program that asked.
fn paste(text: &str) -> Vec<u8> {
    format!("\x1b[200~{text}\x1b[201~").into_bytes()
}

/// A press and release of the left button at a cell, in SGR mouse reporting.
fn click(column: u16, row: u16) -> Vec<u8> {
    let (x, y) = (column + 1, row + 1);
    format!("\x1b[<0;{x};{y}M\x1b[<0;{x};{y}m").into_bytes()
}

/// A gutter cell on the row that draws `needle`, from the same pane drawn here.
fn gutter_cell(scratch: &Scratch, needle: &str) -> (u16, u16) {
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let files = frame.files().len();
    let mut app = App::past_first_paint();
    let (mut highlighter, history) = (Highlighter::eager(), History::new());
    let chrome = |app: &App| {
        app.chrome(
            "fixture",
            None,
            vigia::Stood {
                standing: &Standing::Current,
                now: 0,
            },
            Pointing::default(),
            Default::default(),
            "",
        )
    };
    let body = body_layout(PANE, &chrome(&app), files, files);
    let view = app
        .view(&mut frame, &mut highlighter, &history, body)
        .expect("view");
    let chrome = chrome(&app);
    let laid = regions(PANE, &chrome, &view);
    let mut buffer = Buffer::empty(PANE);
    render(
        &mut buffer,
        PANE,
        &view,
        &Theme::default(),
        Glyphs::default(),
        &chrome,
    );
    let row = (0..PANE.height)
        .find(|y| {
            (0..PANE.width)
                .map(|x| buffer[(x, *y)].symbol())
                .collect::<String>()
                .contains(needle)
        })
        .unwrap_or_else(|| panic!("no row draws {needle:?}"));
    (laid.diff.gutter.0 + 1, row)
}

/// The bodies of the notes the pane has written for `scratch`.
fn bodies(home: &TempDir, scratch: &Scratch) -> Vec<String> {
    let store =
        Store::open(&home.path().join("state/vigia"), scratch.root()).expect("open the store");
    store
        .list()
        .expect("list the store")
        .notes
        .into_iter()
        .map(|note| note.body)
        .collect()
}

#[test]
fn paste_runs_nothing() {
    let (scratch, home) = (fixture("paste-closed"), TempDir::new("paste-closed-home"));
    let (mut child, mut master) = pty::start(pane(&scratch, &home), &script());
    let seen = reader(master.try_clone().expect("the terminal's other end"));
    shown(&seen, ASKED, Duration::from_secs(20));
    master
        .write_all(&paste("q quit r rail 1 2 3 j k"))
        .expect("paste");
    assert!(
        child.exited_unread(Duration::from_secs(1)).is_none(),
        "the `q` in a paste quit the pane"
    );
    master.write_all(b"qq").expect("press q");
    assert!(
        child.exited_unread(Duration::from_secs(5)).is_some(),
        "a typed `q` did not quit the pane, so the paste left it in a state that proves nothing"
    );
}

#[test]
fn paste_after_esc() {
    // Both in one read, where crossterm takes the start of the paste for the Esc.
    let (scratch, home) = (fixture("paste-esc"), TempDir::new("paste-esc-home"));
    let (mut child, mut master) = pty::start(pane(&scratch, &home), &script());
    let seen = reader(master.try_clone().expect("the terminal's other end"));
    shown(&seen, ASKED, Duration::from_secs(20));
    shown(&seen, EDITED, Duration::from_secs(20));
    let mut bytes = b"\x1b".to_vec();
    // Longer than crossterm reads at a time, with a character across each cut.
    bytes.extend(paste(&"qq\rm q ─── ".repeat(200)));
    master.write_all(&bytes).expect("Esc and the paste");
    assert!(
        child.exited_unread(Duration::from_secs(1)).is_none(),
        "the `qq` in a paste quit the pane"
    );
    // On Linux a rest that was left unread is read with the next input.
    for _ in 0..4 {
        master.write_all(b"\x1b[<35;40;4M").expect("move the mouse");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        child.exited_unread(Duration::from_secs(1)).is_none(),
        "the rest of the paste acted once the mouse moved"
    );
    master.write_all(&paste("qq")).expect("a paste alone");
    assert!(
        child.exited_unread(Duration::from_secs(1)).is_none(),
        "the start of the next paste was lost, and the `qq` in it acted"
    );
    master.write_all(b"qq").expect("press q");
    assert!(
        child.exited_unread(Duration::from_secs(5)).is_some(),
        "a typed `q` did not quit the pane after the paste"
    );
}

#[test]
fn paste_stays_in_box() {
    let (scratch, home) = (fixture("paste-box"), TempDir::new("paste-box-home"));
    let (column, row) = gutter_cell(&scratch, EDITED);
    let (mut child, mut master) = pty::start(pane(&scratch, &home), &script());
    let seen = reader(master.try_clone().expect("the terminal's other end"));
    shown(&seen, EDITED, Duration::from_secs(20));
    // The box fades in a few letters at a time, so nothing it draws can be
    // waited on. The pane reads its input in order, so the paste reaches the box.
    master.write_all(&click(column, row)).expect("open the box");
    master
        .write_all(&paste("first_line\rsecond_line q"))
        .expect("paste");
    assert!(
        child.exited_unread(Duration::from_millis(500)).is_none(),
        "the paste reached the pane"
    );
    master.write_all(b"\r").expect("press Enter");
    let until = Instant::now() + support::ceiling(Duration::from_secs(5));
    while Instant::now() < until && bodies(&home, &scratch).is_empty() {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        bodies(&home, &scratch),
        ["first_line\nsecond_line q"],
        "Enter did not write the pasted note whole"
    );
}

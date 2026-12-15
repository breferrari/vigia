//! The worktree and history menus, opened by their keys in the real binary.
//! `SPEC.md` §11.1.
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

use support::{Scratch, TempDir};
use vigia_core::{Registration, Registry, Store};

/// A main worktree and a linked one beside it, each with a change of its own.
fn fixture(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write(".gitignore", "b/\n");
    scratch.write("a.txt", "first\n");
    scratch.commit_all("first");
    scratch.git(&["worktree", "add", "-q", "-b", "b", "b"]);
    scratch.write("a.txt", "alpha_edit\n");
    scratch.write("b/a.txt", "beta_edit\n");
    scratch.settled()
}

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

/// Wait until the pane writes `needle` after byte `from` of what it wrote.
fn shown_after(seen: &Arc<Mutex<Vec<u8>>>, from: usize, needle: &str) {
    let until = Instant::now() + support::ceiling(Duration::from_secs(10));
    while Instant::now() < until {
        let held = seen.lock().expect("seen");
        if String::from_utf8_lossy(&held[from.min(held.len())..]).contains(needle) {
            return;
        }
        drop(held);
        std::thread::sleep(Duration::from_millis(20));
    }
    let held = seen.lock().expect("seen");
    let tail = String::from_utf8_lossy(&held[from.min(held.len())..]).into_owned();
    panic!("the pane never wrote {needle:?}; after the keys it wrote {tail:?}");
}

fn written(seen: &Arc<Mutex<Vec<u8>>>) -> usize {
    seen.lock().expect("seen").len()
}

/// The worktree menu, open. `W` does nothing until the other worktrees are
/// listed, which can be after the first paint, so it is pressed again until
/// the menu shows.
fn menu(master: &mut File, seen: &Arc<Mutex<Vec<u8>>>) {
    let from = written(seen);
    let until = Instant::now() + support::ceiling(Duration::from_secs(10));
    while Instant::now() < until {
        master.write_all(b"W").expect("menu");
        let pressed = Instant::now();
        while pressed.elapsed() < Duration::from_secs(2) {
            let held = seen.lock().expect("seen");
            if String::from_utf8_lossy(&held[from.min(held.len())..]).contains("esc close") {
                return;
            }
            drop(held);
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    panic!("the worktree menu never opened");
}

/// The menu, the row under the pane's own, open. The own row is first, so
/// `↓` lands on the other whichever row the caret started on.
fn open_other(master: &mut File, seen: &Arc<Mutex<Vec<u8>>>) {
    menu(master, seen);
    master.write_all(b"\x1b[B").expect("down");
    std::thread::sleep(Duration::from_millis(100));
    master.write_all(b" ").expect("open");
}

/// The binary on `scratch` in a fresh terminal: the child, its keys, and what
/// it writes.
fn launched(scratch: &Scratch, home: &TempDir) -> (pty::Reaped, File, Arc<Mutex<Vec<u8>>>) {
    let script = pty::Script {
        quiet: true,
        size: Some((100, 30, 1000, 600)),
        ..pty::Script::default()
    };
    let (child, master) = pty::start(pane(scratch, home), &script);
    let keys = master.try_clone().expect("clone");
    (child, keys, reader(master))
}

/// `q`, and the pane leaves cleanly.
fn quit(child: &mut pty::Reaped, keys: &mut File) {
    keys.write_all(b"q").expect("quit");
    let status = child
        .exited_unread(support::ceiling(Duration::from_secs(10)))
        .expect("the pane did not quit");
    assert!(status.success(), "the pane quit with {status}");
}

#[test]
fn switch_round() {
    let scratch = fixture("switch-round");
    let home = TempDir::new("switch-round-home");
    let script = pty::Script {
        quiet: true,
        size: Some((100, 30, 1000, 600)),
        ..pty::Script::default()
    };
    let (mut child, master) = pty::start(pane(&scratch, &home), &script);
    let mut keys = master.try_clone().expect("clone");
    let seen = reader(master);
    shown_after(&seen, 0, "alpha_edit");

    let from = written(&seen);
    open_other(&mut keys, &seen);
    shown_after(&seen, from, "beta_edit");

    let from = written(&seen);
    open_other(&mut keys, &seen);
    shown_after(&seen, from, "alpha_edit");

    keys.write_all(b"q").expect("quit");
    let status = child
        .exited_unread(support::ceiling(Duration::from_secs(10)))
        .expect("the pane did not quit");
    assert!(status.success(), "the pane quit with {status}");
}

/// Wait until the pane writes any of `needles` after byte `from`.
fn any_after(seen: &Arc<Mutex<Vec<u8>>>, from: usize, needles: &[&str]) {
    let until = Instant::now() + support::ceiling(Duration::from_secs(10));
    while Instant::now() < until {
        let held = seen.lock().expect("seen");
        let text = String::from_utf8_lossy(&held[from.min(held.len())..]).into_owned();
        drop(held);
        if needles.iter().any(|needle| text.contains(needle)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the pane never wrote any of {needles:?}");
}

#[test]
fn removed_returns() {
    // The worktree the pane opened is removed: it goes back to the one it was
    // launched in, and says so.
    let scratch = fixture("switch-removed");
    let home = TempDir::new("switch-removed-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    shown_after(&seen, 0, "alpha_edit");

    let from = written(&seen);
    open_other(&mut keys, &seen);
    shown_after(&seen, from, "beta_edit");

    let from = written(&seen);
    scratch.git(&["worktree", "remove", "--force", "b"]);
    shown_after(&seen, from, "b was removed; back in");
    shown_after(&seen, from, "alpha_edit");
    quit(&mut child, &mut keys);
}

#[test]
fn home_unreachable() {
    // The worktree the pane opened is removed and the one it was launched in
    // cannot be opened: the pane stays and says why.
    let scratch = Scratch::new("switch-unreachable");
    let beside = TempDir::new("switch-unreachable-b");
    scratch.write("a.txt", "first\n");
    scratch.commit_all("first");
    let other = beside.path().join("b");
    scratch.git(&["worktree", "add", "-q", "-b", "b", &other.to_string_lossy()]);
    scratch.write("a.txt", "alpha_edit\n");
    std::fs::write(other.join("a.txt"), "beta_edit\n").expect("write");
    let home = TempDir::new("switch-unreachable-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    shown_after(&seen, 0, "alpha_edit");

    let from = written(&seen);
    open_other(&mut keys, &seen);
    shown_after(&seen, from, "beta_edit");

    let moved = scratch.root().with_extension("moved");
    std::fs::rename(scratch.root(), &moved).expect("move home");
    let from = written(&seen);
    std::fs::remove_dir_all(&other).expect("remove b");
    any_after(&seen, from, &["could not open", "can't open"]);
    let stayed = child.exited_unread(Duration::from_millis(500)).is_none();
    std::fs::rename(&moved, scratch.root()).expect("move home back");
    assert!(
        stayed,
        "the pane ended when neither worktree could be opened"
    );
    quit(&mut child, &mut keys);
}

#[test]
fn notes_stay_home() {
    // A note in the worktree the pane leaves is not drawn in the one it opens.
    let scratch = fixture("switch-notes");
    let home = TempDir::new("switch-notes-home");
    let store = Store::open(&home.path().join("state/vigia"), scratch.root()).expect("store");
    let mut note = support::note("n1", 1, "alpha_edit", "alpha_note_body");
    note.path = "a.txt".to_owned();
    store.put(&note).expect("put");
    let script = pty::Script {
        quiet: true,
        size: Some((100, 30, 1000, 600)),
        ..pty::Script::default()
    };
    let (mut child, master) = pty::start(pane(&scratch, &home), &script);
    let mut keys = master.try_clone().expect("clone");
    let seen = reader(master);
    shown_after(&seen, 0, "alpha_note_body");

    let from = written(&seen);
    open_other(&mut keys, &seen);
    shown_after(&seen, from, "beta_edit");
    std::thread::sleep(Duration::from_millis(1500));
    let after = String::from_utf8_lossy(&seen.lock().expect("seen")[from..]).into_owned();
    assert!(
        !after.contains("alpha_note_body"),
        "a note of the worktree the pane left was drawn in the one it opened"
    );

    keys.write_all(b"q").expect("quit");
    let status = child
        .exited_unread(support::ceiling(Duration::from_secs(10)))
        .expect("the pane did not quit");
    assert!(status.success(), "the pane quit with {status}");
}

#[test]
fn keys_after_open() {
    // A key typed with the one that opens a worktree is not lost.
    let scratch = fixture("switch-keys");
    let home = TempDir::new("switch-keys-home");
    let script = pty::Script {
        quiet: true,
        size: Some((100, 30, 1000, 600)),
        ..pty::Script::default()
    };
    let (mut child, master) = pty::start(pane(&scratch, &home), &script);
    let mut keys = master.try_clone().expect("clone");
    let seen = reader(master);
    shown_after(&seen, 0, "alpha_edit");

    menu(&mut keys, &seen);
    keys.write_all(b"\x1b[B").expect("down");
    std::thread::sleep(Duration::from_millis(100));
    keys.write_all(b" q").expect("open and quit");
    let status = child
        .exited_unread(support::ceiling(Duration::from_secs(10)))
        .expect("the key typed after Space was lost");
    assert!(status.success(), "the pane quit with {status}");
}

/// Commits `commit_01` up to `count` on a branch off `main`, and an edit.
fn branched(name: &str, count: usize) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write("a.txt", "first\n");
    scratch.commit_all("first");
    scratch.git(&["branch", "-M", "main"]);
    scratch.git(&["checkout", "-q", "-b", "work"]);
    for nth in 1..=count {
        scratch.write("a.txt", format!("{nth}\n"));
        scratch.commit_all(&format!("commit_{nth:02}"));
    }
    scratch.write("a.txt", "edited_line\n");
    scratch.settled()
}

/// What the pane on `scratch` writes when `B` opens the history menu and no
/// other key is pressed, once it holds `needle`.
fn history(scratch: &Scratch, home: &TempDir, needle: &str) -> String {
    let (mut child, mut keys, seen) = launched(scratch, home);
    shown_after(&seen, 0, "edited_line");
    let from = written(&seen);
    keys.write_all(b"B").expect("open the menu");
    shown_after(&seen, from, needle);
    shown_after(&seen, from, "close");
    let held = seen.lock().expect("seen")[from..].to_vec();
    quit(&mut child, &mut keys);
    String::from_utf8_lossy(&held).into_owned()
}

#[test]
fn history_opens_whole() {
    let scratch = branched("history-whole", 6);
    let home = TempDir::new("history-whole-home");
    let drawn = history(&scratch, &home, "began");
    for nth in 1..=6 {
        assert!(
            drawn.contains(&format!("commit_{nth:02}")),
            "commit {nth} of 6 is missing above where the branch began: {drawn:?}"
        );
    }
}

#[test]
fn long_history_fills_pane() {
    let scratch = branched("history-long", 60);
    let home = TempDir::new("history-long-home");
    let drawn = history(&scratch, &home, "commit_60");
    let commits = (1..=60)
        .filter(|nth| drawn.contains(&format!("commit_{nth:02}")))
        .count();
    // The header, the footer, the box's frame and the now row take the rest.
    assert!(
        (18..30).contains(&commits),
        "{commits} of 60 commits were drawn in 30 rows: {drawn:?}"
    );
    assert!(
        !drawn.contains("began"),
        "the menu says where the branch began with commits still to come: {drawn:?}"
    );
}

/// An agent's session registered in `worktree`, and the messages it was sent.
struct Agent {
    said: Arc<Mutex<Vec<String>>>,
    socket: std::path::PathBuf,
}

impl Agent {
    fn new(state: &std::path::Path, worktree: &std::path::Path, session: &str) -> Self {
        // Short, because a socket's address holds about a hundred bytes.
        let socket = std::path::PathBuf::from("/tmp")
            .join(format!("vigia-{}-{session}.sock", std::process::id()));
        let _ = std::fs::remove_file(&socket);
        let listener = std::os::unix::net::UnixListener::bind(&socket).expect("bind");
        Registry::open(state, worktree)
            .expect("registry")
            .put(&Registration {
                session: session.to_owned(),
                socket: socket.to_string_lossy().into_owned(),
                token: "t".to_owned(),
                written: std::time::SystemTime::now(),
            })
            .expect("register");
        let said = Arc::new(Mutex::new(Vec::new()));
        let into = Arc::clone(&said);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut text = String::new();
                let _ = stream.expect("stream").read_to_string(&mut text);
                if text.contains("_note_body") {
                    into.lock().expect("said").push(text);
                }
            }
        });
        Self { said, socket }
    }

    fn messages(&self) -> Vec<String> {
        self.said.lock().expect("said").clone()
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket);
    }
}

fn held(store: &Store, id: &str, body: &str) {
    let mut note = support::note(id, 1, "edit", body);
    note.path = "a.txt".to_owned();
    store.hold(&note).expect("hold");
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let until = Instant::now() + support::ceiling(Duration::from_secs(10));
    while !done() {
        assert!(Instant::now() < until, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn closed_list_sends() {
    // Two presses in one write, with the list closed: one message.
    let scratch = fixture("send-closed");
    let home = TempDir::new("send-closed-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    held(&store, "n1", "alpha_note_body");
    let agent = Agent::new(&state, scratch.root(), "sc");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    shown_after(&seen, 0, "alpha_note_body");

    keys.write_all(b"SS").expect("send");
    wait_for("one press never sent the note", || {
        !agent.messages().is_empty()
    });
    std::thread::sleep(Duration::from_millis(1000));
    assert_eq!(agent.messages().len(), 1, "sent twice");
    let holder = store.holder("n1").expect("holder").expect("no agent");
    assert_eq!(holder.session, "sc");
    assert!(store.list().expect("list").held.is_empty(), "still held");

    quit(&mut child, &mut keys);
}

#[test]
fn switch_drops_send() {
    // `S` and then the key that changes worktree, in one write.
    let scratch = fixture("send-switch");
    let home = TempDir::new("send-switch-home");
    let state = home.path().join("state/vigia");
    let linked = scratch.root().join("b");
    let alpha = Store::open(&state, scratch.root()).expect("store");
    let beta = Store::open(&state, &linked).expect("store");
    held(&alpha, "n1", "alpha_note_body");
    held(&beta, "n2", "beta_note_body");
    let main = Agent::new(&state, scratch.root(), "sa");
    let other = Agent::new(&state, &linked, "sb");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    shown_after(&seen, 0, "alpha_note_body");
    let from = written(&seen);
    open_other(&mut keys, &seen);
    shown_after(&seen, from, "beta_note_body");

    let from = written(&seen);
    keys.write_all(b"S-").expect("send and leave");
    shown_after(&seen, from, "alpha_note_body");
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(main.messages(), [""; 0], "sent in the worktree it opened");
    assert_eq!(alpha.list().expect("list").held.len(), 1);
    assert!(other.messages().len() <= 1, "sent twice");
    assert!(
        other.messages().iter().all(|it| it.contains("beta_note")),
        "{:?}",
        other.messages()
    );

    // A later press still sends.
    keys.write_all(b"S").expect("send");
    wait_for("the next press never sent", || main.messages().len() == 1);
    quit(&mut child, &mut keys);
}

/// The rows on screen: what the pane wrote, put where it moved the cursor. An
/// effect writes a line a few cells at a time, so the line is never one string.
fn screen(seen: &Arc<Mutex<Vec<u8>>>) -> Vec<String> {
    let text = String::from_utf8_lossy(&seen.lock().expect("seen")).into_owned();
    let mut rows = vec![vec![' '; 100]; 30];
    let (mut y, mut x) = (0, 0);
    let mut rest = text.chars();
    while let Some(c) = rest.next() {
        if c != '\x1b' {
            if let Some(cell) = rows.get_mut(y).and_then(|row| row.get_mut(x)) {
                *cell = c;
            }
            x += 1;
            continue;
        }
        match rest.next() {
            Some('[') => {
                let mut held = String::new();
                let end = rest.by_ref().find(|c| {
                    held.push(*c);
                    c.is_ascii_alphabetic()
                });
                if end == Some('H') {
                    let mut at = held.trim_end_matches('H').split(';');
                    let mut next = || at.next().and_then(|n| n.parse().ok()).unwrap_or(1usize);
                    (y, x) = (next() - 1, next() - 1);
                }
            }
            // A link, which ends in `\x1b\`.
            Some(']') => {
                rest.by_ref().find(|c| *c == '\\');
            }
            _ => {}
        }
    }
    rows.into_iter()
        .map(|row| row.into_iter().collect())
        .collect()
}

/// Wait until a row of the screen holds `needle`, and say which, from one.
fn on_screen(seen: &Arc<Mutex<Vec<u8>>>, needle: &str) -> usize {
    let at = || screen(seen).iter().position(|row| row.contains(needle));
    wait_for(needle, || at().is_some());
    at().expect("gone again") + 1
}

#[test]
fn kept_until_sent() {
    // With `auto-send` off Enter sends nothing to either agent, and Send then
    // sends the note once.
    let scratch = fixture("hold-setting");
    let home = TempDir::new("hold-setting-home");
    let config = home.path().join(".config/vigia");
    std::fs::create_dir_all(&config).expect("config folder");
    std::fs::write(config.join("config"), "auto-send = off\n").expect("config");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    let agents = ["ha", "hb"].map(|id| Agent::new(&state, scratch.root(), id));
    let sent = || -> usize { agents.iter().map(|agent| agent.messages().len()).sum() };
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    let row = on_screen(&seen, "alpha_edit");
    let click = format!("\x1b[<0;3;{row}M\x1b[<0;3;{row}m");
    keys.write_all(click.as_bytes()).expect("click");
    on_screen(&seen, "Enter keeps it to send");
    keys.write_all(b"alpha_note_body\r").expect("write");
    wait_for("the note was never kept", || {
        store.list().expect("list").held.len() == 1
    });
    on_screen(&seen, "1 to send");
    std::thread::sleep(Duration::from_millis(1000));
    assert_eq!(sent(), 0, "a kept note went out");
    assert!(store.list().expect("list").notes.is_empty());

    keys.write_all(b"N").expect("list");
    on_screen(&seen, "auto: ");
    keys.write_all(b"\r").expect("send");
    wait_for("Send sent nothing", || sent() > 0);
    std::thread::sleep(Duration::from_millis(1000));
    assert_eq!(sent(), 1, "sent more than once");
    let listing = store.list().expect("list");
    assert!(listing.held.is_empty(), "still held");
    assert_eq!(listing.holders.len(), 1, "not with one agent");
    quit(&mut child, &mut keys);
}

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

use support::{Scratch, Shell, TempDir};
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
    pane_at(scratch.root(), home)
}

fn pane_at(root: &std::path::Path, home: &TempDir) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vigia"));
    command
        // As a reader starts it. Linux tells a watch of its folder's end only
        // once no process works in it.
        .arg(".")
        .current_dir(root)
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

/// Wait until the pane draws `needle` after byte `from` of what it wrote.
fn shown_after(seen: &Arc<Mutex<Vec<u8>>>, from: usize, needle: &str) {
    let until = Instant::now() + support::ceiling(Duration::from_secs(10));
    while !drew(seen, from, needle) {
        assert!(
            Instant::now() < until,
            "the pane never drew {needle:?}; it shows:\n{}",
            screen(seen).join("\n")
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether a row held `needle` at any time after byte `from`, with at least
/// one of its cells written after it. A frame writes only the cells that
/// changed, so the bytes of a message drawn over another can lack its words.
fn drew(seen: &Arc<Mutex<Vec<u8>>>, from: usize, needle: &str) -> bool {
    let needle: Vec<char> = needle.chars().collect();
    let mut found = false;
    replay(seen, |row| {
        found = found
            || row.windows(needle.len()).any(|cells| {
                cells.iter().map(|(c, _)| c).eq(&needle) && cells.iter().any(|(_, at)| *at >= from)
            });
    });
    found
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
            if drew(seen, from, "esc close") {
                return;
            }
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
    started(pane(scratch, home))
}

fn started(command: Command) -> (pty::Reaped, File, Arc<Mutex<Vec<u8>>>) {
    let script = pty::Script {
        quiet: true,
        size: Some((100, 30, 1000, 600)),
        ..pty::Script::default()
    };
    let (child, master) = pty::start(command, &script);
    let keys = master.try_clone().expect("clone");
    (child, keys, reader(master))
}

/// `q` twice, and the pane leaves cleanly.
fn quit(child: &mut pty::Reaped, keys: &mut File) {
    keys.write_all(b"qq").expect("quit");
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

    keys.write_all(b"qq").expect("quit");
    let status = child
        .exited_unread(support::ceiling(Duration::from_secs(10)))
        .expect("the pane did not quit");
    assert!(status.success(), "the pane quit with {status}");
}

/// Write `file` until the pane draws what is in it, so its watch is armed.
fn watched(seen: &Arc<Mutex<Vec<u8>>>, file: &std::path::Path) {
    let from = written(seen);
    let until = Instant::now() + support::ceiling(Duration::from_secs(10));
    for round in 0.. {
        assert!(Instant::now() < until, "the watch never armed");
        std::fs::write(file, format!("watched_{round}\n")).expect("write");
        let wrote = Instant::now();
        while wrote.elapsed() < Duration::from_millis(500) {
            if drew(seen, from, "watched_") {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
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

    // A removal while the watch arms can go unheard.
    watched(&seen, &scratch.root().join("b/a.txt"));

    let from = written(&seen);
    scratch.git(&["worktree", "remove", "--force", "b"]);
    shown_after(&seen, from, "b was removed; back in");
    shown_after(&seen, from, "alpha_edit");
    quit(&mut child, &mut keys);
}

#[test]
fn deleted_folder_returns() {
    // The folder goes without git being told, so a walk still succeeds and
    // finds every file deleted.
    let scratch = fixture("switch-deleted");
    let home = TempDir::new("switch-deleted-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    shown_after(&seen, 0, "alpha_edit");

    let from = written(&seen);
    open_other(&mut keys, &seen);
    shown_after(&seen, from, "beta_edit");
    let other = scratch.root().join("b");
    watched(&seen, &other.join("a.txt"));

    let from = written(&seen);
    std::fs::remove_dir_all(&other).expect("remove b");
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

    // A watch that arms on a home already moved says it is not watching, and
    // never hears of the removal.
    watched(&seen, &other.join("a.txt"));

    let moved = scratch.root().with_extension("moved");
    std::fs::rename(scratch.root(), &moved).expect("move home");
    let from = written(&seen);
    std::fs::remove_dir_all(&other).expect("remove b");
    let name = scratch.root().file_name().expect("name").to_string_lossy();
    let why = format!("open {name}");
    shown_after(&seen, from, &why);
    // A change after that fails another walk, whose error must not replace it.
    // macOS hears of the folder made again, and Linux of the branch.
    std::fs::create_dir(&other).expect("make b again");
    std::thread::sleep(Duration::from_millis(300));
    std::fs::remove_dir(&other).expect("remove b again");
    std::fs::copy(
        moved.join(".git/refs/heads/b"),
        moved.join(".git/refs/heads/new"),
    )
    .expect("branch");
    let stayed = child.exited_unread(Duration::from_millis(1000)).is_none();
    on_screen(&seen, &why);
    assert!(
        stayed,
        "the pane ended when neither worktree could be opened"
    );

    // Home is back: that, or on macOS the next change, takes the pane there.
    let from = written(&seen);
    std::fs::rename(&moved, scratch.root()).expect("move home back");
    scratch.git(&["branch", "newer"]);
    shown_after(&seen, from, &format!("back in {name}"));
    shown_after(&seen, from, "alpha_edit");
    quit(&mut child, &mut keys);
}

/// The mode word, drawn where the worktree's watch ends with its folder.
const UNWATCHED: Option<&str> = if cfg!(target_os = "macos") {
    None
} else {
    Some("not watching")
};

/// Remove the folder `tree` and make it again with its `.git` file and `text`.
fn remake(tree: &std::path::Path, text: &str) {
    let link = std::fs::read(tree.join(".git")).expect("link");
    std::fs::remove_dir_all(tree).expect("remove");
    std::fs::create_dir(tree).expect("make");
    std::fs::write(tree.join(".git"), link).expect("link");
    std::fs::write(tree.join("a.txt"), text).expect("write");
}

#[test]
fn remade_worktree_watched() {
    // Removed and made again at once, twice: the pane hears of a file made
    // afterwards. It was launched there, so it cannot go home in between.
    let scratch = fixture("switch-remade");
    let home = TempDir::new("switch-remade-home");
    let tree = scratch.root().join("b");
    let (mut child, mut keys, seen) = started(pane_at(&tree, &home));
    shown_after(&seen, 0, "beta_edit");
    watched(&seen, &tree.join("a.txt"));

    for (round, name) in [("one", "fresh_1"), ("two", "fresh_2")] {
        let _shell = Shell::in_folder(&tree);
        let text = format!("remade_{round}");
        let from = written(&seen);
        remake(&tree, &format!("{text}\n"));
        shown_after(&seen, from, &text);
        // Past the walk that the new watch asks for.
        std::thread::sleep(Duration::from_millis(1000));
        std::fs::write(tree.join(name), "x\n").expect("write");
        shown_after(&seen, from, name);
    }
    quit(&mut child, &mut keys);
}

#[test]
fn unwatched_goes_home() {
    // The watch ends and no other can arm, since git no longer knows the
    // worktree. The pane says so, and still goes home when the folder goes.
    let scratch = fixture("switch-unwatched");
    let home = TempDir::new("switch-unwatched-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    shown_after(&seen, 0, "alpha_edit");
    let from = written(&seen);
    open_other(&mut keys, &seen);
    shown_after(&seen, from, "beta_edit");
    let tree = scratch.root().join("b");
    watched(&seen, &tree.join("a.txt"));

    let from = written(&seen);
    let known = scratch.root().join(".git/worktrees/b");
    std::fs::rename(&known, scratch.root().join(".git/b.off")).expect("forget");
    if let Some(word) = UNWATCHED {
        shown_after(&seen, from, word);
    }
    std::fs::remove_dir_all(&tree).expect("remove b");
    shown_after(&seen, from, "b was removed; back in");
    shown_after(&seen, from, "alpha_edit");
    quit(&mut child, &mut keys);
}

/// The opened worktree's watch cannot arm at all: its git dir holds a folder
/// that inotify may not watch. The pane still hears the worktree go.
#[cfg(target_os = "linux")]
#[test]
fn unarmed_goes_home() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = fixture("switch-unarmed");
    let home = TempDir::new("switch-unarmed-home");
    let closed = scratch.root().join(".git/worktrees/b/info");
    std::fs::create_dir(&closed).expect("info");
    let mode = |bits| std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(bits));
    mode(0o000).expect("close");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    shown_after(&seen, 0, "alpha_edit");
    let from = written(&seen);
    open_other(&mut keys, &seen);
    shown_after(&seen, from, "beta_edit");
    shown_after(&seen, from, "not watching");

    // Past the one retry.
    std::thread::sleep(Duration::from_millis(500));
    std::fs::remove_dir_all(scratch.root().join("b")).expect("remove b");
    shown_after(&seen, from, "b was removed; back in");
    mode(0o755).expect("open");
    quit(&mut child, &mut keys);
}

#[test]
fn launch_folder_returns() {
    // The worktree the pane was launched in goes and comes back later. There is
    // no other to go to, so the pane says that it is not watching until then.
    let scratch = fixture("switch-returns");
    let home = TempDir::new("switch-returns-home");
    let tree = scratch.root().join("b");
    let (mut child, mut keys, seen) = started(pane_at(&tree, &home));
    shown_after(&seen, 0, "beta_edit");
    watched(&seen, &tree.join("a.txt"));

    let from = written(&seen);
    let away = scratch.root().join("b.away");
    std::fs::rename(&tree, &away).expect("move away");
    if let Some(word) = UNWATCHED {
        shown_after(&seen, from, word);
    }
    std::thread::sleep(Duration::from_millis(500));
    let from = written(&seen);
    std::fs::write(away.join("a.txt"), "returned_edit\n").expect("write");
    std::fs::rename(&away, &tree).expect("move back");
    shown_after(&seen, from, "returned_edit");
    std::thread::sleep(Duration::from_millis(1000));
    std::fs::write(tree.join("fresh_1"), "x\n").expect("write");
    shown_after(&seen, from, "fresh_1");
    assert!(
        !screen(&seen).join("\n").contains("not watching"),
        "the pane watches again and does not say so:\n{}",
        screen(&seen).join("\n")
    );
    quit(&mut child, &mut keys);
}

#[test]
fn git_dir_returns() {
    // Only the git dir goes and comes back, which nothing in the folder tells.
    let scratch = fixture("switch-git-dir");
    let home = TempDir::new("switch-git-dir-home");
    let tree = scratch.root().join("b");
    let (mut child, mut keys, seen) = started(pane_at(&tree, &home));
    shown_after(&seen, 0, "beta_edit");
    watched(&seen, &tree.join("a.txt"));

    let known = scratch.root().join(".git/worktrees/b");
    let away = scratch.root().join(".git/b.off");
    let from = written(&seen);
    std::fs::rename(&known, &away).expect("forget");
    if let Some(word) = UNWATCHED {
        shown_after(&seen, from, word);
    }
    std::thread::sleep(Duration::from_millis(500));
    std::fs::rename(&away, &known).expect("know it again");
    std::thread::sleep(Duration::from_millis(1000));
    std::fs::write(tree.join("fresh_1"), "x\n").expect("write");
    shown_after(&seen, from, "fresh_1");
    quit(&mut child, &mut keys);
}

#[test]
fn slow_remake_watched() {
    // The launch worktree made again step by step, as git does it: the folder
    // is there for a while before it is a worktree.
    let scratch = fixture("switch-slow");
    let home = TempDir::new("switch-slow-home");
    let tree = scratch.root().join("b");
    let (mut child, mut keys, seen) = started(pane_at(&tree, &home));
    shown_after(&seen, 0, "beta_edit");
    watched(&seen, &tree.join("a.txt"));

    let link = std::fs::read(tree.join(".git")).expect("link");
    let from = written(&seen);
    std::fs::remove_dir_all(&tree).expect("remove");
    std::fs::create_dir(&tree).expect("make");
    if let Some(word) = UNWATCHED {
        shown_after(&seen, from, word);
    }
    std::thread::sleep(Duration::from_millis(1000));
    let from = written(&seen);
    std::fs::write(tree.join(".git"), link).expect("link");
    std::fs::write(tree.join("a.txt"), "slow_edit\n").expect("write");
    shown_after(&seen, from, "slow_edit");
    std::thread::sleep(Duration::from_millis(1000));
    std::fs::write(tree.join("fresh_1"), "x\n").expect("write");
    shown_after(&seen, from, "fresh_1");
    quit(&mut child, &mut keys);
}

#[test]
fn both_folders_moved() {
    // Two worktrees of a repository kept elsewhere, both moved: a walk would
    // pass, and the pane still says that it cannot go home.
    let source = Scratch::new("switch-both");
    source.write("a.txt", "first\n");
    source.commit_all("first");
    let beside = TempDir::new("switch-both-trees");
    let bare = beside.path().join("bare").to_string_lossy().into_owned();
    source.git(&["clone", "-q", "--bare", ".", &bare]);
    let [here, other] = ["a", "b"].map(|name| {
        let tree = beside.path().join(name);
        let path = tree.to_string_lossy();
        source.git(&["-C", &bare, "worktree", "add", "-q", "-b", name, &path]);
        std::fs::write(tree.join("a.txt"), format!("edit_{name}\n")).expect("write");
        tree
    });
    let home = TempDir::new("switch-both-home");
    let (mut child, mut keys, seen) = started(pane_at(&here, &home));
    shown_after(&seen, 0, "edit_a");

    let from = written(&seen);
    open_other(&mut keys, &seen);
    shown_after(&seen, from, "edit_b");
    watched(&seen, &other.join("a.txt"));

    let from = written(&seen);
    // Moved rather than deleted, so no walk runs with half of it gone.
    for tree in [&here, &other] {
        std::fs::rename(tree, tree.with_extension("moved")).expect("move");
    }
    shown_after(&seen, from, "open a");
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
    assert!(
        !drew(&seen, from, "alpha_note_body"),
        "a note of the worktree the pane left was drawn in the one it opened"
    );

    keys.write_all(b"qq").expect("quit");
    let status = child
        .exited_unread(support::ceiling(Duration::from_secs(10)))
        .expect("the pane did not quit");
    assert!(status.success(), "the pane quit with {status}");
}

/// A pane on `scratch` that draws `body_1` and `body_2`, two notes of the store,
/// the second written once the pane was up, so the store's watch is armed.
fn with_notes(
    scratch: &Scratch,
    home: &TempDir,
) -> (pty::Reaped, File, Arc<Mutex<Vec<u8>>>, Store) {
    let store = Store::open(&home.path().join("state/vigia"), scratch.root()).expect("store");
    store.put(&noted("n1", "body_1")).expect("put");
    let (child, keys, seen) = launched(scratch, home);
    shown_after(&seen, 0, "body_1");
    // Past the arming, which follows the first paint.
    std::thread::sleep(Duration::from_millis(1000));
    store.put(&noted("n2", "body_2")).expect("put");
    shown_after(&seen, 0, "body_2");
    (child, keys, seen, store)
}

fn noted(id: &str, body: &str) -> vigia_core::Note {
    let mut note = support::note(id, 1, "alpha_edit", body);
    note.path = "a.txt".to_owned();
    note
}

/// An agent's answer to `n1`, whose file is there.
fn answered(store: &Store) {
    let changed = store
        .change_as("n1", "agent", |note| {
            note.reply = Some("answer_1".to_owned())
        })
        .expect("answer");
    assert!(matches!(changed, vigia_core::Changed::Done(_)));
}

#[test]
fn remade_store_answers() {
    // The store's folder goes and another process makes it again.
    let scratch = fixture("switch-remade-store");
    let home = TempDir::new("switch-remade-store-home");
    let (mut child, mut keys, seen, store) = with_notes(&scratch, &home);
    let from = written(&seen);
    std::fs::remove_dir_all(store.dir()).expect("remove");
    store.put(&noted("n1", "body_3")).expect("make again");
    shown_after(&seen, from, "body_3");
    std::thread::sleep(Duration::from_millis(500));
    answered(&store);
    shown_after(&seen, from, "answer_1");
    quit(&mut child, &mut keys);
}

#[test]
fn remade_state_answers() {
    // The whole state folder goes, with every store in it.
    let scratch = fixture("switch-remade-state");
    let home = TempDir::new("switch-remade-state-home");
    let (mut child, mut keys, seen, store) = with_notes(&scratch, &home);
    std::fs::remove_dir_all(store.dir().parent().expect("state")).expect("remove");
    std::thread::sleep(Duration::from_millis(500));
    let from = written(&seen);
    store.put(&noted("n1", "body_3")).expect("make again");
    shown_after(&seen, from, "body_3");
    std::thread::sleep(Duration::from_millis(500));
    answered(&store);
    shown_after(&seen, from, "answer_1");
    assert!(
        !drew(&seen, 0, "not watching"),
        "the pane still hears of its notes and says otherwise"
    );
    quit(&mut child, &mut keys);
}

#[test]
fn unwatched_store_said() {
    // Nothing left to wait on: the folder above the state folder went too.
    let scratch = fixture("switch-unwatched-store");
    let home = TempDir::new("switch-unwatched-store-home");
    let (mut child, mut keys, seen, _store) = with_notes(&scratch, &home);
    let from = written(&seen);
    std::fs::rename(home.path().join("state"), home.path().join("moved")).expect("move away");
    shown_after(&seen, from, "not watching the notes");
    // Beside the open list the footer still says it.
    keys.write_all(b"N").expect("N");
    on_screen(&seen, "Show notes in the code");
    std::thread::sleep(Duration::from_millis(500));
    on_screen(&seen, "not watching the notes");
    quit(&mut child, &mut keys);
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
    keys.write_all(b" qq").expect("open and quit");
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

/// What the pane on `scratch` shows when `B` opens the history menu and no
/// other key is pressed, once it holds `needle`.
fn history(scratch: &Scratch, home: &TempDir, needle: &str) -> String {
    let (mut child, mut keys, seen) = launched(scratch, home);
    shown_after(&seen, 0, "edited_line");
    let from = written(&seen);
    keys.write_all(b"B").expect("open the menu");
    shown_after(&seen, from, needle);
    shown_after(&seen, from, "close");
    let drawn = screen(&seen).join("\n");
    quit(&mut child, &mut keys);
    drawn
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
    support::wait_for("one press never sent the note", || {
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
    support::wait_for("the next press never sent", || main.messages().len() == 1);
    quit(&mut child, &mut keys);
}

/// The rows on screen now.
fn screen(seen: &Arc<Mutex<Vec<u8>>>) -> Vec<String> {
    replay(seen, |_| ())
        .into_iter()
        .map(|row| row.into_iter().map(|(c, _)| c).collect())
        .collect()
}

/// A character on screen, and the byte of the output that wrote it.
type Cell = (char, usize);

/// Put what the pane wrote where it moved the cursor, and give `wrote` each
/// row as a run of cells in it ends. An effect writes a line a few cells at a
/// time, so the line is never one string.
fn replay(seen: &Arc<Mutex<Vec<u8>>>, mut wrote: impl FnMut(&[Cell])) -> Vec<Vec<Cell>> {
    let text = String::from_utf8_lossy(&seen.lock().expect("seen")).into_owned();
    let mut rows = vec![vec![(' ', 0); 100]; 30];
    let (mut y, mut x) = (0, 0);
    let mut fresh = false;
    let mut rest = text.char_indices();
    while let Some((at, c)) = rest.next() {
        if c != '\x1b' {
            if let Some(cell) = rows.get_mut(y).and_then(|row| row.get_mut(x)) {
                *cell = (c, at);
                fresh = true;
            }
            x += 1;
            continue;
        }
        if std::mem::take(&mut fresh) {
            wrote(&rows[y]);
        }
        match rest.next() {
            Some((_, '[')) => {
                let mut held = String::new();
                let end = rest.by_ref().map(|(_, c)| c).find(|c| {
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
            Some((_, ']')) => {
                rest.by_ref().find(|(_, c)| *c == '\\');
            }
            _ => {}
        }
    }
    if fresh {
        wrote(&rows[y]);
    }
    rows
}

/// Wait until a row of the screen holds `needle`, and say which, from one.
fn on_screen(seen: &Arc<Mutex<Vec<u8>>>, needle: &str) -> usize {
    let at = || screen(seen).iter().position(|row| row.contains(needle));
    let until = Instant::now() + support::ceiling(Duration::from_secs(10));
    while at().is_none() {
        let late = Instant::now() >= until;
        assert!(!late, "no {needle:?} on:\n{}", screen(seen).join("\n"));
        std::thread::sleep(Duration::from_millis(20));
    }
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
    support::wait_for("the note was never kept", || {
        store.list().expect("list").held.len() == 1
    });
    on_screen(&seen, "1 to send");
    std::thread::sleep(Duration::from_millis(1000));
    assert_eq!(sent(), 0, "a kept note went out");
    assert!(store.list().expect("list").notes.is_empty());

    keys.write_all(b"N").expect("list");
    on_screen(&seen, "auto: ");
    keys.write_all(b"\r").expect("send");
    support::wait_for("Send sent nothing", || sent() > 0);
    std::thread::sleep(Duration::from_millis(1000));
    assert_eq!(sent(), 1, "sent more than once");
    let listing = store.list().expect("list");
    assert!(listing.held.is_empty(), "still held");
    assert_eq!(listing.holders.len(), 1, "not with one agent");
    quit(&mut child, &mut keys);
}

#[test]
fn box_sends_to_one() {
    // Enter sends a new note to one of two agents; Tab in the edit moves it to
    // the other, with the edit.
    let scratch = fixture("box-one");
    let home = TempDir::new("box-one-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    let agents = ["xa", "xb"].map(|id| Agent::new(&state, scratch.root(), id));
    let sent = || agents.each_ref().map(|agent| agent.messages().len());
    let total = || sent().iter().sum::<usize>();
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    let row = on_screen(&seen, "alpha_edit");
    let click = format!("\x1b[<0;3;{row}M\x1b[<0;3;{row}m");

    keys.write_all(click.as_bytes()).expect("click");
    on_screen(&seen, "Enter sends · Tab changes who");
    keys.write_all(b"alpha_note_body\r").expect("write");
    support::wait_for("the note was not sent", || total() == 1);
    std::thread::sleep(Duration::from_millis(1000));
    assert_eq!(total(), 1, "sent to both");
    let first = sent();
    let with = || {
        let listing = store.list().expect("list");
        assert_eq!(listing.notes.len(), 1);
        listing.holders[&listing.notes[0].id].session.clone()
    };
    assert_eq!(with(), if first[0] == 1 { "xa" } else { "xb" });

    keys.write_all(click.as_bytes()).expect("click");
    on_screen(&seen, "Enter sends · Tab changes who");
    keys.write_all(b"_again\t\r").expect("edit");
    support::wait_for("the edit was not sent", || total() == 2);
    assert_eq!(sent(), [1, 1], "the edit went to the same agent");
    assert_eq!(with(), if first[0] == 1 { "xb" } else { "xa" });
    let at = usize::from(first[0] == 1);
    assert!(agents[at].messages()[0].contains("alpha_note_body_again"));
    quit(&mut child, &mut keys);
}

/// Wait for a note to reach one of `agents`, which is to be `chosen` and no other.
fn took(agents: &[Agent], chosen: usize, seen: &Arc<Mutex<Vec<u8>>>) {
    let sent = || agents.iter().map(|agent| agent.messages().len()).collect();
    let until = Instant::now() + support::ceiling(Duration::from_secs(10));
    let mut had: Vec<usize> = sent();
    while had.iter().sum::<usize>() == 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
        had = sent();
    }
    let wanted: Vec<usize> = (0..agents.len())
        .map(|at| usize::from(at == chosen))
        .collect();
    let drawn = screen(seen).join("\n");
    assert_eq!(
        had, wanted,
        "messages per agent, with {chosen} chosen, on:\n{drawn}"
    );
}

/// Two sessions here, and the empty list with the one Auto does not take chosen
/// and closed again. Which one that is comes back, as a place among the two.
fn next_chosen(ids: [&str; 2], keys: &mut File, seen: &Arc<Mutex<Vec<u8>>>) -> usize {
    keys.write_all(b"N").expect("N");
    let auto = |id: &str| {
        screen(seen)
            .concat()
            .contains(&format!("auto: session {id}"))
    };
    support::wait_for("Auto named nobody", || ids.iter().any(|id| auto(id)));
    let other = usize::from(auto(ids[0]));
    keys.write_all(b"\t").expect("tab");
    on_screen(seen, "Space pick");
    keys.write_all(b"\x1b[B\x1b[B ").expect("pick");
    on_screen(seen, &format!("to session {} ▾", ids[other]));
    keys.write_all(b"S").expect("S");
    on_screen(seen, "nothing to send");
    on_screen(seen, "No notes yet");
    keys.write_all(b"N").expect("N");
    off_screen(seen, "Click a line number");
    other
}

#[test]
fn chosen_for_next_note() {
    // Chosen with no notes: the next note goes to it alone, and the one after
    // is Auto's again.
    let scratch = fixture("next-one");
    let home = TempDir::new("next-one-home");
    let state = home.path().join("state/vigia");
    let ids = ["na", "nb"];
    let agents = ids.map(|id| Agent::new(&state, scratch.root(), id));
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_edit");
    let other = next_chosen(ids, &mut keys, &seen);
    // Closing the box writes nothing, so the choice holds.
    open_box(&mut keys, &seen);
    on_screen(&seen, &format!("· to session {} ", ids[other]));
    // Drawn whole first, or the wait for it to go ends before Esc is read, and
    // the click after joins it as one key.
    on_screen(&seen, "Esc cancels");
    keys.write_all(b"\x1b").expect("escape");
    off_screen(&seen, "Esc cancels");
    open_box(&mut keys, &seen);
    on_screen(&seen, &format!("· to session {} ", ids[other]));
    keys.write_all(b"alpha_note_body\r").expect("write");
    took(&agents, other, &seen);
    keys.write_all(b"N").expect("N");
    on_screen(&seen, &format!("auto: session {}", ids[1 - other]));
    quit(&mut child, &mut keys);
}

#[test]
fn chosen_agent_ended() {
    // It ends with nothing open. The box says so once and is aimed at Auto's.
    let scratch = fixture("next-ended");
    let home = TempDir::new("next-ended-home");
    let state = home.path().join("state/vigia");
    let registry = Registry::open(&state, scratch.root()).expect("registry");
    let ids = ["pa", "pb"];
    let agents = ids.map(|id| Agent::new(&state, scratch.root(), id));
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_edit");
    let other = next_chosen(ids, &mut keys, &seen);
    registry.remove(ids[other]).expect("end");
    open_box(&mut keys, &seen);
    on_screen(
        &seen,
        &format!("session {} ended; back to Auto", ids[other]),
    );
    off_screen(&seen, "· to session");
    keys.write_all(b"alpha_note_body\r").expect("write");
    support::wait_for("Auto's agent was not sent it", || {
        agents[1 - other].messages().len() == 1
    });
    assert_eq!(agents[other].messages(), [""; 0]);
    quit(&mut child, &mut keys);
}

#[test]
fn chosen_ends_mid_note() {
    // It ends with text in the box: that text goes to nobody else until the
    // reader has been told and presses Enter again.
    let scratch = fixture("next-mid");
    let home = TempDir::new("next-mid-home");
    let state = home.path().join("state/vigia");
    let registry = Registry::open(&state, scratch.root()).expect("registry");
    let ids = ["ra", "rb"];
    let agents = ids.map(|id| Agent::new(&state, scratch.root(), id));
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_edit");
    let other = next_chosen(ids, &mut keys, &seen);
    open_box(&mut keys, &seen);
    on_screen(&seen, &format!("· to session {} ", ids[other]));
    keys.write_all(b"alpha_note_body").expect("write");
    on_screen(&seen, "alpha_note_body");
    registry.remove(ids[other]).expect("end");
    on_screen(&seen, &format!("session {} ended", ids[other]));
    keys.write_all(b"\r").expect("enter");
    std::thread::sleep(Duration::from_millis(1000));
    let sent = agents.each_ref().map(|agent| agent.messages().len());
    assert_eq!(sent, [0, 0], "sent to one the reader did not choose");
    on_screen(&seen, &format!("· to session {} ", ids[1 - other]));
    keys.write_all(b"\r").expect("again");
    took(&agents, 1 - other, &seen);
    quit(&mut child, &mut keys);
}

#[test]
fn chosen_through_changes() {
    // Between the choice and Enter another agent starts and comes first, the diff
    // is drawn again, and the chosen one is missing from a read.
    let scratch = fixture("next-changes");
    let home = TempDir::new("next-changes-home");
    let state = home.path().join("state/vigia");
    let registry = Registry::open(&state, scratch.root()).expect("registry");
    let ids = ["ta", "tb"];
    let mut agents = Vec::from(ids.map(|id| Agent::new(&state, scratch.root(), id)));
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_edit");
    let other = next_chosen(ids, &mut keys, &seen);
    let listed = registry.list().expect("list");
    let chosen = listed
        .iter()
        .find(|it| it.session == ids[other])
        .expect("it");
    agents.push(Agent::new(&state, scratch.root(), "tc"));
    open_box(&mut keys, &seen);
    on_screen(&seen, &format!("· to session {} ", ids[other]));
    keys.write_all(b"alpha_note").expect("write");
    on_screen(&seen, "alpha_note");
    std::fs::write(scratch.root().join("b.txt"), "beta_edit\n").expect("edit");
    on_screen(&seen, "b.txt");
    registry.remove(ids[other]).expect("gone");
    on_screen(&seen, &format!("session {} ended", ids[other]));
    // Named anew, so the screen shows that this read has landed.
    registry
        .put_title(ids[other], Some("resumed"))
        .expect("title");
    registry.put(chosen).expect("back");
    on_screen(&seen, "· to resumed ");
    keys.write_all(b"_body\r").expect("enter");
    took(&agents, other, &seen);
    quit(&mut child, &mut keys);
}

#[test]
fn chosen_back_after_told() {
    // Enter said that it ended, and then it is back: the note goes to the one the
    // box names.
    let scratch = fixture("next-back");
    let home = TempDir::new("next-back-home");
    let state = home.path().join("state/vigia");
    let registry = Registry::open(&state, scratch.root()).expect("registry");
    let ids = ["ua", "ub"];
    let agents = ids.map(|id| Agent::new(&state, scratch.root(), id));
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_edit");
    let other = next_chosen(ids, &mut keys, &seen);
    let listed = registry.list().expect("list");
    let chosen = listed
        .iter()
        .find(|it| it.session == ids[other])
        .expect("it");
    open_box(&mut keys, &seen);
    on_screen(&seen, &format!("· to session {} ", ids[other]));
    keys.write_all(b"alpha_note_body").expect("write");
    on_screen(&seen, "alpha_note_body");
    registry.remove(ids[other]).expect("end");
    on_screen(&seen, &format!("session {} ended", ids[other]));
    keys.write_all(b"\r").expect("enter");
    on_screen(&seen, &format!("· to session {} ", ids[1 - other]));
    registry.put(chosen).expect("back");
    // There is another to choose again.
    on_screen(&seen, "Tab changes who");
    on_screen(&seen, &format!("· to session {} ", ids[1 - other]));
    keys.write_all(b"\r").expect("again");
    took(&agents, 1 - other, &seen);
    quit(&mut child, &mut keys);
}

#[test]
fn only_chosen_ends() {
    // Nobody is left: the box names no agent, and Enter saves the note.
    let scratch = fixture("next-only");
    let home = TempDir::new("next-only-home");
    let state = home.path().join("state/vigia");
    let registry = Registry::open(&state, scratch.root()).expect("registry");
    let _agent = Agent::new(&state, scratch.root(), "va");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_edit");
    keys.write_all(b"N").expect("N");
    on_screen(&seen, "auto: session va");
    keys.write_all(b"\t").expect("tab");
    on_screen(&seen, "Space pick");
    keys.write_all(b"\x1b[B ").expect("pick");
    on_screen(&seen, "to session va ▾");
    keys.write_all(b"N").expect("N");
    off_screen(&seen, "Click a line number");
    open_box(&mut keys, &seen);
    on_screen(&seen, "· to session va ");
    keys.write_all(b"alpha_note_body").expect("write");
    on_screen(&seen, "alpha_note_body");
    registry.remove("va").expect("end");
    on_screen(&seen, "session va ended; note not sent");
    on_screen(&seen, "Enter saves");
    off_screen(&seen, "· to session");
    keys.write_all(b"\r").expect("enter");
    on_screen(&seen, "1 note ▾");
    off_screen(&seen, "Enter saves");
    quit(&mut child, &mut keys);
}

#[test]
fn chosen_ends_behind_menu() {
    // It ends with the worktrees open, and the agents are read once more after
    // that: the choice is still looked for when the list opens.
    let scratch = fixture("next-behind");
    let home = TempDir::new("next-behind-home");
    let state = home.path().join("state/vigia");
    let registry = Registry::open(&state, scratch.root()).expect("registry");
    let ids = ["xa", "xb"];
    let _agents = ids.map(|id| Agent::new(&state, scratch.root(), id));
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_edit");
    let other = next_chosen(ids, &mut keys, &seen);
    menu(&mut keys, &seen);
    on_screen(&seen, &format!("session {}", ids[other]));
    registry.remove(ids[other]).expect("end");
    off_screen(&seen, &format!("session {}", ids[other]));
    let _late = Agent::new(&state, scratch.root(), "xc");
    on_screen(&seen, "session xc");
    keys.write_all(b"W").expect("close");
    off_screen(&seen, "you are here");
    keys.write_all(b"N").expect("N");
    let ended = format!("session {} ended; back to Auto", ids[other]);
    on_screen(&seen, &ended);
    on_screen(&seen, "auto: session");
    quit(&mut child, &mut keys);
}

#[test]
fn chosen_ended_in_list() {
    // It ends with nothing open, and the list says so as it opens.
    let scratch = fixture("next-list");
    let home = TempDir::new("next-list-home");
    let state = home.path().join("state/vigia");
    let registry = Registry::open(&state, scratch.root()).expect("registry");
    let ids = ["qa", "qb"];
    let _agents = ids.map(|id| Agent::new(&state, scratch.root(), id));
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_edit");
    let other = next_chosen(ids, &mut keys, &seen);
    registry.remove(ids[other]).expect("end");
    keys.write_all(b"N").expect("N");
    on_screen(
        &seen,
        &format!("session {} ended; back to Auto", ids[other]),
    );
    on_screen(&seen, &format!("auto: session {} ▾", ids[1 - other]));
    quit(&mut child, &mut keys);
}

#[test]
fn box_agent_ended() {
    // The agent the box names has ended: nothing is written. With only the
    // other left, Enter then sends to it.
    let scratch = fixture("box-ended");
    let home = TempDir::new("box-ended-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    let registry = Registry::open(&state, scratch.root()).expect("registry");
    let agents = ["ya", "yb"].map(|id| Agent::new(&state, scratch.root(), id));
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    let row = on_screen(&seen, "alpha_edit");
    let click = format!("\x1b[<0;3;{row}M\x1b[<0;3;{row}m");
    keys.write_all(click.as_bytes()).expect("click");
    on_screen(&seen, "Enter sends · Tab changes who");
    let ids = ["ya", "yb"];
    let named = || {
        let drawn = screen(&seen).concat();
        ids.iter()
            .position(|id| drawn.contains(&format!(" to session {id} ")))
    };
    support::wait_for("the box named no agent", || named().is_some());
    let first = named().expect("gone again");
    registry.remove(ids[first]).expect("end");
    std::thread::sleep(Duration::from_millis(1500));
    keys.write_all(b"alpha_note_body\r").expect("write");
    on_screen(&seen, "ended; note not sent");
    assert!(store.list().expect("list").notes.is_empty(), "written");
    on_screen(&seen, &format!("· to session {} ", ids[1 - first]));

    keys.write_all(b"\r").expect("again");
    support::wait_for("the other agent was not sent it", || {
        agents[1 - first].messages().len() == 1
    });
    assert_eq!(agents[first].messages(), [""; 0]);
    quit(&mut child, &mut keys);
}

#[test]
fn box_last_agent_ended() {
    // The note's agent has ended and there is no other, so Enter saves it.
    let scratch = fixture("box-last-ended");
    let home = TempDir::new("box-last-ended-home");
    let store = Store::open(&home.path().join("state/vigia"), scratch.root()).expect("store");
    sent_to(&store, "sg");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_note_body");
    open_box(&mut keys, &seen);
    on_screen(&seen, "Enter saves · Esc cancels");
    let drawn = screen(&seen).concat();
    assert!(!drawn.contains("· to agent-9"), "still aimed: {drawn}");
    keys.write_all(b" again\r").expect("write");
    support::wait_for("the note was not saved", || {
        let note = store.get("n1").expect("get").expect("a note");
        note.body == "alpha_note_body again"
    });

    // One that starts under the open box does not get it unasked.
    open_box(&mut keys, &seen);
    on_screen(&seen, "Enter saves · Esc cancels");
    let agent = Agent::new(&home.path().join("state/vigia"), scratch.root(), "sn");
    on_screen(&seen, "· to agent-9");
    keys.write_all(b" more\r").expect("write");
    on_screen(&seen, "agent-9 ended; note not sent");
    assert_eq!(agent.messages(), [""; 0]);
    keys.write_all(b"\r").expect("again");
    support::wait_for("the new agent was not sent it", || {
        agent.messages().len() == 1
    });
    quit(&mut child, &mut keys);
}

#[test]
fn unsent_text_stays() {
    // The store refuses the write: the box keeps the text, the footer says why,
    // nothing goes out, and the next Enter sends it once.
    use std::os::unix::fs::PermissionsExt;
    let scratch = fixture("box-refused");
    let home = TempDir::new("box-refused-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    std::fs::create_dir_all(store.dir()).expect("store folder");
    let agent = Agent::new(&state, scratch.root(), "za");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    let row = on_screen(&seen, "alpha_edit");
    let click = format!("\x1b[<0;3;{row}M\x1b[<0;3;{row}m");
    keys.write_all(click.as_bytes()).expect("click");
    on_screen(&seen, "Enter sends");
    keys.write_all(b"alpha_note_body").expect("write");
    on_screen(&seen, "alpha_note_body");
    // The read of the agents, which the box does not show with only one.
    std::thread::sleep(Duration::from_millis(1500));

    let allow = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(store.dir(), mode).expect("permissions");
    };
    allow(0o555);
    keys.write_all(b"\r").expect("enter");
    on_screen(&seen, "could not save the note");
    let drawn = screen(&seen).concat();
    allow(0o755);
    assert!(
        drawn.contains("alpha_note_body"),
        "the text was lost: {drawn}"
    );
    assert!(drawn.contains("Enter sends"), "the box closed: {drawn}");
    let listing = store.list().expect("list");
    assert!(listing.notes.is_empty() && listing.held.is_empty());
    assert_eq!(agent.messages(), [""; 0]);

    keys.write_all(b"\r").expect("again");
    support::wait_for("the second Enter sent nothing", || {
        !agent.messages().is_empty()
    });
    std::thread::sleep(Duration::from_millis(1000));
    assert_eq!(agent.messages().len(), 1, "sent twice");
    let listing = store.list().expect("list");
    assert_eq!(listing.notes.len(), 1);
    assert_eq!(listing.holders[&listing.notes[0].id].session, "za");
    quit(&mut child, &mut keys);
}

#[test]
fn failed_move_not_sent() {
    // The edit is written and the move to the other agent then fails: neither
    // is told, and the pane does not say one was.
    let scratch = fixture("box-unmoved");
    let home = TempDir::new("box-unmoved-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    let agents = ["va", "vb"].map(|id| Agent::new(&state, scratch.root(), id));
    let total = || -> usize { agents.iter().map(|agent| agent.messages().len()).sum() };
    let mut note = support::note("n1", 1, "alpha_edit", "alpha_note_body");
    note.path = "a.txt".to_owned();
    store.put(&note).expect("put");
    let holder = vigia_core::Holder {
        session: "va".to_owned(),
        name: "va".to_owned(),
    };
    store.send("n1", Some(&holder)).expect("send");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_note_body");
    let row = on_screen(&seen, "alpha_edit");
    let click = format!("\x1b[<0;3;{row}M\x1b[<0;3;{row}m");
    keys.write_all(click.as_bytes()).expect("click");
    on_screen(&seen, "Enter sends · Tab changes who");
    keys.write_all(b"_again\t").expect("edit");
    on_screen(&seen, "to session vb");

    let with = store.dir().join("n1.with");
    std::fs::remove_file(&with).expect("take the agent out");
    std::fs::create_dir(&with).expect("block");
    keys.write_all(b"\r").expect("enter");
    on_screen(&seen, "could not save the note");
    on_screen(&seen, "alpha_note_body_again");
    std::thread::sleep(Duration::from_millis(1000));
    assert_eq!(total(), 0, "an agent was told");
    let drawn = screen(&seen).join("\n");
    assert!(drawn.contains("could not save the note"), "{drawn}");
    assert!(!drawn.contains("sent to"), "{drawn}");

    std::fs::remove_dir(&with).expect("unblock");
    keys.write_all(b"\r").expect("again");
    support::wait_for("the second Enter sent nothing", || total() == 1);
    assert_eq!(agents[1].messages().len(), 1, "sent to the old agent");
    assert_eq!(
        store.holder("n1").expect("holder").expect("none").session,
        "vb"
    );
    quit(&mut child, &mut keys);
}

#[test]
fn box_agent_elsewhere() {
    // A note with an agent in another repository: an edit goes to that agent,
    // not to the one here, until it has ended.
    let scratch = fixture("box-far");
    let far = Scratch::new("box-far-repo");
    far.write("a.txt", "far\n");
    far.commit_all("first");
    let home = TempDir::new("box-far-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    let here = Agent::new(&state, scratch.root(), "fa");
    let there = Agent::new(&state, far.root(), "fb");
    let place = far.root().to_str().expect("UTF-8");
    vigia_core::Whereabouts::open(&state)
        .set("fb", far.root(), place)
        .expect("place");
    let mut note = support::note("n1", 1, "alpha_edit", "alpha_note_body");
    note.path = "a.txt".to_owned();
    store.hold(&note).expect("hold");
    let agent = vigia_core::Holder {
        session: "fb".to_owned(),
        name: "session fb".to_owned(),
    };
    store.send("n1", Some(&agent)).expect("send");

    let (mut child, mut keys, seen) = launched(&scratch, &home);
    let row = on_screen(&seen, "alpha_edit");
    let click = format!("\x1b[<0;3;{row}M\x1b[<0;3;{row}m");
    let edit = |keys: &mut File, typed: &[u8]| {
        keys.write_all(click.as_bytes()).expect("click");
        on_screen(&seen, "Enter sends");
        std::thread::sleep(Duration::from_millis(1500));
        keys.write_all(typed).expect("edit");
    };
    edit(&mut keys, b"_again\r");
    support::wait_for("the edit did not reach the agent elsewhere", || {
        there.messages().len() == 1
    });
    let said = &there.messages()[0];
    assert!(said.contains("alpha_note_body_again"), "{said}");
    let root = std::fs::canonicalize(scratch.root()).expect("canonical");
    assert!(said.contains(root.to_str().expect("UTF-8")), "{said}");
    assert_eq!(store.list().expect("list").holders["n1"].session, "fb");

    Registry::open(&state, far.root())
        .expect("registry")
        .remove("fb")
        .expect("end");
    edit(&mut keys, b"_more\r");
    on_screen(&seen, "ended; note not sent");
    assert_eq!(there.messages().len(), 1);
    assert_eq!(here.messages(), [""; 0], "sent to the agent here");
    // The refused note is still in the box.
    keys.write_all(b"\x1b").expect("close");
    std::thread::sleep(Duration::from_millis(500));
    quit(&mut child, &mut keys);
}

/// Holds `count` notes over two files, out of order, and their ids in the order
/// a send takes them.
fn held_many(scratch: &Scratch, store: &Store, count: u32) -> Vec<String> {
    let lines: String = (1..=count).map(|at| format!("line {at}\n")).collect();
    for path in ["a.txt", "c.txt"] {
        scratch.write(path, &lines);
    }
    let id = |at: u32| format!("n{:02}", (at * 7) % count);
    for at in (0..count).rev() {
        let line = at / 2 + 1;
        let mut note = support::note(&id(at), line, &format!("line {line}"), "alpha_note_body");
        note.path = ["a.txt", "c.txt"][at as usize % 2].to_owned();
        store.hold(&note).expect("hold");
    }
    let odd = (0..count).filter(|at| at % 2 == 1);
    (0..count)
        .filter(|at| at % 2 == 0)
        .chain(odd)
        .map(id)
        .collect()
}

#[test]
fn send_is_one_message() {
    for count in [5, 23] {
        let scratch = fixture("send-many");
        let home = TempDir::new("send-many-home");
        let state = home.path().join("state/vigia");
        let store = Store::open(&state, scratch.root()).expect("store");
        let ids = held_many(&scratch, &store, count);
        let agent = Agent::new(&state, scratch.root(), &format!("m{count}"));
        let (mut child, mut keys, seen) = launched(&scratch, &home);
        on_screen(&seen, &format!("{count} to send"));

        keys.write_all(b"S").expect("send");
        support::wait_for("nothing was sent", || !agent.messages().is_empty());
        on_screen(&seen, &format!("sent to session m{count}"));
        std::thread::sleep(Duration::from_millis(1000));
        let said = agent.messages();
        assert_eq!(said.len(), 1, "{count} notes went as {}", said.len());
        let places: Vec<usize> = ids
            .iter()
            .map(|id| {
                said[0]
                    .find(&format!("Its id: \\\"{id}\\\""))
                    .expect("an id is missing")
            })
            .collect();
        assert!(places.is_sorted(), "not by file and line: {places:?}");
        quit(&mut child, &mut keys);
    }
}

#[test]
fn refused_send_not_sent() {
    // The agent is listed and its socket is gone: the notes are in the store, and
    // the footer says so and not that they were sent.
    let scratch = fixture("send-refused");
    let home = TempDir::new("send-refused-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    held_many(&scratch, &store, 5);
    let agent = Agent::new(&state, scratch.root(), "rf");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "5 to send");
    std::fs::remove_file(&agent.socket).expect("end it");

    keys.write_all(b"S").expect("send");
    on_screen(&seen, "saved");
    for _ in 0..20 {
        let drawn = screen(&seen).join("\n");
        assert!(!drawn.contains("sent to"), "{drawn}");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(agent.messages(), [""; 0]);
    assert_eq!(store.list().expect("list").notes.len(), 5);
    quit(&mut child, &mut keys);
}

#[test]
fn sends_elsewhere_together() {
    // Several notes to an agent in another repository are one message, which
    // names this folder once.
    let scratch = fixture("send-far");
    let far = Scratch::new("send-far-repo");
    far.write("a.txt", "far\n");
    far.commit_all("first");
    let home = TempDir::new("send-far-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    let ids = held_many(&scratch, &store, 5);
    let there = Agent::new(&state, far.root(), "fc");
    let place = far.root().to_str().expect("UTF-8");
    vigia_core::Whereabouts::open(&state)
        .set("fc", far.root(), place)
        .expect("place");
    // Its `vigia mcp` runs, or it could not be chosen.
    vigia_core::Servers::open(&state)
        .add(&there.socket.to_string_lossy(), std::process::id())
        .expect("server");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "5 to send");
    keys.write_all(b"N").expect("list");
    on_screen(&seen, "Send");
    keys.write_all(b"\t").expect("agents");
    on_screen(&seen, "Elsewhere");
    keys.write_all(b"\x1b[B\r").expect("choose");
    on_screen(&seen, "to session fc");
    keys.write_all(b"S").expect("send");
    support::wait_for("nothing was sent", || !there.messages().is_empty());
    on_screen(&seen, "sent to session fc");
    let said = there.messages();
    assert_eq!(said.len(), 1);
    assert!(
        ids.iter()
            .all(|id| said[0].contains(&format!("Its id: \\\"{id}\\\"")))
    );
    let root = std::fs::canonicalize(scratch.root()).expect("canonical");
    let folder = format!("in {}, ", root.to_str().expect("UTF-8"));
    assert_eq!(said[0].matches(&folder).count(), 1, "{}", said[0]);
    quit(&mut child, &mut keys);
}

#[test]
fn clear_renames_agent() {
    // A `/clear` writes nothing in the store, and the open list still follows it.
    let scratch = fixture("clear-renames");
    let home = TempDir::new("clear-renames-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    held(&store, "n1", "alpha_note_body");
    let old = vigia_core::Holder {
        session: "old".to_owned(),
        name: "agent-9".to_owned(),
    };
    store.send("n1", Some(&old)).expect("send");
    let next = Agent::new(&state, scratch.root(), "cb");
    let registry = Registry::open(&state, scratch.root()).expect("registry");
    registry.put_title("cb", Some("blue")).expect("title");
    // Prompted last, so Auto is this one and the note's agent is named.
    let auto = Agent::new(&state, scratch.root(), "cz");
    let later = std::time::SystemTime::now() + Duration::from_secs(60);
    registry.put_prompt("cz", later).expect("prompt");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    shown_after(&seen, 0, "alpha_note_body");
    keys.write_all(b"N").expect("list");
    shown_after(&seen, 0, "agent-9");

    let from = written(&seen);
    vigia_core::Lineage::open(&state)
        .put("old", "cb")
        .expect("put");
    let woken = Agent::new(&state, scratch.root(), "cw");
    shown_after(&seen, from, "blue");
    drop((next, auto, woken));
    quit(&mut child, &mut keys);
}

#[test]
fn cleared_then_ended_moves() {
    // With the list closed, the agent was cleared and then ended. The first `S`
    // gives its note to the one there.
    let scratch = fixture("clear-ended");
    let home = TempDir::new("clear-ended-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    held(&store, "n1", "alpha_note_body");
    let old = vigia_core::Holder {
        session: "co".to_owned(),
        name: "agent-9".to_owned(),
    };
    let first = Agent::new(&state, scratch.root(), "co");
    store.send("n1", Some(&old)).expect("send");
    let there = Agent::new(&state, scratch.root(), "ce");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    shown_after(&seen, 0, "alpha_note_body");
    let lineage = vigia_core::Lineage::open(&state);
    lineage.put("co", "cn").expect("link");
    let registry = Registry::open(&state, scratch.root()).expect("registry");
    registry.remove("co").expect("end");
    vigia_core::Whereabouts::open(&state)
        .clear("co")
        .expect("end");
    keys.write_all(b"S").expect("send");
    support::wait_for("the note never moved", || there.messages().len() == 1);
    drop(first);
    quit(&mut child, &mut keys);
}

#[test]
fn ended_agent_note_moves() {
    // The agent a note was sent to is gone, and `S` gives it to the one there.
    let scratch = fixture("send-ended");
    let home = TempDir::new("send-ended-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    held(&store, "n1", "alpha_note_body");
    let gone = vigia_core::Holder {
        session: "sg".to_owned(),
        name: "agent-9".to_owned(),
    };
    store.send("n1", Some(&gone)).expect("send");
    let agent = Agent::new(&state, scratch.root(), "se");
    // With an agent that is there, in another worktree.
    let there = Agent::new(&state, &scratch.root().join("b"), "sl");
    held(&store, "n2", "gamma_note_body");
    let live = vigia_core::Holder {
        session: "sl".to_owned(),
        name: "agent-8".to_owned(),
    };
    store.send("n2", Some(&live)).expect("send");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    shown_after(&seen, 0, "alpha_note_body");
    let from = written(&seen);
    keys.write_all(b"N").expect("list");
    shown_after(&seen, from, "agent-9 ended");
    keys.write_all(b"\x1b").expect("close");
    std::thread::sleep(Duration::from_millis(300));
    keys.write_all(b"S").expect("send");
    support::wait_for("the note never moved", || agent.messages().len() == 1);
    let holder = store.holder("n1").expect("holder").expect("no agent");
    assert_eq!(holder.session, "se");
    let holder = store.holder("n2").expect("holder").expect("no agent");
    assert_eq!(holder.session, "sl", "taken from an agent that is there");

    // `s` on its row is a choice for that note, and leaves one it answered.
    held(&store, "n3", "delta_note_body");
    store.send("n3", Some(&live)).expect("send");
    let answer = |note: &mut vigia_core::Note| {
        note.status = vigia_core::Status::Seen;
        note.reply = Some("done".to_owned());
    };
    store.change_as("n3", "sl", answer).expect("answer");
    let from = written(&seen);
    keys.write_all(b"N").expect("list");
    shown_after(&seen, from, "agent-8");
    // From the first line, past every note.
    keys.write_all(&b"\x1b[A".repeat(8)).expect("up");
    for _ in 0..4 {
        keys.write_all(b"\x1b[Bs").expect("send one");
        std::thread::sleep(Duration::from_millis(200));
    }
    support::wait_for("the chosen note never moved", || {
        agent.messages().len() == 2
    });
    let with = |id: &str| store.holder(id).expect("holder").expect("agent").session;
    assert_eq!(with("n2"), "se");
    assert_eq!(with("n3"), "sl", "an answer was dropped");
    drop(there);
    quit(&mut child, &mut keys);
}

#[test]
fn next_agent_sees_note() {
    // Claude Code is restarted before it read the note written in the box. The
    // new session is alone in the worktree, so its next prompt brings the note.
    let scratch = fixture("box-next");
    let home = TempDir::new("box-next-home");
    let state = home.path().join("state");
    let store = Store::open(&state.join("vigia"), scratch.root()).expect("store");
    let env = |session: &'static str| {
        let state = state.to_string_lossy().into_owned();
        let project = scratch.root().to_string_lossy().into_owned();
        let socket = format!("/tmp/vigia-{}-{session}.sock", std::process::id());
        move |key: &str| match key {
            vigia::mcp::SESSION_VAR => Some(session.to_owned()),
            vigia::mcp::SOCKET_VAR => Some(socket.clone()),
            vigia::mcp::TOKEN_VAR => Some("t".to_owned()),
            vigia::mcp::PROJECT_VAR => Some(project.clone()),
            "XDG_STATE_HOME" => Some(state.clone()),
            _ => None,
        }
    };
    let hook = |event: &str, session: &'static str| {
        let cwd = scratch.root().to_string_lossy();
        let payload = serde_json::json!({
            "session_id": session, "hook_event_name": event, "cwd": cwd, "reason": "other",
        });
        let _ = vigia::mcp::register_with(&payload.to_string(), env(session));
    };
    let first = Agent::new(&state.join("vigia"), scratch.root(), "la");
    hook("SessionStart", "la");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    let row = on_screen(&seen, "alpha_edit");
    let click = format!("\x1b[<0;3;{row}M\x1b[<0;3;{row}m");
    keys.write_all(click.as_bytes()).expect("click");
    on_screen(&seen, "Enter sends");
    // The read of the agents, which the box does not show with only one.
    std::thread::sleep(Duration::from_millis(1500));
    keys.write_all(b"alpha_note_body\r").expect("write");
    support::wait_for("the note was not sent", || first.messages().len() == 1);
    let with = || {
        let listing = store.list().expect("list");
        listing.holders[&listing.notes[0].id].session.clone()
    };
    assert_eq!(with(), "la");

    let notes = |session| {
        vigia::mcp::Server::open(Some(scratch.root()), env(session))
            .handle(
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"notes","arguments":{}}}"#,
            )
            .expect("an answer")
    };
    let _second = Agent::new(&state.join("vigia"), scratch.root(), "lb");
    hook("SessionStart", "lb");
    assert!(
        !notes("lb").contains("alpha_note_body"),
        "taken while its agent is there"
    );
    hook("SessionEnd", "la");
    let cwd = scratch.root().to_string_lossy();
    let prompt = serde_json::json!({
        "session_id": "lb", "hook_event_name": "UserPromptSubmit", "cwd": cwd, "prompt": "go on",
    });
    let line = vigia::mcp::pending_with(&prompt.to_string(), env("lb")).expect("a line");
    assert!(line.contains("1 open note"), "{line}");
    let said = notes("lb");
    assert!(said.contains("alpha_note_body"), "not its own: {said}");
    assert_eq!(with(), "lb");
    quit(&mut child, &mut keys);
}

#[test]
fn no_notes_no_agent() {
    let scratch = fixture("no-notes");
    let home = TempDir::new("no-notes-home");
    let (mut child, mut keys, seen) = started(without_claude(&scratch, &home));
    let row = on_screen(&seen, "alpha_edit");
    keys.write_all(b"N").expect("N");
    on_screen(&seen, "Click a line number to write one");
    on_screen(&seen, "no agent here");
    keys.write_all(b"N").expect("N");
    off_screen(&seen, "Click a line number");
    let click = format!("\x1b[<0;3;{row}M\x1b[<0;3;{row}m");
    keys.write_all(click.as_bytes()).expect("click");
    on_screen(&seen, "Enter saves · Esc cancels");
    // The key alone: with `q` right behind it, it reads as Alt-q.
    keys.write_all(b"\x1b").expect("escape");
    support::wait_for("the box closed", || {
        !screen(&seen).concat().contains("Enter saves")
    });
    quit(&mut child, &mut keys);
}

/// A pane where nothing says that Claude Code is in use.
fn without_claude(scratch: &Scratch, home: &TempDir) -> Command {
    let mut command = pane(scratch, home);
    command.env("PATH", "").env_remove("CLAUDE_CONFIG_DIR");
    command
}

#[test]
fn no_notes_on_commit() {
    let scratch = fixture("no-notes-past");
    let home = TempDir::new("no-notes-past-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_edit");
    keys.write_all(b"B").expect("B");
    std::thread::sleep(Duration::from_millis(800));
    keys.write_all(b"\x1b[B\r").expect("stand");
    std::thread::sleep(Duration::from_millis(800));
    keys.write_all(b"O").expect("O");
    off_screen(&seen, "notes ▾");
    keys.write_all(b"N").expect("N");
    on_screen(&seen, "no notes on a past commit");
    quit(&mut child, &mut keys);
}

#[test]
fn list_leads_to_setup() {
    // Claude Code is in use and not connected, and there is no agent.
    let scratch = fixture("no-setup");
    let home = TempDir::new("no-setup-home");
    std::fs::create_dir_all(home.path().join(".claude")).expect("create");
    let (mut child, mut keys, seen) = started(without_claude(&scratch, &home));
    on_screen(&seen, "alpha_edit");
    keys.write_all(b"N").expect("N");
    on_screen(&seen, "Space connect · Esc close");
    keys.write_all(b" ").expect("space");
    on_screen(&seen, "▸ Claude Code");
    off_screen(&seen, "No notes yet");
    quit(&mut child, &mut keys);
}

#[test]
fn esc_and_q_stay() {
    let scratch = fixture("quit-asks");
    let home = TempDir::new("quit-asks-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_edit");
    let runs = |child: &mut pty::Reaped, why: &str| {
        let left = child.exited_unread(Duration::from_millis(700));
        assert!(left.is_none(), "{why} ended the pane");
    };
    for _ in 0..10 {
        keys.write_all(b"\x1b").expect("esc");
        std::thread::sleep(Duration::from_millis(60));
    }
    runs(&mut child, "Esc");

    keys.write_all(b"q").expect("q");
    on_screen(&seen, "Quit vigia?");
    keys.write_all(b"\r").expect("stay");
    runs(&mut child, "Enter on Stay");
    let drawn = screen(&seen).concat();
    assert!(!drawn.contains("Quit vigia?"), "still asked: {drawn}");

    keys.write_all(b"q").expect("q");
    on_screen(&seen, "Quit vigia?");
    keys.write_all(b"\x1b[C\r").expect("quit");
    let status = child
        .exited_unread(support::ceiling(Duration::from_secs(10)))
        .expect("the answer did not quit");
    assert!(status.success(), "the pane quit with {status}");
}

#[test]
fn ctrl_c_over_question() {
    let scratch = fixture("quit-ctrl");
    let home = TempDir::new("quit-ctrl-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_edit");
    keys.write_all(b"q").expect("q");
    on_screen(&seen, "Quit vigia?");
    keys.write_all(b"\x03").expect("ctrl-c");
    let status = child
        .exited_unread(support::ceiling(Duration::from_secs(10)))
        .expect("Ctrl+C did not quit");
    assert!(status.success(), "the pane quit with {status}");
}

#[test]
fn small_pane_quits() {
    // Five rows cannot hold the question.
    let scratch = fixture("quit-small");
    let home = TempDir::new("quit-small-home");
    let script = pty::Script {
        quiet: true,
        size: Some((60, 5, 600, 100)),
        ..pty::Script::default()
    };
    let (mut child, master) = pty::start(pane(&scratch, &home), &script);
    let mut keys = master.try_clone().expect("clone");
    let seen = reader(master);
    support::wait_for("nothing was drawn", || written(&seen) > 0);
    std::thread::sleep(Duration::from_millis(700));
    keys.write_all(b"q").expect("q");
    let status = child
        .exited_unread(support::ceiling(Duration::from_secs(10)))
        .expect("`q` did nothing on a small pane");
    assert!(status.success(), "the pane quit with {status}");
}

/// The session `id` working in the fixture's linked worktree, and the agents it
/// started where the pane is.
struct Started {
    session: Agent,
    agents: vigia_core::Subagents,
    id: &'static str,
    root: std::path::PathBuf,
}

impl Started {
    fn new(state: &std::path::Path, scratch: &Scratch, id: &'static str) -> Self {
        let tree = scratch.path_of("b");
        let session = Agent::new(state, &tree, id);
        vigia_core::Whereabouts::open(state)
            .set(id, &tree, tree.to_str().expect("UTF-8"))
            .expect("place");
        vigia_core::Servers::open(state)
            .add(session.socket.to_str().expect("UTF-8"), 1)
            .expect("server");
        Self {
            session,
            agents: vigia_core::Subagents::open(state),
            id,
            root: scratch.root().to_path_buf(),
        }
    }

    fn start(&self, agent: &str, kind: &str) {
        let cwd = self.root.to_str().expect("UTF-8");
        let done = self.agents.start(agent, self.id, kind, &self.root, cwd);
        assert!(done.expect("start"));
        // Two started in one millisecond have no order.
        std::thread::sleep(Duration::from_millis(3));
    }
}

#[test]
fn agent_note_footer() {
    let scratch = fixture("agent-footer");
    let home = TempDir::new("agent-footer-home");
    let state = home.path().join("state/vigia");
    let started = Started::new(&state, &scratch, "za11");
    started.start("a1234", "general-purpose");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    let row = on_screen(&seen, "alpha_edit");
    let click = format!("\x1b[<0;3;{row}M\x1b[<0;3;{row}m");
    keys.write_all(click.as_bytes()).expect("click");
    on_screen(&seen, "Enter sends");
    std::thread::sleep(Duration::from_millis(1500));
    keys.write_all(b"alpha_note_body\r").expect("write");
    on_screen(&seen, "saved · general-purpose gets it at its next step");
    let listing = Store::open(&state, scratch.root())
        .and_then(|store| store.list())
        .expect("list");
    let holder = &listing.holders[&listing.notes[0].id];
    assert_eq!(holder.session, "a1234");
    assert_eq!(holder.name, "general-purpose of session za11");
    assert_eq!(started.session.messages(), [""; 0], "its session was told");
    quit(&mut child, &mut keys);
}

#[test]
fn box_names_agent_type() {
    // Two agents where the pane is: the one started last is offered first, and
    // the menu shows a line for each.
    let scratch = fixture("agent-box");
    let home = TempDir::new("agent-box-home");
    let state = home.path().join("state/vigia");
    let started = Started::new(&state, &scratch, "zb11");
    started.start("a1234", "general-purpose");
    started.start("a5678", "Explore");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    let row = on_screen(&seen, "alpha_edit");
    let click = format!("\x1b[<0;3;{row}M\x1b[<0;3;{row}m");
    keys.write_all(click.as_bytes()).expect("click");
    on_screen(&seen, "to Explore of session zb11");
    keys.write_all(b"\t").expect("next");
    on_screen(&seen, "to general-purpose of session zb11");
    keys.write_all(b"\x1b").expect("close");
    std::thread::sleep(Duration::from_millis(1000));
    keys.write_all(b"W").expect("menu");
    on_screen(&seen, "↳ session zb11");
    let lines = screen(&seen);
    let count = lines.iter().filter(|row| row.contains("↳ session zb11"));
    assert_eq!(count.count(), 2, "{}", lines.join("\n"));
    keys.write_all(b"\x1b").expect("close");
    std::thread::sleep(Duration::from_millis(500));
    quit(&mut child, &mut keys);
}

/// Every place that names an agent calls it by its task.
#[test]
fn agents_named_by_task() {
    let scratch = fixture("agent-task");
    let home = TempDir::new("agent-task-home");
    let state = home.path().join("state/vigia");
    let started = Started::new(&state, &scratch, "zg11");
    for (agent, task) in [
        ("a1234", "Take issue 19"),
        ("a5678", "Review the unread fixes"),
        ("a6789", "Review the unread tests"),
    ] {
        started.start(agent, "general-purpose");
        started.agents.put_task(agent, task).expect("name");
    }
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    let row = on_screen(&seen, "alpha_edit");
    let click = format!("\x1b[<0;3;{row}M\x1b[<0;3;{row}m");
    keys.write_all(click.as_bytes()).expect("click");
    on_screen(&seen, "to a678 Review the");
    keys.write_all(b"\t").expect("next");
    on_screen(&seen, "to a567 Review the");
    keys.write_all(b"\t").expect("next");
    on_screen(&seen, "to Take issue 19");
    keys.write_all(b"alpha_note_body\r").expect("write");
    on_screen(&seen, "saved · Take issue 19 gets it at its next step");
    let listing = Store::open(&state, scratch.root())
        .and_then(|store| store.list())
        .expect("list");
    let holder = &listing.holders[&listing.notes[0].id];
    assert_eq!(
        (&*holder.session, &*holder.name),
        ("a1234", "Take issue 19")
    );

    std::thread::sleep(Duration::from_millis(500));
    keys.write_all(b"W").expect("menu");
    on_screen(&seen, "↳ Take issue 19");
    on_screen(&seen, "↳ a567 Review");
    on_screen(&seen, "↳ a678 Review");
    keys.write_all(b"\x1b").expect("close");
    std::thread::sleep(Duration::from_millis(500));
    keys.write_all(b"N").expect("list");
    on_screen(&seen, "with Take issue 19");
    keys.write_all(b"\t").expect("agents");
    on_screen(&seen, "a567 Review the unread fixes");
    keys.write_all(b"\x1b\x1b").expect("close");
    std::thread::sleep(Duration::from_millis(500));
    quit(&mut child, &mut keys);
}

/// Forty columns keep the id, which tells two agents apart.
#[test]
fn task_names_narrow() {
    let scratch = fixture("agent-narrow");
    let home = TempDir::new("agent-narrow-home");
    let state = home.path().join("state/vigia");
    let started = Started::new(&state, &scratch, "zh11");
    for (agent, task) in [
        ("a5678", "Review the unread fixes"),
        ("a6789", "Review the unread tests"),
    ] {
        started.start(agent, "general-purpose");
        started.agents.put_task(agent, task).expect("name");
    }
    let script = pty::Script {
        quiet: true,
        size: Some((40, 24, 400, 480)),
        ..pty::Script::default()
    };
    let (mut child, master) = pty::start(pane(&scratch, &home), &script);
    let mut keys = master.try_clone().expect("clone");
    let seen = reader(master);
    let row = on_screen(&seen, "alpha_edit");
    let click = format!("\x1b[<0;2;{row}M\x1b[<0;2;{row}m");
    keys.write_all(click.as_bytes()).expect("click");
    on_screen(&seen, "to a678");
    keys.write_all(b"\t").expect("next");
    on_screen(&seen, "to a567");
    keys.write_all(b"alpha_note\r").expect("write");
    on_screen(&seen, "saved for a567 Review the");
    std::thread::sleep(Duration::from_millis(500));
    keys.write_all(b"N").expect("list");
    on_screen(&seen, "auto: a678");
    on_screen(&seen, "with a567");
    keys.write_all(b"\t").expect("agents");
    on_screen(&seen, "a567 Review the unread fixes");
    keys.write_all(b"\x1b\x1b").expect("close");
    std::thread::sleep(Duration::from_millis(500));
    quit(&mut child, &mut keys);
}

#[test]
fn finished_agent_posts_to_session() {
    let scratch = fixture("agent-done");
    let home = TempDir::new("agent-done-home");
    let state = home.path().join("state/vigia");
    let started = Started::new(&state, &scratch, "zc11");
    started.start("a1234", "general-purpose");
    started.agents.finish("a1234").expect("finish");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    let row = on_screen(&seen, "alpha_edit");
    let click = format!("\x1b[<0;3;{row}M\x1b[<0;3;{row}m");
    keys.write_all(click.as_bytes()).expect("click");
    on_screen(&seen, " to session zc11 ");
    keys.write_all(b"alpha_note_body\r").expect("write");
    support::wait_for("the session was not sent it", || {
        started.session.messages().len() == 1
    });
    let said = &started.session.messages()[0];
    let root = std::fs::canonicalize(scratch.root()).expect("canonical");
    for part in [root.to_str().expect("UTF-8"), "a1234", "SendMessage"] {
        assert!(said.contains(part), "{part:?} is not in {said}");
    }
    on_screen(&seen, "sent to session zc11");
    quit(&mut child, &mut keys);
}

/// An agent that gave its report is offered nowhere, though it was the last to
/// start, and with none left the note is for their session.
#[test]
fn reported_agent_not_offered() {
    let scratch = fixture("agent-reported");
    let home = TempDir::new("agent-reported-home");
    let state = home.path().join("state/vigia");
    let started = Started::new(&state, &scratch, "zd11");
    started.start("a5678", "Explore");
    started.start("a9012", "Plan");
    started.start("a1234", "general-purpose");
    let env = |name: &str| match name {
        "HOME" => Some(home.path().to_str()?.to_owned()),
        "XDG_STATE_HOME" => Some(home.path().join("state").to_str()?.to_owned()),
        _ => None,
    };
    let reports = |agent: &str, kind: &str| {
        let payload = |event: &str| {
            serde_json::json!({
                "hook_event_name": event,
                "session_id": "zd11",
                "agent_id": agent,
                "agent_type": kind,
                "cwd": scratch.root(),
                "tool_name": "SubagentHandback",
                "tool_input": { "message": "done" },
            })
            .to_string()
        };
        let _ = vigia::mcp::register_with(&payload("SubagentStop"), env);
        assert_eq!(vigia::mcp::pending_with(&payload("PostToolUse"), env), None);
    };
    reports("a1234", "general-purpose");

    let (mut child, mut keys, seen) = launched(&scratch, &home);
    let row = on_screen(&seen, "alpha_edit");
    let click = format!("\x1b[<0;3;{row}M\x1b[<0;3;{row}m");
    keys.write_all(click.as_bytes()).expect("click");
    on_screen(&seen, "to Plan of session zd11");
    keys.write_all(b"\t").expect("next");
    on_screen(&seen, "to Explore of session zd11");
    for _ in 0..3 {
        keys.write_all(b"\t").expect("next");
        std::thread::sleep(Duration::from_millis(300));
        let lines = screen(&seen).join("\n");
        assert!(!lines.contains("to general-purpose"), "{lines}");
    }
    keys.write_all(b"\x1b").expect("close");

    reports("a5678", "Explore");
    reports("a9012", "Plan");
    std::thread::sleep(Duration::from_millis(1500));
    keys.write_all(click.as_bytes()).expect("click");
    on_screen(&seen, " to session zd11 ");
    keys.write_all(b"\x1b").expect("close");
    std::thread::sleep(Duration::from_millis(500));
    quit(&mut child, &mut keys);
}

/// Wait until no row of the screen holds `needle`.
fn off_screen(seen: &Arc<Mutex<Vec<u8>>>, needle: &str) {
    support::wait_for(&format!("{needle:?} stayed on screen"), || {
        screen(seen).iter().all(|row| !row.contains(needle))
    });
}

/// A pane on a clone of a bare repository beside it, and the clone.
fn cloned(name: &str) -> (Scratch, TempDir) {
    let scratch = Scratch::new(name);
    scratch.write("a.txt", "first\n");
    scratch.commit_all("first");
    scratch.git(&["branch", "-M", "main"]);
    let bare = TempDir::new(&format!("{name}-remote"));
    let remote = bare.path().join("remote.git");
    let remote = remote.to_str().expect("a path in UTF-8");
    scratch.git(&["init", "-q", "--bare", "-b", "main", remote]);
    scratch.git(&["remote", "add", "origin", remote]);
    scratch.git(&["push", "-q", "-u", "origin", "main"]);
    scratch.write("a.txt", "second\n");
    (scratch.settled(), bare)
}

#[test]
fn commit_then_push() {
    // No key is pressed until the end.
    let (scratch, _bare) = cloned("drift-push");
    let home = TempDir::new("drift-push-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "second");
    assert!(!screen(&seen).join("").contains('⇡'), "level, but marked");

    scratch.git(&["commit", "-q", "-a", "-m", "second"]);
    on_screen(&seen, "main ⇡1");
    scratch.git(&["push", "-q"]);
    off_screen(&seen, "⇡");
    quit(&mut child, &mut keys);
}

#[test]
fn fetch_shows_behind() {
    let (scratch, bare) = cloned("drift-fetch");
    let other = Scratch::new("drift-fetch-other");
    let remote = bare.path().join("remote.git");
    let remote = remote.to_str().expect("a path in UTF-8");
    other.git(&["fetch", "-q", remote, "main:theirs"]);
    other.git(&["checkout", "-q", "theirs"]);
    other.git(&["commit", "-q", "--allow-empty", "-m", "theirs"]);
    let home = TempDir::new("drift-fetch-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "second");

    other.git(&["push", "-q", remote, "theirs:main"]);
    scratch.git(&["fetch", "-q"]);
    on_screen(&seen, "main ⇣1");
    quit(&mut child, &mut keys);
}

/// A branch pushed for the first time from a linked worktree, whose repository
/// had no remote-tracking ref when the pane opened.
#[test]
fn first_push_from_linked() {
    let (scratch, _bare) = cloned("drift-linked");
    scratch.git(&["worktree", "add", "-q", "-b", "side", "linked"]);
    scratch.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    for (key, value) in [("remote", "origin"), ("merge", "refs/heads/side")] {
        scratch.git(&["config", &format!("branch.side.{key}"), value]);
    }
    scratch.git(&[
        "-C",
        "linked",
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "side",
    ]);
    scratch.write("linked/a.txt", "third\n");
    let home = TempDir::new("drift-linked-home");
    let command = pane_at(&scratch.path_of("linked"), &home);
    let (mut child, mut keys, seen) = started(command);
    on_screen(&seen, "third");
    assert!(
        !screen(&seen).join("").contains('⇡'),
        "marks with no ref to count"
    );
    // One commit short of the branch, so the push leaves a mark to see.
    scratch.git(&["push", "-q", "origin", "side~1:refs/heads/side"]);
    on_screen(&seen, "side ⇡1");
    quit(&mut child, &mut keys);
}

/// The menu gives each worktree its own marks, and the pane's own row the
/// header's, with a push in another worktree seen while the menu is open.
#[test]
fn own_marks_match_header() {
    let scratch = fixture("menu-marks");
    let commit = |tree: &str| {
        scratch.git(&["-C", tree, "commit", "-q", "--allow-empty", "-m", "more"]);
    };
    scratch.track("main");
    scratch.git(&["branch", "-q", "side"]);
    scratch.track("side");
    scratch.git(&["worktree", "add", "-q", "side", "side"]);
    commit(".");
    commit("side");
    commit("side");
    let home = TempDir::new("menu-marks-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "main ⇡1");
    menu(&mut keys, &seen);
    on_screen(&seen, "side ⇡2");
    let marked = |seen: &Arc<Mutex<Vec<u8>>>, marks: &str| {
        let rows = screen(seen);
        let own = rows.iter().find(|row| row.contains("you are here"));
        rows[0].contains(marks) && own.is_some_and(|row| row.contains(marks))
    };
    support::wait_for("the own row is not marked as the header is", || {
        marked(&seen, "main ⇡1")
    });
    commit(".");
    support::wait_for("a commit here did not reach both", || {
        marked(&seen, "main ⇡2")
    });
    scratch.git(&["update-ref", "refs/remotes/origin/side", "side"]);
    off_screen(&seen, "side ⇡");
    quit(&mut child, &mut keys);
}

#[test]
fn b_at_branch_point() {
    let scratch = branched("point-found", 3);
    let home = TempDir::new("point-found-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    shown_after(&seen, 0, "edited_line");
    let from = written(&seen);
    keys.write_all(b"b").expect("stand at the branch point");
    shown_after(&seen, from, " main ▾");
    let from = written(&seen);
    keys.write_all(b"b").expect("come back");
    shown_after(&seen, from, "nt ▾");
    quit(&mut child, &mut keys);
}

#[test]
fn b_refused_says_why() {
    let scratch = Scratch::new("point-refused");
    scratch.write("a.txt", "first\n");
    scratch.commit_all("first");
    scratch.write("a.txt", "edited_line\n");
    let scratch = scratch.settled();
    let home = TempDir::new("point-refused-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    shown_after(&seen, 0, "edited_line");
    let from = written(&seen);
    keys.write_all(b"b").expect("stand at the branch point");
    shown_after(&seen, from, "no other branch to measure from");
    quit(&mut child, &mut keys);
}

/// A worktree on a branch that leaves `main`, and a linked one beside it.
fn branched_pair(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write(".gitignore", "b/\n");
    scratch.write("a.txt", "first\n");
    scratch.commit_all("first");
    scratch.git(&["branch", "-M", "main"]);
    scratch.git(&["checkout", "-q", "-b", "work"]);
    scratch.git(&["worktree", "add", "-q", "-b", "b", "b"]);
    scratch
}

#[test]
fn return_keeps_place() {
    let scratch = branched_pair("point-return");
    let long: String = (0..200).map(|nth| format!("row_{nth:03}\n")).collect();
    scratch.write("long.txt", long);
    scratch.commit_all("long");
    // Long enough that the current state can be scrolled too, so a place put
    // back on it is not brought to the top by the end of the diff.
    let edits: String = (0..100).map(|nth| format!("edit_{nth:03}\n")).collect();
    scratch.write("a.txt", format!("alpha_edit\n{edits}"));
    scratch.write("b/a.txt", "beta_edit\n");
    let scratch = scratch.settled();
    let home = TempDir::new("point-return-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    shown_after(&seen, 0, "alpha_edit");
    let from = written(&seen);
    keys.write_all(b"b").expect("stand at the branch point");
    shown_after(&seen, from, " main ▾");
    // Past the rows the top of the diff can show.
    keys.write_all(&b"\x1b[6~".repeat(11)).expect("page down");

    let from = written(&seen);
    open_other(&mut keys, &seen);
    shown_after(&seen, from, "beta_edit");
    let from = written(&seen);
    open_other(&mut keys, &seen);
    shown_after(&seen, from, "row_1");
    quit(&mut child, &mut keys);
}

/// `main` as a pipe, so the search for the branch point waits where it reads it.
struct SlowMain {
    at: std::path::PathBuf,
    commit: Vec<u8>,
}

impl SlowMain {
    fn new(scratch: &Scratch) -> Self {
        let at = scratch.path_of(".git/refs/heads/main");
        let commit = std::fs::read(&at).expect("a loose ref");
        std::fs::remove_file(&at).expect("remove the ref");
        assert!(
            support::made_fifo(scratch, ".git/refs/heads/main"),
            "no pipe"
        );
        Self { at, commit }
    }

    /// The pipe, once the search has opened it. It waits while this is held.
    fn searching(&self) -> File {
        use std::os::unix::fs::OpenOptionsExt;
        let open = || {
            File::options()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&self.at)
        };
        let held = std::cell::OnceCell::new();
        support::wait_for("nothing looked for the branch point", || {
            // Refused until something is reading.
            open().is_ok_and(|pipe| held.set(pipe).is_ok())
        });
        held.into_inner().expect("opened")
    }

    /// Let the search end, and any later one find an ordinary ref.
    fn answer(&self, mut held: File) {
        let beside = self.at.with_extension("new");
        std::fs::write(&beside, &self.commit).expect("write the ref");
        std::fs::rename(&beside, &self.at).expect("put the ref back");
        held.write_all(&self.commit).expect("answer");
    }
}

/// What the header says the pane is measured from.
fn token(seen: &Arc<Mutex<Vec<u8>>>) -> String {
    screen(seen)[0].clone()
}

#[test]
fn keys_answered_while_searching() {
    let scratch = branched("point-slow", 3);
    let main = SlowMain::new(&scratch);
    let home = TempDir::new("point-slow-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "edited_line");
    keys.write_all(b"b").expect("stand at the branch point");
    let held = main.searching();
    keys.write_all(b"?").expect("open the key sheet");
    on_screen(&seen, "─ gestures ─");
    keys.write_all(b"?").expect("close it");
    off_screen(&seen, "─ gestures ─");
    scratch.write("a.txt", "written_meanwhile\n");
    on_screen(&seen, "written_meanwhile");
    assert!(token(&seen).contains("current"), "moved with no answer");
    main.answer(held);
    support::wait_for("the answer moved nothing", || {
        token(&seen).contains(" main ▾")
    });
    on_screen(&seen, "written_meanwhile");
    quit(&mut child, &mut keys);
}

#[test]
fn second_b_cancels() {
    let scratch = branched("point-twice", 3);
    let main = SlowMain::new(&scratch);
    let home = TempDir::new("point-twice-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "edited_line");
    keys.write_all(b"b").expect("stand at the branch point");
    let held = main.searching();
    keys.write_all(b"b").expect("take it back");
    // Drawn after the second `b`, so that key was read before the answer.
    keys.write_all(b"?").expect("open the key sheet");
    on_screen(&seen, "─ gestures ─");
    keys.write_all(b"?").expect("close it");
    off_screen(&seen, "─ gestures ─");
    main.answer(held);
    std::thread::sleep(Duration::from_millis(500));
    assert!(token(&seen).contains("current"), "moved after a second `b`");
    keys.write_all(b"b").expect("stand at the branch point");
    support::wait_for("the third `b` moved nothing", || {
        token(&seen).contains(" main ▾")
    });
    quit(&mut child, &mut keys);
}

#[test]
fn switch_while_searching() {
    let scratch = branched_pair("point-switch");
    scratch.write("a.txt", "second\n");
    scratch.commit_all("second");
    let edits: String = (0..100).map(|nth| format!("edit_{nth:03}\n")).collect();
    scratch.write("a.txt", format!("alpha_edit\n{edits}"));
    scratch.write("b/a.txt", "beta_edit\n");
    let scratch = scratch.settled();
    let main = SlowMain::new(&scratch);
    let home = TempDir::new("point-switch-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_edit");
    keys.write_all(b"\x1b[6~\x1b[6~").expect("page down");
    off_screen(&seen, "alpha_edit");
    keys.write_all(b"b").expect("stand at the branch point");
    let held = main.searching();
    open_other(&mut keys, &seen);
    on_screen(&seen, "beta_edit");
    main.answer(held);
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        token(&seen).contains("current"),
        "one worktree's answer moved another"
    );
    open_other(&mut keys, &seen);
    on_screen(&seen, "alpha_edit");
    support::wait_for("the request was lost with the switch", || {
        token(&seen).contains(" main ▾")
    });
    quit(&mut child, &mut keys);
}

#[test]
fn note_keeps_its_lines() {
    let scratch = branched("point-note", 3);
    let main = SlowMain::new(&scratch);
    let home = TempDir::new("point-note-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    let row = on_screen(&seen, "edited_line");
    keys.write_all(b"b").expect("stand at the branch point");
    let held = main.searching();
    let click = format!("\x1b[<0;3;{row}M\x1b[<0;3;{row}m");
    keys.write_all(click.as_bytes()).expect("click");
    keys.write_all(b"note_body").expect("write");
    on_screen(&seen, "note_body");
    main.answer(held);
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        token(&seen).contains("current"),
        "the diff moved under a note"
    );
    on_screen(&seen, "note_body");
    keys.write_all(b"\x1b").expect("close the note");
    off_screen(&seen, "note_body");
    assert!(
        token(&seen).contains("current"),
        "moved once the note closed"
    );
    quit(&mut child, &mut keys);
}

#[test]
fn follow_outlasts_search() {
    let scratch = branched_pair("point-follow");
    scratch.write("a.txt", "alpha_edit\n");
    scratch.write("b/a.txt", "beta_edit\n");
    scratch.git(&["commit", "-q", "--allow-empty", "-m", "second"]);
    let scratch = scratch.settled();
    let home = TempDir::new("point-follow-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_edit");
    keys.write_all(b"b").expect("stand at the branch point");
    support::wait_for("no branch point", || token(&seen).contains(" main ▾"));
    open_other(&mut keys, &seen);
    on_screen(&seen, "beta_edit");

    let main = SlowMain::new(&scratch);
    open_other(&mut keys, &seen);
    let held = main.searching();
    on_screen(&seen, "follow ▶");
    keys.write_all(b"f").expect("turn follow off");
    off_screen(&seen, "follow ▶");
    main.answer(held);
    support::wait_for("the answer moved nothing", || {
        token(&seen).contains(" main ▾")
    });
    let rows = screen(&seen).join("\n");
    assert!(!rows.contains("follow ▶"), "follow came back on:\n{rows}");
    quit(&mut child, &mut keys);
}

#[test]
fn box_follows_cleared_agent() {
    // The note's agent works elsewhere and is cleared under the open box: the
    // box still sends to it, and says so.
    let scratch = fixture("box-cleared");
    let far = Scratch::new("box-cleared-far");
    far.write("a.txt", "far\n");
    far.commit_all("first");
    let home = TempDir::new("box-cleared-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    let place = far.root().to_str().expect("UTF-8");
    let places = vigia_core::Whereabouts::open(&state);
    let _before = Agent::new(&state, far.root(), "ka");
    places.set("ka", far.root(), place).expect("place");
    sent_to(&store, "ka");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_note_body");
    open_box(&mut keys, &seen);
    on_screen(&seen, "Enter sends");
    std::thread::sleep(Duration::from_millis(1500));

    let after = Agent::new(&state, far.root(), "kb");
    places.set("kb", far.root(), place).expect("place");
    vigia_core::Lineage::open(&state)
        .put("ka", "kb")
        .expect("link");
    let registry = Registry::open(&state, far.root()).expect("registry");
    registry.remove("ka").expect("end");
    places.clear("ka").expect("end");
    // Anything registering here has the agents read again.
    let here = Registry::open(&state, scratch.root()).expect("registry");
    here.put(&support::fresh_registration("kx", "kx.sock"))
        .expect("register");
    std::thread::sleep(Duration::from_millis(1000));
    here.remove("kx").expect("end");
    std::thread::sleep(Duration::from_millis(1500));
    let drawn = screen(&seen).concat();
    assert!(drawn.contains("Enter sends"), "{drawn}");
    keys.write_all(b" again\r").expect("write");
    support::wait_for("the cleared agent was not sent it", || {
        after.messages().len() == 1
    });
    quit(&mut child, &mut keys);
}

#[test]
fn failed_read_drops_mark() {
    // The registrations can no longer be read. An ended agent that runs again is
    // not shown as ended, and one that is gone still is.
    let scratch = fixture("ended-unread");
    let home = TempDir::new("ended-unread-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    for (id, session, name) in [("n1", "ra", "agent-1"), ("n2", "rb", "agent-2")] {
        held(&store, id, "alpha_note_body");
        let agent = vigia_core::Holder {
            session: session.to_owned(),
            name: name.to_owned(),
        };
        store.send(id, Some(&agent)).expect("send");
    }
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_note_body");
    keys.write_all(b"N").expect("list");
    on_screen(&seen, "agent-1 ended");
    on_screen(&seen, "agent-2 ended");

    let places = vigia_core::Whereabouts::open(&state).dir().to_path_buf();
    let _ = std::fs::remove_dir_all(&places);
    std::fs::write(&places, "not a folder").expect("block");
    let _back = Agent::new(&state, scratch.root(), "ra");
    support::wait_for("an agent that runs again reads as ended", || {
        // It has the name it runs under now.
        let drawn = screen(&seen).concat();
        drawn.contains("agent-2 ended")
            && !drawn.contains("ra ended")
            && !drawn.contains("-1 ended")
    });
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until {
        let drawn = screen(&seen).concat();
        assert!(drawn.contains("agent-2 ended"), "the mark blinked: {drawn}");
        assert!(!drawn.contains("ra ended"), "marked again: {drawn}");
        std::thread::sleep(Duration::from_millis(50));
    }
    std::fs::remove_file(&places).expect("unblock");
    keys.write_all(b"\x1b").expect("close");
    std::thread::sleep(Duration::from_millis(300));
    quit(&mut child, &mut keys);
}

/// Press the number of the edited line, which opens its note box.
fn open_box(keys: &mut File, seen: &Arc<Mutex<Vec<u8>>>) {
    let row = on_screen(seen, "alpha_edit");
    let click = format!("\x1b[<0;3;{row}M\x1b[<0;3;{row}m");
    keys.write_all(click.as_bytes()).expect("click");
}

/// A session `id` registered in `tree` and killed there.
fn killed(state: &std::path::Path, tree: &std::path::Path, id: &str) {
    drop(Agent::new(state, tree, id));
    vigia_core::Whereabouts::open(state)
        .set(id, tree, tree.to_str().expect("UTF-8"))
        .expect("place");
}

/// Send the note `n1` to the agent `id`, which was called agent-9.
fn sent_to(store: &Store, id: &str) {
    held(store, "n1", "alpha_note_body");
    let agent = vigia_core::Holder {
        session: id.to_owned(),
        name: "agent-9".to_owned(),
    };
    store.send("n1", Some(&agent)).expect("send");
}

#[test]
fn box_agent_killed() {
    // An agent in another worktree was killed, so it is still registered. Enter
    // says that it ended and sends to the agent here on the next press.
    let scratch = fixture("box-killed");
    let home = TempDir::new("box-killed-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    killed(&state, &scratch.path_of("b"), "da");
    let here = Agent::new(&state, scratch.root(), "db");
    sent_to(&store, "da");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_note_body");
    open_box(&mut keys, &seen);
    on_screen(&seen, "Tab changes who");
    on_screen(&seen, "· to agent-9");
    keys.write_all(b" again\r").expect("write");
    on_screen(&seen, "agent-9 ended; note not sent");
    assert_eq!(here.messages(), [""; 0], "sent to the agent here unasked");
    keys.write_all(b"\r").expect("again");
    support::wait_for("the agent here was not sent it", || {
        here.messages().len() == 1
    });
    let with = store.holder("n1").expect("read").expect("an agent");
    assert_eq!(with.session, "db");
    quit(&mut child, &mut keys);
}

#[test]
fn box_last_agent_killed() {
    // The killed agent is the only one, so the box says that Enter saves.
    let scratch = fixture("box-last-killed");
    let far = Scratch::new("box-last-killed-far");
    far.write("a.txt", "far\n");
    far.commit_all("first");
    let home = TempDir::new("box-last-killed-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    killed(&state, far.root(), "ea");
    sent_to(&store, "ea");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_note_body");
    open_box(&mut keys, &seen);
    on_screen(&seen, "Enter saves · Esc cancels");
    keys.write_all(b" again\r").expect("write");
    support::wait_for("the note was not saved", || {
        let note = store.get("n1").expect("get").expect("a note");
        note.body == "alpha_note_body again"
    });
    let with = store.holder("n1").expect("read").expect("an agent");
    assert_eq!(with.session, "ea", "an edit leaves the note where it was");
    quit(&mut child, &mut keys);
}

#[test]
fn box_agent_beside() {
    // An agent that a session started runs in another worktree, where nothing
    // answers for it. It has not ended.
    let scratch = fixture("box-beside");
    let home = TempDir::new("box-beside-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    let _here = Agent::new(&state, scratch.root(), "fa");
    vigia_core::Whereabouts::open(&state)
        .set(
            "fa",
            scratch.root(),
            scratch.root().to_str().expect("UTF-8"),
        )
        .expect("place");
    let tree = scratch.path_of("b");
    let started = vigia_core::Subagents::open(&state)
        .start(
            "a1234",
            "fa",
            "Explore",
            &tree,
            tree.to_str().expect("UTF-8"),
        )
        .expect("start");
    assert!(started);
    sent_to(&store, "a1234");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_note_body");
    open_box(&mut keys, &seen);
    on_screen(&seen, "· to agent-9");
    on_screen(&seen, "Enter sends · Tab");
    keys.write_all(b" again\r").expect("write");
    support::wait_for("Enter did not do what the box said", || {
        let note = store.get("n1").expect("get").expect("a note");
        note.body == "alpha_note_body again"
    });
    let with = store.holder("n1").expect("read").expect("an agent");
    assert_eq!(with.session, "a1234");
    quit(&mut child, &mut keys);
}

#[test]
fn box_names_moved_agent() {
    // Another pane moves the note to an agent elsewhere: the open box goes with
    // it, and names it.
    let scratch = fixture("box-moved");
    let home = TempDir::new("box-moved-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    let _here = Agent::new(&state, scratch.root(), "ga");
    let tree = scratch.path_of("b");
    let _there = Agent::new(&state, &tree, "gb");
    vigia_core::Whereabouts::open(&state)
        .set("gb", &tree, tree.to_str().expect("UTF-8"))
        .expect("place");
    sent_to(&store, "ga");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_note_body");
    open_box(&mut keys, &seen);
    on_screen(&seen, "Enter sends");
    std::thread::sleep(Duration::from_millis(1500));
    let drawn = screen(&seen).concat();
    assert!(!drawn.contains("· to "), "the only agent is named: {drawn}");
    let there = vigia_core::Holder {
        session: "gb".to_owned(),
        name: "agent-7".to_owned(),
    };
    let done = store.send_all(&["n1".to_owned()], Some(&there), |_, _| true);
    assert!(done.iter().all(Result::is_ok), "not moved");
    on_screen(&seen, " · to session gb");
    keys.write_all(b"\x1b").expect("close");
    std::thread::sleep(Duration::from_millis(500));
    quit(&mut child, &mut keys);
}

#[test]
fn box_agent_goes_back() {
    // The agent a new note is aimed at goes back to work beside its session. It
    // has not ended: the box names the session, which has its notes now.
    let scratch = fixture("box-back");
    let home = TempDir::new("box-back-home");
    let state = home.path().join("state/vigia");
    let started = Started::new(&state, &scratch, "ha");
    started.start("a1234", "Explore");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    open_box(&mut keys, &seen);
    on_screen(&seen, "Enter sends");
    std::thread::sleep(Duration::from_millis(1500));
    keys.write_all(b"alpha_note_body").expect("write");
    let tree = scratch.path_of("b");
    let cwd = tree.to_str().expect("UTF-8");
    let kept = started.agents.start("a1234", "ha", "Explore", &tree, cwd);
    assert!(!kept.expect("back"), "still on record");
    on_screen(&seen, "· to session ha");
    keys.write_all(b"\r").expect("send");
    support::wait_for("the session was not sent it", || {
        started.session.messages().len() == 1
    });
    quit(&mut child, &mut keys);
}

#[test]
fn killed_agent_not_offered() {
    // The session of an agent here was killed, so the agent stopped with it: Send
    // gives the note to nobody rather than to it.
    let scratch = fixture("list-killed");
    let home = TempDir::new("list-killed-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    let started = Started::new(&state, &scratch, "ja");
    started.start("a1234", "Explore");
    drop(started);
    held(&store, "n1", "alpha_note_body");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_note_body");
    keys.write_all(b"N").expect("list");
    on_screen(&seen, "to send");
    std::thread::sleep(Duration::from_millis(1500));
    let drawn = screen(&seen).concat();
    assert!(!drawn.contains("Explore"), "offered: {drawn}");
    keys.write_all(b"\r").expect("send");
    support::wait_for("Send sent nothing", || {
        store.list().expect("list").notes.len() == 1
    });
    assert!(store.holder("n1").expect("read").is_none(), "with the dead");
    keys.write_all(b"\x1b").expect("close");
    std::thread::sleep(Duration::from_millis(500));
    quit(&mut child, &mut keys);
}

#[test]
fn resumed_agent_keeps_note() {
    // The list says that the note's agent has ended, and it has been resumed since
    // where the pane watches nothing: Send leaves the note with it.
    let scratch = fixture("list-resumed");
    let far = Scratch::new("list-resumed-far");
    far.write("a.txt", "far\n");
    far.commit_all("first");
    let home = TempDir::new("list-resumed-home");
    let state = home.path().join("state/vigia");
    let store = Store::open(&state, scratch.root()).expect("store");
    let here = Agent::new(&state, scratch.root(), "la");
    sent_to(&store, "lb");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_note_body");
    keys.write_all(b"N").expect("list");
    on_screen(&seen, "agent-9 ended");
    std::thread::sleep(Duration::from_millis(1500));
    let _back = Agent::new(&state, far.root(), "lb");
    keys.write_all(b"S").expect("send");
    on_screen(&seen, "nothing to send");
    let with = store.holder("n1").expect("read").expect("an agent");
    assert_eq!(with.session, "lb");
    assert_eq!(here.messages(), [""; 0], "sent to another agent");
    quit(&mut child, &mut keys);
}

/// A pane on one changed line of `a.txt`, its watch armed, with the button held
/// at `column` of that line.
struct Pressed {
    scratch: Scratch,
    _home: TempDir,
    child: pty::Reaped,
    keys: File,
    seen: Arc<Mutex<Vec<u8>>>,
    release: String,
}

/// The line that is pressed.
const HELD: &str = "watched_0";

fn pressed(name: &str, column: u16, text: &str) -> Pressed {
    let scratch = Scratch::new(name);
    scratch.write(".gitignore", "b/\n");
    scratch.write("a.txt", "first\n");
    scratch.commit_all("first");
    scratch.write("a.txt", "alpha_edit\n");
    let scratch = scratch.settled();
    let home = TempDir::new(&format!("{name}-home"));
    let mut command = pane(&scratch, &home);
    // Over ssh a copy is an escape on the terminal, not the machine's clipboard.
    command.env("SSH_CONNECTION", "far");
    let (child, mut keys, seen) = started(command);
    on_screen(&seen, "alpha_edit");
    watched(&seen, &scratch.root().join("a.txt"));
    // Every write it made is drawn, so nothing else moves the line.
    std::fs::write(scratch.root().join("a.txt"), text).expect("write");
    let row = on_screen(&seen, HELD);
    std::thread::sleep(Duration::from_millis(500));
    let from = written(&seen);
    keys.write_all(format!("\x1b[<0;{column};{row}M").as_bytes())
        .expect("press");
    support::wait_for("the press drew no mark", || written(&seen) > from);
    Pressed {
        scratch,
        _home: home,
        child,
        keys,
        seen,
        release: format!("\x1b[<0;{column};{row}m"),
    }
}

impl Pressed {
    fn on_number(name: &str) -> Self {
        Self::among(name, &format!("{HELD}\n"))
    }

    /// The same, with `text` in the file and its first [`HELD`] pressed.
    fn among(name: &str, text: &str) -> Self {
        let pressed = pressed(name, 3, text);
        on_screen(&pressed.seen, "✎");
        pressed
    }

    fn release(&mut self) {
        self.keys
            .write_all(self.release.as_bytes())
            .expect("release");
    }

    /// Release, and the box opens on the line that was pressed, now line `at`.
    fn opens_at(mut self, at: u32) {
        self.release();
        let top = on_screen(&self.seen, &format!("note · a.txt:{at} "));
        let above = &screen(&self.seen)[top - 2];
        assert!(above.contains(HELD), "the box is under {above:?}");
        // Its last row, so the box is whole before it is closed.
        on_screen(&self.seen, "Enter saves");
        self.keys.write_all(b"\x1b").expect("close");
        off_screen(&self.seen, "Enter saves");
        self.quit();
    }

    fn quit(mut self) {
        quit(&mut self.child, &mut self.keys);
    }
}

#[test]
fn press_outlives_header() {
    // Another worktree is found while the button is down, which gives the
    // header's name its `▾`.
    let held = Pressed::on_number("press-header");
    let marks = |held: &Pressed| screen(&held.seen)[0].matches('▾').count();
    let before = marks(&held);
    held.scratch.git(&["worktree", "add", "-q", "-b", "b", "b"]);
    support::wait_for("the name never got its mark", || marks(&held) > before);
    held.opens_at(1);
}

#[test]
fn press_outlives_branch() {
    // The header's text changes, which moves what stands after it.
    let held = Pressed::on_number("press-branch");
    held.scratch.git(&["branch", "-m", "longer-than-before"]);
    on_screen(&held.seen, "longer-than-before");
    held.opens_at(1);
}

#[test]
fn press_outlives_new_file() {
    // The file list grows by a file above.
    let held = Pressed::on_number("press-file");
    held.scratch.write("0.txt", "zero\n");
    on_screen(&held.seen, "2 changed");
    held.opens_at(1);
}

#[test]
fn press_follows_moved_line() {
    let held = Pressed::on_number("press-moved");
    held.scratch
        .write("a.txt", format!("new_one\nnew_two\n{HELD}\n"));
    on_screen(&held.seen, "new_two");
    held.opens_at(3);
}

#[test]
fn press_finds_far_line() {
    // Sixty lines above push the line off the screen, and still it is in the diff.
    let held = Pressed::on_number("press-far");
    let above: String = (0..60).map(|at| format!("new_{at}\n")).collect();
    held.scratch.write("a.txt", format!("{above}{HELD}\n"));
    on_screen(&held.seen, "+61");
    off_screen(&held.seen, HELD);
    held.opens_at(61);
}

#[test]
fn press_holds_follow() {
    // A longer file changes below. The pane stays on the pressed line, and goes
    // there once the pointer moves with no button, when the press is over.
    let mut held = Pressed::on_number("press-follow");
    let below: String = (0..60).map(|at| format!("below_{at}\n")).collect();
    held.scratch.write("z.txt", below);
    on_screen(&held.seen, "2 changed");
    std::thread::sleep(Duration::from_millis(300));
    let drawn = screen(&held.seen).concat();
    assert!(drawn.contains(HELD), "it left the line: {drawn}");
    held.keys.write_all(b"\x1b[<35;40;20M").expect("move");
    off_screen(&held.seen, HELD);
    on_screen(&held.seen, "below_0");
    held.quit();
}

#[test]
fn press_on_removed_line() {
    // The line is gone at the release, so nothing opens and the keys stay the
    // pane's. Another line with its text is not it.
    let twins = format!("{HELD}\nmiddle\n{HELD}\n");
    for (name, text, left) in [
        (
            "press-removed",
            format!("{HELD}\n"),
            "other_line\n".to_owned(),
        ),
        ("press-twin", twins, format!("middle\n{HELD}\nlast\n")),
    ] {
        let mut held = Pressed::among(name, &text);
        held.scratch.write("a.txt", &left);
        on_screen(&held.seen, left.lines().last().expect("a line"));
        held.release();
        on_screen(&held.seen, "follow ▶");
        held.keys.write_all(b"f").expect("f");
        off_screen(&held.seen, "follow ▶");
        assert!(!screen(&held.seen).concat().contains("note · a.txt"));
        held.quit();
    }
}

#[test]
fn copy_outlives_header() {
    let mut held = pressed("copy-header", 12, &format!("{HELD}\n"));
    held.scratch.git(&["branch", "-m", "longer-than-before"]);
    on_screen(&held.seen, "longer-than-before");
    held.release();
    let sent = "\x1b]52;c;d2F0Y2hlZF8w\x1b\\";
    support::wait_for("not copied", || {
        String::from_utf8_lossy(&held.seen.lock().expect("seen")).contains(sent)
    });
    held.quit();
}

#[test]
fn bytes_after_esc() {
    // An Esc and what comes with it in one read. The bytes of each end in a key
    // that opens a menu, `m` or `B`. The last is cut in two.
    let cases: [&[&[u8]]; 3] = [
        &[b"\x1b\x1b[<0;40;4m"],
        &[b"\x1b\x1b[B"],
        &[b"\x1b\x1b[<0;4", b"0;4m"],
    ];
    let scratch = fixture("esc-bytes");
    let home = TempDir::new("esc-bytes-home");
    let (mut child, mut keys, seen) = launched(&scratch, &home);
    on_screen(&seen, "alpha_edit");
    let quiet = support::ceiling(Duration::from_millis(700));
    let mut acted = Vec::new();
    for case in cases {
        open_box(&mut keys, &seen);
        on_screen(&seen, "Esc cancels");
        for bytes in case {
            keys.write_all(bytes).expect("write");
            std::thread::sleep(Duration::from_millis(50));
        }
        off_screen(&seen, "Esc cancels");
        std::thread::sleep(quiet);
        let drawn = screen(&seen).join("\n");
        let menus = ["Follow changes", "esc close"];
        let opened = menus.iter().any(|it| drawn.contains(it));
        if opened {
            acted.push(format!("{}\n{drawn}", case.concat().escape_ascii()));
            keys.write_all(b"\x1b").expect("close it");
            std::thread::sleep(quiet);
        }
    }
    assert!(acted.is_empty(), "acted as keys: {}", acted.join("\n"));
    // Typed keys still act.
    for key in [b"\x1b", b"[", b"m"] {
        keys.write_all(key).expect("type");
        std::thread::sleep(quiet);
    }
    on_screen(&seen, "Follow changes");
    keys.write_all(b"\x1b").expect("Esc");
    off_screen(&seen, "Follow changes");
    quit(&mut child, &mut keys);
}

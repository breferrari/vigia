//! The repository's other worktrees, and the pulse of what is written in them.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use support::Scratch;
use vigia_core::{Coverage, Others};

/// How long to insist that nothing happens.
const IDLE: Duration = Duration::from_millis(800);

/// How long a real change is allowed to take to travel through the OS.
const SETTLE: Duration = Duration::from_secs(10);

/// A repository with `.gitignore` and two linked worktrees beside the main one.
fn three_trees(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write(".gitignore", "target/\n");
    scratch.write("a.txt", "x\n");
    scratch.commit_all("first");
    scratch.git(&["worktree", "add", "-q", "-b", "one", "one"]);
    scratch.git(&["worktree", "add", "-q", "-b", "two", "two"]);
    scratch.settled()
}

/// `Others` on the main worktree, and a count of its wakes, once it has armed.
fn started(scratch: &Scratch) -> (Others, Arc<AtomicU64>) {
    let woken = Arc::new(AtomicU64::new(0));
    let counted = Arc::clone(&woken);
    let worktree = scratch.worktree();
    let others = Others::start(
        worktree.workdir(),
        worktree.common_dir(),
        |_| false,
        move || {
            counted.fetch_add(1, Ordering::SeqCst);
        },
    );
    let deadline = Instant::now() + support::ceiling(SETTLE);
    while others.arms() == 0 {
        assert!(Instant::now() < deadline, "the other worktrees never armed");
        std::thread::sleep(Duration::from_millis(20));
    }
    // FSEvents can deliver writes made just before the watches armed.
    std::thread::sleep(IDLE);
    (others, woken)
}

/// Wait until `woken` passes `from`, or the deadline.
fn woke(woken: &AtomicU64, from: u64) -> bool {
    let deadline = Instant::now() + support::ceiling(SETTLE);
    while Instant::now() < deadline {
        if woken.load(Ordering::SeqCst) > from {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn others_listed() {
    let scratch = three_trees("others-listed");
    let (others, _) = started(&scratch);
    let listed: Vec<_> = others
        .list()
        .iter()
        .map(|other| {
            (
                other
                    .workdir
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                other.coverage,
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            ("one".to_owned(), Coverage::Files),
            ("two".to_owned(), Coverage::Files)
        ],
        "the main worktree's others are not its two linked worktrees, each watched whole"
    );
}

#[test]
fn other_write_pulses() {
    let scratch = three_trees("others-write");
    let (others, woken) = started(&scratch);
    let before = woken.load(Ordering::SeqCst);
    assert_eq!(
        others.cells(Instant::now()).0,
        [0; 4],
        "a quiet pulse is not flat"
    );
    std::fs::write(scratch.path_of("one/a.txt"), "y\n").expect("write");
    assert!(
        woke(&woken, before),
        "a write in another worktree did not wake the pane"
    );
    let (cells, hot) = others.cells(Instant::now());
    assert!(
        hot && cells.iter().any(|&cell| cell > 0),
        "the pulse stayed flat: {cells:?}"
    );
}

#[test]
fn ignored_write_quiet() {
    let scratch = three_trees("others-ignored");
    let (_others, woken) = started(&scratch);
    let before = woken.load(Ordering::SeqCst);
    std::fs::create_dir_all(scratch.path_of("one/target")).expect("mkdir");
    std::fs::write(scratch.path_of("one/target/out.o"), "built\n").expect("write");
    std::thread::sleep(IDLE);
    assert_eq!(
        woken.load(Ordering::SeqCst),
        before,
        "a write under an ignored folder of another worktree woke the pane"
    );
}

#[test]
fn ignored_folder_removed() {
    let scratch = three_trees("others-ignored-gone");
    std::fs::create_dir_all(scratch.path_of("one/target")).expect("mkdir");
    std::fs::write(scratch.path_of("one/target/out.o"), "built\n").expect("write");
    let (_others, woken) = started(&scratch);
    let before = woken.load(Ordering::SeqCst);
    std::fs::remove_dir_all(scratch.path_of("one/target")).expect("clean");
    std::thread::sleep(IDLE);
    assert_eq!(
        woken.load(Ordering::SeqCst),
        before,
        "removing an ignored folder of another worktree woke the pane"
    );
}

#[cfg(unix)]
#[test]
fn linked_folder_quiet() {
    // A link is a file to git, so a write behind one is not a write in the tree.
    let scratch = three_trees("others-linked");
    std::fs::create_dir_all(scratch.path_of("store")).expect("mkdir");
    std::os::unix::fs::symlink("../store", scratch.path_of("one/link")).expect("link");
    let (_others, woken) = started(&scratch);
    let before = woken.load(Ordering::SeqCst);
    std::fs::write(scratch.path_of("store/x"), "y\n").expect("write");
    std::thread::sleep(IDLE);
    assert_eq!(
        woken.load(Ordering::SeqCst),
        before,
        "a write behind a link in another worktree woke the pane"
    );
}

#[test]
fn others_idle() {
    let scratch = three_trees("others-idle");
    let (others, woken) = started(&scratch);
    let before = woken.load(Ordering::SeqCst);
    std::thread::sleep(IDLE);
    assert_eq!(
        woken.load(Ordering::SeqCst),
        before,
        "an idle repository woke the pane"
    );
    assert_eq!(
        others.due(Instant::now()),
        None,
        "a flat pulse asked for a timer"
    );
}

#[test]
fn worktree_added() {
    let scratch = three_trees("others-added");
    let (others, woken) = started(&scratch);
    let before = woken.load(Ordering::SeqCst);
    scratch.git(&["worktree", "add", "-q", "-b", "three", "three"]);
    let deadline = Instant::now() + support::ceiling(SETTLE);
    while others.list().len() < 3 {
        assert!(
            Instant::now() < deadline,
            "a worktree added while the pane ran was never listed"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        woken.load(Ordering::SeqCst) > before,
        "the new list did not wake the pane"
    );
}

#[test]
fn lone_worktree() {
    let scratch = Scratch::new("others-lone");
    scratch.write("a.txt", "x\n");
    scratch.commit_all("first");
    let scratch = scratch.settled();
    let (others, _) = started(&scratch);
    assert!(!others.any(), "a repository with one worktree has others");
}

#[test]
fn first_worktree_added() {
    let scratch = Scratch::new("others-first");
    scratch.write("a.txt", "x\n");
    scratch.commit_all("first");
    let scratch = scratch.settled();
    let (others, _) = started(&scratch);
    scratch.git(&["worktree", "add", "-q", "-b", "one", "one"]);
    let deadline = Instant::now() + support::ceiling(SETTLE);
    while !others.any() {
        assert!(
            Instant::now() < deadline,
            "the first linked worktree added while the pane ran was never listed"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    scratch.git(&["worktree", "add", "-q", "-b", "two", "two"]);
    while others.list().len() < 2 {
        assert!(
            Instant::now() < deadline,
            "a second worktree, added once `worktrees` existed, was never listed"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn worktrees_remade() {
    // git deletes an empty `worktrees`, and later adds make it again.
    let scratch = Scratch::new("others-remade");
    scratch.write("a.txt", "x\n");
    scratch.commit_all("first");
    let scratch = scratch.settled();
    let (others, _) = started(&scratch);
    let deadline = Instant::now() + support::ceiling(SETTLE);
    let listed = |count: usize, what: &str| {
        while others.list().len() != count {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    scratch.git(&["worktree", "add", "-q", "-b", "one", "one"]);
    listed(1, "the first worktree was never listed");
    scratch.git(&["worktree", "remove", "one"]);
    listed(0, "the removed worktree stayed listed");
    scratch.git(&["worktree", "add", "-q", "-b", "two", "two"]);
    listed(
        1,
        "a worktree added after the folder was remade was never listed",
    );
    scratch.git(&["worktree", "add", "-q", "-b", "three", "three"]);
    listed(2, "a second worktree in the remade folder was never listed");
}

#[test]
fn pulse_runs_flat() {
    let scratch = three_trees("others-flat");
    let (others, woken) = started(&scratch);
    let before = woken.load(Ordering::SeqCst);
    std::fs::write(scratch.path_of("one/a.txt"), "y\n").expect("write");
    assert!(
        woke(&woken, before),
        "a write in another worktree did not wake the pane"
    );
    // The shell's loop, with no further event: draw, then wait for the pulse's own timer.
    let mut drawn = others.cells(Instant::now());
    let mut timed = 0;
    let deadline = Instant::now() + support::ceiling(Duration::from_secs(30));
    while let Some(due) = others.due(Instant::now()) {
        assert!(Instant::now() < deadline, "the pulse never went flat");
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let now = others.cells(Instant::now());
        assert_ne!(
            now, drawn,
            "a timed frame {timed} drew what was already drawn"
        );
        drawn = now;
        timed += 1;
    }
    assert_eq!(
        drawn,
        ([0; 4], false),
        "the timer stopped before the pulse was flat"
    );
    assert!(timed > 0, "the pulse never redrew on its own timer");
}

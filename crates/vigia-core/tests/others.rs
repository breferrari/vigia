//! The repository's other worktrees, and the pulse of what is written in them.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use support::Scratch;
use vigia_core::{Coverage, Head, Others, Reach};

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

/// `others`' rows as (folder name, head, reach, lock reason).
fn heads(others: &Others) -> Vec<(String, Head, Reach, Option<String>)> {
    others
        .list()
        .into_iter()
        .map(|other| {
            let name = other
                .workdir
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            (name, other.head, other.reach, other.locked)
        })
        .collect()
}

/// Wait until `done` holds, or fail with `what`.
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + support::ceiling(SETTLE);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A linked worktree lists its branch, or detached when it has none.
#[test]
fn others_heads() {
    let scratch = three_trees("others-heads");
    scratch.git(&["-C", "two", "checkout", "-q", "--detach"]);
    let (others, _) = started(&scratch);
    assert_eq!(
        heads(&others),
        [
            (
                "one".to_owned(),
                Head::Branch("one".to_owned()),
                Reach::Open,
                None
            ),
            ("two".to_owned(), Head::Detached, Reach::Open, None),
        ]
    );
}

/// A checkout in another worktree changes its head without arming again.
#[test]
fn head_follows_checkout() {
    let scratch = three_trees("others-checkout");
    let (others, _) = started(&scratch);
    let arms = others.arms();
    scratch.git(&["-C", "one", "checkout", "-q", "-b", "renamed"]);
    until("the new branch was never listed", || {
        heads(&others)[0].1 == Head::Branch("renamed".to_owned())
    });
    assert_eq!(others.arms(), arms, "a checkout armed every watch again");
}

/// From a linked worktree, a checkout in the main one changes its head: the
/// main worktree's `HEAD` sits in the common dir, not under `worktrees`.
#[test]
fn main_head_followed() {
    let scratch = three_trees("others-main-head");
    let worktree = vigia_core::Worktree::discover(scratch.path_of("one")).expect("discover");
    let others = Others::start(worktree.workdir(), worktree.common_dir(), |_| false, || {});
    until("the linked worktree never armed", || others.arms() > 0);
    std::thread::sleep(IDLE);
    let main = || {
        others
            .list()
            .into_iter()
            .find(|other| other.workdir.file_name() != Some("two".as_ref()))
            .map(|other| other.head)
    };
    assert_eq!(main(), Some(Head::Branch("main".to_owned())));
    scratch.git(&["checkout", "-q", "-b", "moved"]);
    until("the main worktree's new branch was never listed", || {
        main() == Some(Head::Branch("moved".to_owned()))
    });
}

/// A worktree whose folder is gone and one locked are listed rather than
/// dropped, and only an open one is watched.
#[test]
fn unavailable_listed() {
    let scratch = three_trees("others-unavailable");
    scratch.git(&["worktree", "lock", "--reason", "on a drive", "one"]);
    std::fs::remove_dir_all(scratch.path_of("two")).expect("remove two");
    let (others, _) = started(&scratch);
    assert_eq!(
        heads(&others),
        [
            (
                "one".to_owned(),
                Head::Branch("one".to_owned()),
                Reach::Open,
                Some("on a drive".to_owned())
            ),
            (
                "two".to_owned(),
                Head::Branch("two".to_owned()),
                Reach::Missing,
                None
            ),
        ]
    );
    let coverage: Vec<Coverage> = others.list().iter().map(|other| other.coverage).collect();
    assert_eq!(coverage, [Coverage::Files, Coverage::Unwatched]);
}

/// A tree folder, or a `gitdir` file, that cannot be read lists the worktree
/// as unreadable and unwatched; the second under its git dir, the only name
/// left for it.
#[cfg(unix)]
#[test]
fn unreadable_listed() {
    use std::os::unix::fs::PermissionsExt as _;

    let scratch = three_trees("others-unreadable");
    let tree = scratch.path_of("one");
    let gitdir = scratch.path_of(".git/worktrees/two/gitdir");
    let set = |path: &std::path::Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
    };
    set(&tree, 0o000);
    set(&gitdir, 0o000);
    let (others, _) = started(&scratch);
    let listed: Vec<(String, Reach, Coverage)> = others
        .list()
        .into_iter()
        .map(|other| {
            let name = other
                .workdir
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            (name, other.reach, other.coverage)
        })
        .collect();
    set(&tree, 0o755);
    set(&gitdir, 0o644);
    assert_eq!(
        listed,
        [
            ("one".to_owned(), Reach::Unreadable, Coverage::Unwatched),
            ("two".to_owned(), Reach::Unreadable, Coverage::Unwatched),
        ]
    );
}

/// Each worktree keeps its own activity, and two written in one step both rise.
#[test]
fn row_activity() {
    let scratch = three_trees("others-rows");
    let (others, woken) = started(&scratch);
    let one = scratch.path_of("one");
    let two = scratch.path_of("two");
    assert_eq!(
        others.activity(&one, Instant::now()).last,
        None,
        "a quiet row was written"
    );
    let before = woken.load(Ordering::SeqCst);
    std::fs::write(one.join("a.txt"), "y\n").expect("write one");
    std::fs::write(two.join("a.txt"), "y\n").expect("write two");
    assert!(woke(&woken, before), "the writes did not wake the pane");
    until("the second worktree's row never rose", || {
        let now = Instant::now();
        [&one, &two].iter().all(|tree| {
            let activity = others.activity(tree, now);
            activity.last.is_some() && activity.cells.iter().any(|&cell| cell > 0)
        })
    });
    let flat = others.activity(&scratch.path_of("nowhere"), Instant::now());
    assert_eq!((flat.cells, flat.last), ([0; vigia_core::ROW_CELLS], None));
}

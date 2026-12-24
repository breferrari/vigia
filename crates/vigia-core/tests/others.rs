//! The repository's other worktrees, and the pulse of what is written in them.

mod support;

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use support::{Scratch, apart, fetched};
use vigia_core::{Coverage, Head, Other, Others, Reach};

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
    started_with(scratch, None)
}

/// [`started`], reading session registries under the state root `state`.
fn started_with(scratch: &Scratch, state: Option<PathBuf>) -> (Others, Arc<AtomicU64>) {
    let woken = Arc::new(AtomicU64::new(0));
    let counted = Arc::clone(&woken);
    let worktree = scratch.worktree();
    let others = Others::start(
        worktree.workdir(),
        worktree.common_dir(),
        state,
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

/// What `others` and git each saw, for a listing that never arrived. It cannot
/// panic, so the failure it explains keeps its own message.
fn explain(others: &Others, scratch: &Scratch) -> String {
    let heard = others.heard().join("\n");
    let folder = scratch.root().join(".git").join("worktrees");
    let mut on_disk: Vec<String> = std::fs::read_dir(&folder)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    on_disk.sort();
    let git = std::process::Command::new("git")
        .args(["worktree", "list"])
        .current_dir(scratch.root())
        .output()
        .map_or_else(
            |error| error.to_string(),
            |out| {
                String::from_utf8_lossy(&out.stdout).into_owned()
                    + &String::from_utf8_lossy(&out.stderr)
            },
        );
    let listed: Vec<_> = others
        .list()
        .iter()
        .map(|other| other.key().to_path_buf())
        .collect();
    format!(
        "\nlisted: {listed:?}\narms {}, refreshes {}\nin worktrees: {on_disk:?}\ngit:\n{git}\nheard:\n{heard}",
        others.arms(),
        others.refreshes(),
    )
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
            "the first linked worktree added while the pane ran was never listed{}",
            explain(&others, &scratch)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    scratch.git(&["worktree", "add", "-q", "-b", "two", "two"]);
    while others.list().len() < 2 {
        assert!(
            Instant::now() < deadline,
            "a second worktree, added once `worktrees` existed, was never listed{}",
            explain(&others, &scratch)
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
            assert!(
                Instant::now() < deadline,
                "{what}{}",
                explain(&others, &scratch)
            );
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
fn listed_folder_remade() {
    // Another worktree removed and made again at once, so the listing is the
    // same: a write in the new folder is still heard.
    let scratch = three_trees("others-folder-remade");
    let (others, woken) = started(&scratch);
    let tree = scratch.path_of("one");
    let link = std::fs::read(tree.join(".git")).expect("link");
    #[cfg(unix)]
    let _shell = support::Shell::in_folder(&tree);
    fs::remove_dir_all(&tree).expect("remove");
    support::wait_for("the folder was never made again", || {
        fs::create_dir(&tree).is_ok()
    });
    fs::write(tree.join(".git"), link).expect("link");
    std::thread::sleep(IDLE * 3);
    let before = woken.load(Ordering::SeqCst);
    fs::write(tree.join("a.txt"), "y\n").expect("write");
    assert!(
        woke(&woken, before),
        "a write in the remade worktree was not heard{}",
        explain(&others, &scratch)
    );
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

/// The last part of `other`'s path.
fn name(other: &Other) -> String {
    other
        .workdir
        .file_name()
        .expect("a named folder")
        .to_string_lossy()
        .into_owned()
}

/// `others`' rows as (folder name, head, reach, lock reason).
fn heads(others: &Others) -> Vec<(String, Head, Reach, Option<String>)> {
    others
        .list()
        .iter()
        .map(|other| {
            (
                name(other),
                other.head.clone(),
                other.reach,
                other.locked.clone(),
            )
        })
        .collect()
}

/// `others`' rows as (folder name, reach, coverage).
fn reaches(others: &Others) -> Vec<(String, Reach, Coverage)> {
    others
        .list()
        .iter()
        .map(|other| (name(other), other.reach, other.coverage))
        .collect()
}

fn branch(name: &str) -> Head {
    Head::Branch(name.to_owned())
}

/// Wait until `done` holds, or fail with `what` and what `others` heard.
fn until(others: &Others, what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + support::ceiling(SETTLE);
    while !done() {
        assert!(Instant::now() < deadline, "{what}\n{}", state(others));
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// What `others` heard, how often it armed and refreshed, and what it lists.
fn state(others: &Others) -> String {
    let listed: Vec<String> = others.list().iter().map(name).collect();
    format!(
        "arms {}, refreshes {}, passes {}, tally reads {}\nlisted {listed:?}\nfiles {:?}\nheard:\n{}",
        others.arms(),
        others.refreshes(),
        others.passes(),
        others.tally_reads(),
        others.files().map(|files| files.key),
        others.heard().join("\n")
    )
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
            ("one".to_owned(), branch("one"), Reach::Open, None),
            ("two".to_owned(), Head::Detached, Reach::Open, None),
        ]
    );
}

/// A checkout in another worktree changes its head without arming again or
/// waking the pane, since nothing draws a head yet.
#[test]
fn head_follows_checkout() {
    let scratch = three_trees("others-checkout");
    let (others, woken) = started(&scratch);
    let arms = others.arms();
    let before = woken.load(Ordering::SeqCst);
    scratch.git(&["-C", "one", "checkout", "-q", "-b", "renamed"]);
    until(&others, "the new branch was never listed", || {
        heads(&others)[0].1 == branch("renamed")
    });
    assert_eq!(others.arms(), arms, "a checkout armed every watch again");
    assert_eq!(
        woken.load(Ordering::SeqCst),
        before,
        "a new head woke the pane"
    );
}

/// While the rows are shown, a checkout in another worktree wakes the pane,
/// and a written row keeps a step due.
#[test]
fn shown_rows_wake() {
    let scratch = three_trees("others-shown");
    let (others, woken) = started(&scratch);
    others.show(true);
    let before = woken.load(Ordering::SeqCst);
    scratch.git(&["-C", "one", "checkout", "-q", "-b", "shown"]);
    assert!(woke(&woken, before), "a new head did not wake a shown menu");
    std::fs::write(scratch.path_of("two/a.txt"), "y\n").expect("write two");
    until(&others, "a shown row never asked for its next step", || {
        others.due(Instant::now()).is_some()
    });
    others.show(false);
    std::thread::sleep(IDLE);
    let after = woken.load(Ordering::SeqCst);
    scratch.git(&["-C", "one", "checkout", "-q", "-b", "hidden"]);
    until(&others, "the hidden head was never listed", || {
        heads(&others)[0].1 == branch("hidden")
    });
    assert_eq!(
        woken.load(Ordering::SeqCst),
        after,
        "a hidden menu woke on a head"
    );
}

/// A lock taken while the pane runs is listed without arming again.
#[test]
fn lock_refresh() {
    let scratch = three_trees("others-lock");
    let (others, _) = started(&scratch);
    let arms = others.arms();
    scratch.git(&["worktree", "lock", "--reason", "on a drive", "one"]);
    until(&others, "the lock was never listed", || {
        heads(&others)[0].3.as_deref() == Some("on a drive")
    });
    assert_eq!(others.arms(), arms, "a lock armed every watch again");
}

/// From a linked worktree, a checkout in the main one changes its head: the
/// main worktree's `HEAD` sits in the common dir, not under `worktrees`.
#[test]
fn main_head_followed() {
    let scratch = three_trees("others-main-head");
    let worktree = vigia_core::Worktree::discover(scratch.path_of("one")).expect("discover");
    let others = Others::start(
        worktree.workdir(),
        worktree.common_dir(),
        None,
        |_| false,
        || {},
    );
    until(&others, "the linked worktree never armed", || {
        others.arms() > 0
    });
    std::thread::sleep(IDLE);
    let main = || {
        others
            .list()
            .into_iter()
            .find(|other| name(other) != "two")
            .map(|other| other.head)
    };
    assert_eq!(main(), Some(branch("main")));
    scratch.git(&["checkout", "-q", "-b", "moved"]);
    until(
        &others,
        "the main worktree's new branch was never listed",
        || main() == Some(branch("moved")),
    );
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
                branch("one"),
                Reach::Open,
                Some("on a drive".to_owned())
            ),
            ("two".to_owned(), branch("two"), Reach::Missing, None),
        ]
    );
    assert_eq!(
        reaches(&others).iter().map(|row| row.2).collect::<Vec<_>>(),
        [Coverage::Files, Coverage::Unwatched]
    );
}

/// A missing worktree alone is no other worktree to show a pulse for.
#[test]
fn only_missing_quiet() {
    let scratch = Scratch::new("others-only-missing");
    scratch.write("a.txt", "x\n");
    scratch.commit_all("first");
    scratch.git(&["worktree", "add", "-q", "-b", "gone", "gone"]);
    std::fs::remove_dir_all(scratch.path_of("gone")).expect("remove");
    let scratch = scratch.settled();
    let (others, _) = started(&scratch);
    assert_eq!(
        others.list().len(),
        1,
        "the missing worktree was not listed"
    );
    assert!(!others.any(), "a missing worktree counts as one to watch");
}

/// A worktree's folder moved away while the pane runs lists as missing and
/// unwatched; moved back, it is open and watched again.
#[test]
fn folder_moved() {
    let scratch = three_trees("others-moved");
    let (others, _) = started(&scratch);
    let away = scratch.path_of("one-away");
    std::fs::rename(scratch.path_of("one"), &away).expect("move away");
    until(&others, "a moved-away folder still lists as open", || {
        reaches(&others)[0] == ("one".to_owned(), Reach::Missing, Coverage::Unwatched)
    });
    std::fs::rename(&away, scratch.path_of("one")).expect("move back");
    until(&others, "a folder moved back never listed as open", || {
        reaches(&others)[0] == ("one".to_owned(), Reach::Open, Coverage::Files)
    });
}

/// A listing read again that changed nothing keeps the folders holding the
/// worktrees watched.
#[test]
fn moved_after_relist() {
    let scratch = three_trees("others-moved-relist");
    let (others, _) = started(&scratch);
    let refreshes = others.refreshes();
    std::fs::create_dir(scratch.path_of(".git/worktrees/empty")).expect("mkdir");
    until(
        &others,
        "an empty folder in worktrees read nothing again",
        || others.refreshes() > refreshes,
    );
    let away = scratch.path_of("one-away");
    std::fs::rename(scratch.path_of("one"), &away).expect("move away");
    until(
        &others,
        "a folder moved away after a relist still lists as open",
        || reaches(&others)[0] == ("one".to_owned(), Reach::Missing, Coverage::Unwatched),
    );
}

/// Entries written, renamed and removed beside the worktrees, in the folder
/// that holds them, read nothing again, arm nothing and wake nothing.
#[test]
fn holder_noise() {
    let scratch = three_trees("others-holder-noise");
    let (others, woken) = started(&scratch);
    std::thread::sleep(IDLE);
    let counts = || {
        (
            others.refreshes(),
            others.arms(),
            woken.load(Ordering::SeqCst),
        )
    };
    let before = counts();
    std::fs::create_dir(scratch.path_of("sibling")).expect("mkdir");
    std::fs::write(scratch.path_of("sibling/file.txt"), "x\n").expect("write in sibling");
    std::fs::rename(scratch.path_of("sibling"), scratch.path_of("renamed")).expect("rename");
    std::fs::write(scratch.path_of("loose.txt"), "x\n").expect("write loose");
    std::fs::rename(scratch.path_of("loose.txt"), scratch.path_of("moved.txt"))
        .expect("rename loose");
    std::fs::remove_file(scratch.path_of("moved.txt")).expect("remove");
    std::fs::remove_dir_all(scratch.path_of("renamed")).expect("remove dir");
    std::thread::sleep(IDLE);
    assert_eq!(
        counts(),
        before,
        "(refreshes, arms, wakes) moved for siblings"
    );
}

/// Whether permissions stop this process reading, which they do not for root.
#[cfg(unix)]
fn modes_bite(path: &std::path::Path) -> bool {
    std::fs::read_dir(path).is_err()
}

#[cfg(unix)]
fn set_mode(path: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
}

/// A tree folder, or a `gitdir` file, that cannot be read lists the worktree
/// as unreadable and unwatched; the second under its git dir, the only name
/// left for it.
#[cfg(unix)]
#[test]
fn unreadable_listed() {
    let scratch = three_trees("others-unreadable");
    let tree = scratch.path_of("one");
    let gitdir = scratch.path_of(".git/worktrees/two/gitdir");
    set_mode(&tree, 0o000);
    set_mode(&gitdir, 0o000);
    if !modes_bite(&tree) {
        set_mode(&tree, 0o755);
        set_mode(&gitdir, 0o644);
        return;
    }
    let (others, _) = started(&scratch);
    let mut listed = reaches(&others);
    // The second is named by its git dir, which sorts apart from the trees.
    listed.sort_by(|a, b| a.0.cmp(&b.0));
    set_mode(&tree, 0o755);
    set_mode(&gitdir, 0o644);
    assert_eq!(
        listed,
        [
            ("one".to_owned(), Reach::Unreadable, Coverage::Unwatched),
            ("two".to_owned(), Reach::Unreadable, Coverage::Unwatched),
        ]
    );
}

/// A pane in a linked worktree whose `gitdir` file cannot be read does not
/// list itself among the others.
#[cfg(unix)]
#[test]
fn own_unreadable() {
    let scratch = three_trees("others-own");
    let worktree = vigia_core::Worktree::discover(scratch.path_of("one")).expect("discover");
    let gitdir = scratch.path_of(".git/worktrees/one/gitdir");
    set_mode(&gitdir, 0o000);
    let others = Others::start(
        worktree.workdir(),
        worktree.common_dir(),
        None,
        |_| false,
        || {},
    );
    until(&others, "the linked worktree never armed", || {
        others.arms() > 0
    });
    let names: Vec<String> = others.list().iter().map(name).collect();
    set_mode(&gitdir, 0o644);
    assert_eq!(names.len(), 2, "the pane listed itself: {names:?}");
    assert!(names.contains(&"two".to_owned()), "{names:?}");
}

/// Each worktree keeps its own activity, and two written in one step both rise.
#[test]
fn row_activity() {
    let scratch = three_trees("others-rows");
    let (others, woken) = started(&scratch);
    let listed = others.list();
    assert_eq!(
        others.activity(&listed[0], Instant::now()).last,
        None,
        "a quiet row was written"
    );
    let before = woken.load(Ordering::SeqCst);
    std::fs::write(scratch.path_of("one/a.txt"), "y\n").expect("write one");
    std::fs::write(scratch.path_of("two/a.txt"), "y\n").expect("write two");
    assert!(woke(&woken, before), "the writes did not wake the pane");
    until(&others, "the second worktree's row never rose", || {
        let now = Instant::now();
        listed.iter().all(|other| {
            let activity = others.activity(other, now);
            activity.last.is_some() && activity.cells.iter().any(|&cell| cell > 0)
        })
    });
}

/// Register one session against `tree` under the state root `state`.
fn register(state: &std::path::Path, tree: &std::path::Path, id: &str) {
    let registry = vigia_core::Registry::open(state, tree).expect("registry");
    registry
        .put(&vigia_core::Registration {
            session: id.to_owned(),
            socket: "/tmp/none.sock".to_owned(),
            token: "token".to_owned(),
            written: std::time::SystemTime::now(),
        })
        .expect("register");
}

/// The key `Others` lists the worktree named `name` under.
fn key_of(others: &Others, name_wanted: &str) -> PathBuf {
    others
        .list()
        .into_iter()
        .find(|other| name(other) == name_wanted)
        .expect("listed")
        .key()
        .to_path_buf()
}

const SESSION: &str = "00000001-0000-4000-8000-000000000001";

/// While the rows are shown, a session registered in a worktree is read and
/// wakes the pane, with nothing else written.
#[test]
fn shown_agents_read() {
    let scratch = three_trees("others-agents-shown");
    let state = scratch.path_of("state");
    let (others, woken) = started_with(&scratch, Some(state.clone()));
    let reads = others.agent_reads();
    others.show(true);
    until(&others, "the sessions were never read", || {
        others.agent_reads() > reads
    });
    assert!(
        others.registry_units() > 0,
        "a shown menu watched no registry"
    );
    let before = woken.load(Ordering::SeqCst);
    register(&state, &scratch.path_of("one"), SESSION);
    assert!(
        woke(&woken, before),
        "a new session did not wake a shown menu"
    );
    let key = key_of(&others, "one");
    until(&others, "the new session was never read", || {
        others.agents(&key).iter().any(|agent| agent.id == SESSION)
    });
    others.show(false);
    until(&others, "the registry watch was never dropped", || {
        others.registry_units() == 0
    });
    assert!(
        others.agents(&key).iter().any(|agent| agent.id == SESSION),
        "a hidden menu forgot what it read, so it reopens with no sessions"
    );
}

/// With the rows hidden and the sessions wanted, a session registered in the
/// pane's own worktree is read and wakes the pane.
#[test]
fn wanted_agents_read() {
    let scratch = three_trees("others-agents-wanted");
    let state = scratch.path_of("state");
    let (others, woken) = started_with(&scratch, Some(state.clone()));
    let reads = others.agent_reads();
    assert!(!others.want_sessions(true), "wanted before it was asked");
    until(&others, "the wanted sessions were never read", || {
        others.agent_reads() > reads
    });
    let before = woken.load(Ordering::SeqCst);
    register(&state, scratch.root(), SESSION);
    assert!(woke(&woken, before), "a new session did not wake the pane");
    let key = others.own_key().to_path_buf();
    until(&others, "the new session was never read", || {
        others.agents(&key).iter().any(|agent| agent.id == SESSION)
    });
    assert!(others.want_sessions(false), "the want was not kept");
    until(&others, "the registry watch was never dropped", || {
        others.registry_units() == 0
    });
    let before = woken.load(Ordering::SeqCst);
    assert!(!others.want_sessions(true), "the last want was kept");
    assert!(
        woke(&woken, before),
        "the second box waits for a read that found nothing new"
    );
}

/// With only the sessions wanted, no timed read covers a registry folder that
/// was removed and made again at once.
#[test]
fn remade_registry_read() {
    let scratch = three_trees("others-agents-remade");
    let state = scratch.path_of("state");
    register(&state, scratch.root(), SESSION);
    // Every folder it reads is there, so none is watched for from above.
    for beside in ["where", "agents"] {
        fs::create_dir_all(state.join("sessions").join(beside)).expect("mkdir");
    }
    for tree in ["one", "two"] {
        let there = vigia_core::Registry::open(&state, &scratch.path_of(tree)).expect("registry");
        fs::create_dir_all(there.dir()).expect("mkdir");
    }
    let (others, _woken) = started_with(&scratch, Some(state.clone()));
    let reads = others.agent_reads();
    others.want_sessions(true);
    until(&others, "the wanted sessions were never read", || {
        others.agent_reads() > reads
    });
    let registry = vigia_core::Registry::open(&state, scratch.root()).expect("registry");
    let dir = registry.dir().to_path_buf();
    let key = others.own_key().to_path_buf();
    let read = |id: &str| {
        register(&state, scratch.root(), id);
        until(
            &others,
            "a session in the remade folder was never read",
            || others.agents(&key).iter().any(|agent| agent.id == id),
        );
    };

    // Emptied first, so nothing but the folder's own end is told then.
    for file in fs::read_dir(&dir).expect("list") {
        fs::remove_file(file.expect("entry").path()).expect("empty");
    }
    std::thread::sleep(IDLE);
    #[cfg(unix)]
    let shell = support::Shell::in_folder(&dir);
    fs::remove_dir(&dir).expect("remove");
    support::wait_for("the folder was never made again", || {
        fs::create_dir(&dir).is_ok()
    });
    std::thread::sleep(IDLE * 3);
    read("00000002-0000-4000-8000-000000000002");
    #[cfg(unix)]
    drop(shell);

    let (fresh, old) = (state.join("fresh"), state.join("old"));
    fs::create_dir(&fresh).expect("fresh");
    fs::rename(&dir, &old).expect("move away");
    fs::rename(&fresh, &dir).expect("a new folder");
    std::thread::sleep(IDLE * 3);
    read("00000003-0000-4000-8000-000000000003");

    // The folder they are all in. Windows does not rename one with a watch inside.
    #[cfg(unix)]
    {
        let (all, moved) = (state.join("sessions"), state.join("moved"));
        for inside in fs::read_dir(&all).expect("list") {
            let name = inside.expect("entry").file_name();
            fs::create_dir_all(fresh.join(name)).expect("mkdir");
        }
        fs::rename(&all, &moved).expect("move away");
        fs::rename(&fresh, &all).expect("a new folder");
        std::thread::sleep(IDLE * 3);
        read("00000004-0000-4000-8000-000000000004");
    }
}

/// A session whose process changed directory shows on that worktree's row with
/// its title, and its process is asked about only while the rows are shown.
#[test]
fn moved_process_read() {
    let scratch = three_trees("others-process-moved");
    let state = scratch.path_of("state");
    let (one, two) = (scratch.path_of("one"), scratch.path_of("two"));
    register(&state, &one, SESSION);
    vigia_core::Registry::open(&state, &one)
        .expect("registry")
        .put_title(SESSION, Some("checkout"))
        .expect("title");
    let places = vigia_core::Whereabouts::open(&state);
    places.set_process(SESSION, Some(&one)).expect("process");
    places
        .set(SESSION, &one, one.to_str().expect("UTF-8"))
        .expect("place");
    let asked = Arc::new(AtomicUsize::new(0));
    let now = Arc::new(std::sync::Mutex::new(two.clone()));
    let directories = {
        let (asked, now) = (Arc::clone(&asked), Arc::clone(&now));
        vigia_core::Directories::new(move |_| {
            asked.fetch_add(1, Ordering::SeqCst);
            Some(now.lock().expect("the directory").clone())
        })
    };
    let woken = Arc::new(AtomicU64::new(0));
    let counted = Arc::clone(&woken);
    let pane = scratch.worktree();
    let others = Others::start_reading(
        pane.workdir(),
        pane.common_dir(),
        Some(state),
        directories,
        |_| false,
        move || {
            counted.fetch_add(1, Ordering::SeqCst);
        },
    );
    until(&others, "the worktrees were never listed", || {
        others.list().len() == 2
    });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(asked.load(Ordering::SeqCst), 0, "a hidden menu asked");
    others.show(true);
    let (one, two) = (key_of(&others, "one"), key_of(&others, "two"));
    until(&others, "the session never showed in two", || {
        others.agents(&two).iter().any(|agent| agent.id == SESSION)
    });
    assert!(others.agents(&one).is_empty(), "listed in both");
    assert_eq!(others.agents(&two)[0].title.as_deref(), Some("checkout"));

    // Left open: the timed read of the rows sees the next move, and wakes the
    // pane for nothing else.
    // The opening count wakes it too, so that comes first.
    until(&others, "the rows were never counted", || {
        others.tally_reads() > 0
    });
    std::thread::sleep(Duration::from_millis(300));
    let reads = others.agent_reads();
    let before = woken.load(Ordering::SeqCst);
    until(&others, "the open menu never read again", || {
        others.agent_reads() > reads
    });
    assert_eq!(woken.load(Ordering::SeqCst), before, "woken with no move");
    *now.lock().expect("the directory") = scratch.path_of("one");
    until(&others, "the open menu missed the move", || {
        others.agents(&one).iter().any(|agent| agent.id == SESSION)
    });
    assert!(others.agents(&two).is_empty(), "listed in both");
}

/// A session placed in another worktree moves to that worktree's row, with
/// only its place rewritten.
#[test]
fn moved_agent_read() {
    let scratch = three_trees("others-agents-moved");
    let state = scratch.path_of("state");
    for tree in ["one", "two"] {
        register(&state, &scratch.path_of(tree), SESSION);
    }
    let places = vigia_core::Whereabouts::open(&state);
    places
        .set(SESSION, &scratch.path_of("one"), "one")
        .expect("place one");
    let (others, _) = started_with(&scratch, Some(state.clone()));
    others.show(true);
    let (one, two) = (key_of(&others, "one"), key_of(&others, "two"));
    let has = |key: &PathBuf| others.agents(key).iter().any(|agent| agent.id == SESSION);
    until(&others, "the session was never read in one", || {
        has(&one) && !has(&two)
    });
    places
        .set(SESSION, &scratch.path_of("two"), "two")
        .expect("place two");
    until(&others, "the session never moved to two", || {
        has(&two) && !has(&one)
    });
}

/// With the rows hidden no registry is watched, and a session registering
/// wakes nothing.
#[test]
fn hidden_agents_quiet() {
    let scratch = three_trees("others-agents-hidden");
    let state = scratch.path_of("state");
    let (others, woken) = started_with(&scratch, Some(state.clone()));
    others.show(true);
    until(&others, "the registry was never watched", || {
        others.registry_units() > 0
    });
    others.show(false);
    until(&others, "the registry watch was never dropped", || {
        others.registry_units() == 0
    });
    std::thread::sleep(IDLE);
    let before = woken.load(Ordering::SeqCst);
    register(&state, &scratch.path_of("one"), SESSION);
    std::thread::sleep(IDLE);
    assert_eq!(
        woken.load(Ordering::SeqCst),
        before,
        "a hidden menu woke on a session"
    );
    assert_eq!(
        others.registry_units(),
        0,
        "a hidden menu watched a registry"
    );
    let key = key_of(&others, "one");
    assert!(
        others.agents(&key).is_empty(),
        "a hidden menu read sessions"
    );
}

/// Another repository's registry appearing beside this one's reads nothing
/// and wakes nothing.
#[test]
fn foreign_registry_quiet() {
    let scratch = three_trees("others-agents-foreign");
    let state = scratch.path_of("state");
    // The sessions folder exists, and this repository's registries do not, so
    // the folder above them is what is watched.
    std::fs::create_dir_all(state.join("sessions")).expect("sessions");
    let (others, woken) = started_with(&scratch, Some(state.clone()));
    let reads = others.agent_reads();
    others.show(true);
    until(&others, "the sessions were never read", || {
        others.agent_reads() > reads
    });
    std::thread::sleep(IDLE);
    let (reads, before) = (others.agent_reads(), woken.load(Ordering::SeqCst));
    let foreign = state.join("sessions").join("0123456789abcdef");
    std::fs::create_dir_all(&foreign).expect("foreign");
    std::fs::write(foreign.join(format!("{SESSION}.json")), "{}").expect("foreign file");
    std::thread::sleep(IDLE);
    assert_eq!(
        others.agent_reads(),
        reads,
        "another repository's registry was read"
    );
    assert_eq!(
        woken.load(Ordering::SeqCst),
        before,
        "another repository's registry woke the pane"
    );
}

/// While the rows are shown, a worktree's unstaged lines and its commits past
/// the pane's own are counted, and counted again after a write and a commit.
#[test]
fn tally_counted() {
    let scratch = three_trees("others-tally");
    let (others, woken) = started(&scratch);
    let key = key_of(&others, "one");
    others.show(true);
    until(&others, "the worktrees were never counted", || {
        others.tally(&key).is_some()
    });
    let quiet = others.tally(&key).expect("counted");
    assert_eq!((quiet.added, quiet.removed, quiet.ahead), (0, 0, 0));
    let before = woken.load(Ordering::SeqCst);
    std::fs::write(scratch.path_of("one/a.txt"), "x\ny\nz\n").expect("write");
    until(
        &others,
        "a written worktree was never counted again",
        || others.tally(&key).is_some_and(|tally| tally.added == 2),
    );
    assert!(
        woken.load(Ordering::SeqCst) > before,
        "a new count woke nothing"
    );
    scratch.git(&["-C", "one", "commit", "-qam", "more"]);
    until(&others, "a commit was never counted", || {
        others
            .tally(&key)
            .is_some_and(|tally| tally.ahead == 1 && tally.added == 0)
    });
    assert!(
        others.tally(others.own_key()).is_none(),
        "the pane's own worktree was counted beside its header"
    );
}

/// `others` with the rows shown and the commits of `trees` counted: a drift is
/// counted after them.
fn commits_shown(scratch: &Scratch, trees: &[&str]) -> Others {
    let (others, _) = started(scratch);
    others.show(true);
    until(&others, "the worktrees were never counted", || {
        trees.iter().all(|tree| drift_in(&others, tree).is_some())
    });
    others
}

/// The commits column's count for `tree`, once `others` has one.
fn ahead_in(others: &Others, tree: &str) -> Option<u32> {
    let tally = others.tally(&key_of(others, tree))?;
    Some(tally.ahead)
}

/// What git counts on `tree`'s `HEAD` and not on the pane's own.
fn ahead_by_git(scratch: &Scratch, tree: &str) -> Option<u32> {
    let ends = format!("HEAD...{tree}");
    let said = scratch.git(&["rev-list", "--left-right", "--count", &ends]);
    said.split_whitespace().nth(1)?.parse().ok()
}

/// Commit dates out of order on the pane's side, where a walk that stops on
/// dates counts commits both sides have.
#[test]
fn skewed_commits() {
    let scratch = three_trees("others-skewed");
    commit_in(&scratch, "one");
    scratch.commit_1990();
    let others = commits_shown(&scratch, &["one", "two"]);
    assert_eq!(ahead_by_git(&scratch, "one"), Some(1), "the fixture moved");
    assert_eq!(ahead_in(&others, "one"), Some(1));
    assert_eq!(ahead_in(&others, "two"), Some(0), "one only behind");
}

#[test]
fn commits_no_ancestor() {
    let scratch = three_trees("others-orphan");
    commit_in(&scratch, "one");
    scratch.git(&["-C", "two", "checkout", "-q", "--orphan", "alone"]);
    commit_in(&scratch, "two");
    let others = commits_shown(&scratch, &["one", "two"]);
    assert_eq!(ahead_in(&others, "two"), Some(0), "its whole history");
    assert_eq!(ahead_in(&others, "one"), Some(1), "the one beside it");
}

/// A count that fails is not none: a row would fold on it.
#[test]
fn commits_failed_count() {
    let scratch = three_trees("others-commits-missing");
    commit_in(&scratch, "one");
    commit_in(&scratch, "one");
    let object = scratch.lose("one~1");
    let others = commits_shown(&scratch, &["one", "two"]);
    let counted = |tree: &str| others.commits_counted(&key_of(&others, tree));
    assert!(counted("two") && !counted("one"), "it read as counted");

    std::fs::rename(scratch.path_of(".git/aside"), object).expect("bring it back");
    others.show(false);
    others.show(true);
    until(&others, "the failed count was never taken again", || {
        counted("one") && ahead_in(&others, "one") == Some(2)
    });
}

/// Past the cap a count reads one more than it, however many there are.
#[test]
fn commits_past_cap() {
    let scratch = three_trees("others-cap");
    let mut tip = "HEAD".to_owned();
    for _ in 0..vigia_core::AHEAD_CAP + 2 {
        tip = apart(&scratch, &tip, "more");
    }
    scratch.git(&["update-ref", "refs/heads/one", &tip]);
    let others = commits_shown(&scratch, &["one"]);
    assert_eq!(ahead_in(&others, "one"), Some(vigia_core::AHEAD_CAP + 1));
}

/// Deepening a shallow clone moves no commit, and changes what is shared.
#[test]
fn commits_follow_shallow() {
    let scratch = three_trees("others-shallow");
    commit_in(&scratch, "one");
    commit_in(&scratch, "one");
    // Its own message, or in the same second it is the commit `one` began with.
    let theirs = apart(&scratch, "HEAD", "theirs");
    scratch.git(&["update-ref", "refs/heads/two", &theirs]);
    let from = scratch.file_url();
    let clone = Scratch::new("others-shallow-clone");
    clone.git(&["remote", "add", "origin", &from]);
    clone.git(&["fetch", "-q", "--depth", "1", "origin", "one", "two"]);
    clone.git(&["reset", "-q", "--hard", "origin/two"]);
    clone.git(&["worktree", "add", "-q", "-b", "one", "one", "origin/one"]);
    let clone = clone.settled();
    let others = commits_shown(&clone, &["one"]);
    assert_eq!(ahead_in(&others, "one"), Some(0), "nothing shared is known");
    clone.git(&["fetch", "-q", "--unshallow", "origin"]);
    until(&others, "the deeper history was never counted", || {
        ahead_in(&others, "one") == Some(2)
    });
}

/// A worktree with no index is looked at every few seconds and not counted.
#[test]
fn no_index_quiet() {
    let scratch = Scratch::new("others-no-index");
    scratch.write("a.txt", "x\n");
    scratch.commit_all("first");
    scratch.git(&["worktree", "add", "-q", "--no-checkout", "-b", "one", "one"]);
    let index = scratch.path_of(".git/worktrees/one/index");
    let _ = std::fs::remove_file(&index);
    let scratch = scratch.settled();
    let (others, _) = started(&scratch);
    let key = key_of(&others, "one");
    others.show(true);
    until(&others, "the worktree was never counted", || {
        others.tally(&key).is_some()
    });
    assert!(!index.exists(), "the fixture has an index");
    // Only a timed pass reads the sessions, and a count follows one by a step.
    let passed = |looks: u64| {
        let from = others.agent_reads();
        until(&others, "no timed pass", || {
            others.agent_reads() >= from + looks
        });
    };
    passed(1);
    let reads = others.tally_reads();
    passed(2);
    assert_eq!(others.tally_reads(), reads, "an idle worktree was counted");
    scratch.git(&["-C", "one", "reset", "-q"]);
    until(&others, "a first index was never counted", || {
        others.tally_reads() > reads
    });
}

/// The pane's own `HEAD` taking another worktree's commits counts it again.
#[test]
fn own_head_recounts() {
    let scratch = three_trees("others-own-head");
    scratch.write("one/b.txt", "b\n");
    scratch.git(&["-C", "one", "add", "b.txt"]);
    scratch.git(&["-C", "one", "commit", "-qm", "b"]);
    let (others, _) = started(&scratch);
    let key = key_of(&others, "one");
    others.show(true);
    until(&others, "the commit was never counted", || {
        others.tally(&key).is_some_and(|tally| tally.ahead == 1)
    });
    scratch.git(&["merge", "-q", "--ff-only", "one"]);
    until(
        &others,
        "the pane's own HEAD moving did not count again",
        || others.tally(&key).is_some_and(|tally| tally.ahead == 0),
    );
}

/// An index rewritten with nothing in it changed, as `git status` does after a
/// file is touched, counts nothing and wakes nothing.
#[test]
fn restat_quiet() {
    let scratch = three_trees("others-restat");
    let (others, woken) = started(&scratch);
    let key = key_of(&others, "one");
    others.show(true);
    until(&others, "the worktrees were never counted", || {
        others.tally(&key).is_some()
    });
    // A touched file is a tree write, counted; the index rewrite after it is not.
    let touched = std::fs::File::options()
        .write(true)
        .open(scratch.path_of("one/a.txt"))
        .expect("open");
    touched
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(60))
        .expect("touch");
    drop(touched);
    std::thread::sleep(IDLE * 2);
    let index = scratch.path_of(".git/worktrees/one/index");
    let written = || {
        std::fs::metadata(&index)
            .and_then(|meta| meta.modified())
            .ok()
    };
    let (reads, before, was) = (
        others.tally_reads(),
        woken.load(Ordering::SeqCst),
        written(),
    );
    scratch.git(&["-C", "one", "status", "--porcelain"]);
    assert_ne!(written(), was, "git status left the index as it was");
    std::thread::sleep(IDLE * 2);
    assert_eq!(others.tally_reads(), reads, "a rewritten index was counted");
    assert_eq!(
        woken.load(Ordering::SeqCst),
        before,
        "a rewritten index woke the pane"
    );
}

/// A hidden menu counts nothing.
#[test]
fn hidden_tally_quiet() {
    let scratch = three_trees("others-tally-hidden");
    let (others, _) = started(&scratch);
    std::fs::write(scratch.path_of("one/a.txt"), "x\ny\n").expect("write");
    scratch.git(&["-C", "one", "commit", "-qam", "more"]);
    std::thread::sleep(IDLE * 2);
    assert_eq!(others.tally_reads(), 0, "a hidden menu counted");
}

/// The pane's own `HEAD` moving after the index write that woke the count, in
/// the same step, still counts every worktree again.
#[test]
fn own_head_late() {
    let scratch = three_trees("others-own-head-late");
    scratch.write("one/b.txt", "b\n");
    scratch.git(&["-C", "one", "add", "b.txt"]);
    scratch.git(&["-C", "one", "commit", "-qm", "b"]);
    let (others, _) = started(&scratch);
    let key = key_of(&others, "one");
    others.show(true);
    until(&others, "the commit was never counted", || {
        others.tally(&key).is_some_and(|tally| tally.ahead == 1)
    });
    scratch.write("c.txt", "c\n");
    scratch.git(&["add", "c.txt"]);
    std::thread::sleep(Duration::from_millis(300));
    scratch.git(&["update-ref", "refs/heads/main", "one"]);
    until(
        &others,
        "the pane's own HEAD moving late did not count again",
        || others.tally(&key).is_some_and(|tally| tally.ahead == 0),
    );
}

/// A main worktree whose folder is named `worktrees` is still counted again
/// when its index changes.
#[test]
fn worktrees_folder_staged() {
    let scratch = Scratch::new("others-worktrees-folder");
    let main = scratch.path_of("worktrees");
    std::fs::create_dir_all(&main).expect("mkdir");
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(&main)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(main.join("a.txt"), "x\n").expect("write");
    git(&["add", "a.txt"]);
    git(&["commit", "-qm", "first"]);
    git(&["worktree", "add", "-q", "-b", "one", "../one"]);
    let pane = vigia_core::Worktree::discover(scratch.path_of("one")).expect("discover");
    let others = Others::start(pane.workdir(), pane.common_dir(), None, |_| false, || {});
    until(&others, "the other worktrees never armed", || {
        others.arms() > 0
    });
    others.show(true);
    let key = others
        .list()
        .into_iter()
        .find(|other| other.workdir.ends_with("worktrees"))
        .expect("the main worktree is listed")
        .key()
        .to_path_buf();
    std::fs::write(main.join("a.txt"), "x\ny\n").expect("write");
    until(
        &others,
        "a write in the main worktree was never counted",
        || others.tally(&key).is_some_and(|tally| tally.added == 1),
    );
    // A late event for the write would count it again by itself.
    std::thread::sleep(IDLE * 2);
    git(&["add", "a.txt"]);
    until(
        &others,
        "staging in the main worktree was never counted",
        || others.tally(&key).is_some_and(|tally| tally.added == 0),
    );
}

/// What the pane hides is kept out of the counts.
#[test]
fn hidden_uncounted() {
    let scratch = three_trees("others-tally-hide");
    let (others, _) = started(&scratch);
    others.hide(Some(vigia_core::Hidden::new("lock").expect("pattern")));
    let key = key_of(&others, "one");
    others.show(true);
    std::fs::write(scratch.path_of("one/a.txt"), "x\ny\n").expect("write");
    std::fs::write(scratch.path_of("one/Cargo.lock"), "1\n2\n3\n").expect("write");
    until(&others, "the write was never counted", || {
        others.tally(&key).is_some_and(|tally| tally.added > 0)
    });
    std::thread::sleep(IDLE);
    assert_eq!(
        others.tally(&key).map(|tally| tally.added),
        Some(1),
        "a hidden file was counted"
    );
}

/// A write made while the menu was closed is counted when it opens again.
#[test]
fn reopen_recounts() {
    let scratch = three_trees("others-tally-reopen");
    let (others, _) = started(&scratch);
    let key = key_of(&others, "one");
    others.show(true);
    until(&others, "the worktrees were never counted", || {
        others.tally(&key).is_some()
    });
    others.show(false);
    std::thread::sleep(IDLE);
    std::fs::write(scratch.path_of("one/a.txt"), "x\ny\n").expect("write");
    std::thread::sleep(IDLE * 2);
    others.show(true);
    until(
        &others,
        "a write made while closed was never counted",
        || others.tally(&key).is_some_and(|tally| tally.added == 1),
    );
}

/// A menu closed inside a write's step leaves the arming thread asleep.
#[test]
fn closed_menu_idle() {
    let scratch = three_trees("others-closed-idle");
    let (others, _) = started(&scratch);
    let key = key_of(&others, "one");
    others.show(true);
    until(&others, "the worktrees were never counted", || {
        others.tally(&key).is_some()
    });
    std::fs::write(scratch.path_of("one/a.txt"), "x\ny\n").expect("write");
    // Inside the step: the write is heard, its count not yet due.
    std::thread::sleep(Duration::from_millis(300));
    others.show(false);
    std::thread::sleep(IDLE * 2);
    let passes = others.passes();
    std::thread::sleep(IDLE);
    assert_eq!(
        others.passes(),
        passes,
        "the arming thread kept waking with the menu closed"
    );
}

/// Set `path`'s modification time `secs` seconds into the past.
fn aged(path: &std::path::Path, secs: u64) {
    let file = std::fs::File::options()
        .write(true)
        .open(path)
        .expect("open");
    file.set_modified(std::time::SystemTime::now() - Duration::from_secs(secs))
        .expect("age");
}

/// The cursor's worktree lists its files, the most recently written first, and
/// at most five, with the rest counted.
#[test]
fn files_listed() {
    let scratch = three_trees("others-files");
    for at in 0..7 {
        let path = scratch.path_of(&format!("one/f{at}.txt"));
        std::fs::write(&path, "a\nb\n").expect("write");
        aged(&path, 100 - at * 10);
    }
    std::fs::write(scratch.path_of("one/a.txt"), "x\ny\n").expect("write");
    aged(&scratch.path_of("one/a.txt"), 5);
    let (others, _) = started(&scratch);
    let key = key_of(&others, "one");
    others.show(true);
    others.focus(Some(&key));
    until(&others, "the files were never listed", || {
        others.files().is_some_and(|files| files.key == key)
    });
    let files = others.files().expect("listed");
    let paths: Vec<&str> = files.rows.iter().map(|row| row.path.as_str()).collect();
    assert_eq!(paths, ["a.txt", "f6.txt", "f5.txt", "f4.txt", "f3.txt"]);
    assert_eq!(files.more, 3, "the files past five were not counted");
    assert_eq!(files.rows[0].churn, Some((1, 0)));
    assert_eq!(files.rows[1].kind, vigia_core::ChangeKind::Added);
    assert_eq!(files.rows[1].churn, Some((2, 0)));
}

/// Moving the cursor lists the new worktree's files, and the pane's own lists
/// none.
#[test]
fn files_follow_focus() {
    let scratch = three_trees("others-files-focus");
    std::fs::write(scratch.path_of("two/b.txt"), "b\n").expect("write");
    let (others, _) = started(&scratch);
    let (one, two) = (key_of(&others, "one"), key_of(&others, "two"));
    others.show(true);
    others.focus(Some(&one));
    until(&others, "the first worktree was never listed", || {
        others.files().is_some_and(|files| files.key == one)
    });
    others.focus(Some(&two));
    until(&others, "the second worktree was never listed", || {
        others
            .files()
            .is_some_and(|files| files.key == two && files.rows.len() == 1)
    });
    others.focus(Some(others.own_key()));
    until(&others, "the pane's own worktree listed files", || {
        others.files().is_none()
    });
}

/// A write in the cursor's worktree lists its files again.
#[test]
fn files_refreshed() {
    let scratch = three_trees("others-files-write");
    let (others, _) = started(&scratch);
    let key = key_of(&others, "one");
    others.show(true);
    others.focus(Some(&key));
    until(&others, "the files were never listed", || {
        others.files().is_some_and(|files| files.key == key)
    });
    std::fs::write(scratch.path_of("one/new.txt"), "n\n").expect("write");
    until(&others, "a new file was never listed", || {
        others
            .files()
            .is_some_and(|files| files.rows.iter().any(|row| row.path == "new.txt"))
    });
}

/// Files written at the same moment are listed by path, and a binary file
/// shows no counts.
#[test]
fn files_tied() {
    let scratch = three_trees("others-files-tied");
    let at = std::time::SystemTime::now() - Duration::from_secs(30);
    for name in ["c.txt", "b.bin", "a2.txt"] {
        let path = scratch.path_of(&format!("one/{name}"));
        let body: &[u8] = if name.ends_with(".bin") {
            b"\0\x01\x02\0"
        } else {
            b"t\n"
        };
        std::fs::write(&path, body).expect("write");
        std::fs::File::options()
            .write(true)
            .open(&path)
            .expect("open")
            .set_modified(at)
            .expect("age");
    }
    let (others, _) = started(&scratch);
    let key = key_of(&others, "one");
    others.show(true);
    others.focus(Some(&key));
    until(&others, "the files were never listed", || {
        others.files().is_some_and(|files| files.key == key)
    });
    let files = others.files().expect("listed");
    let paths: Vec<&str> = files.rows.iter().map(|row| row.path.as_str()).collect();
    assert_eq!(paths, ["a2.txt", "b.bin", "c.txt"]);
    assert_eq!(files.rows[1].churn, None, "a binary file showed counts");
}

/// Dropping `Others` ends its threads and watches, so a pane that opens another
/// worktree keeps nothing of the last one's.
#[test]
fn dropped_stops() {
    let scratch = three_trees("others-dropped");
    let (others, woken) = started(&scratch);
    others.show(true);
    drop(others);
    let deadline = Instant::now() + support::ceiling(SETTLE);
    while Arc::strong_count(&woken) > 1 {
        assert!(
            Instant::now() < deadline,
            "a dropped `Others` still holds its wake: {} holders",
            Arc::strong_count(&woken)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let before = woken.load(Ordering::SeqCst);
    std::fs::write(scratch.path_of("one/a.txt"), "z\n").expect("write");
    std::thread::sleep(IDLE);
    assert_eq!(
        woken.load(Ordering::SeqCst),
        before,
        "a dropped `Others` woke the pane"
    );
}

/// While the rows are shown, the listing is read again with nothing heard.
#[test]
fn shown_rereads() {
    let scratch = three_trees("others-shown-rereads");
    let (others, _) = started(&scratch);
    others.show(true);
    std::thread::sleep(IDLE);
    let refreshes = others.refreshes();
    until(
        &others,
        "the shown rows never read the listing again",
        || others.refreshes() > refreshes,
    );
}

/// The pane's own index moving reads the listing again, with the rows closed.
#[test]
fn own_index_rereads() {
    let scratch = three_trees("others-own-index");
    let (others, _) = started(&scratch);
    let refreshes = others.refreshes();
    scratch.write("b.txt", "b\n");
    scratch.git(&["add", "b.txt"]);
    until(
        &others,
        "the pane's own index did not read the listing again",
        || others.refreshes() > refreshes,
    );
}

/// A re-read asked for is done and counted, and lists what is there.
#[test]
fn reread_counts() {
    let scratch = three_trees("others-reread");
    let (others, _) = started(&scratch);
    let rereads = others.rereads();
    others.reread();
    until(&others, "the re-read asked for was never done", || {
        others.rereads() > rereads
    });
    assert_eq!(others.list().len(), 2, "the re-read lost a worktree");
}

/// A linked worktree's own index moving reads the listing again too.
#[test]
fn linked_index_rereads() {
    let scratch = three_trees("others-linked-index");
    let main = scratch.worktree();
    let others = Others::start(
        &scratch.path_of("one"),
        main.common_dir(),
        None,
        |_| false,
        || {},
    );
    until(&others, "the other worktrees never armed", || {
        others.arms() > 0
    });
    std::thread::sleep(IDLE);
    let refreshes = others.refreshes();
    scratch.write("one/b.txt", "b\n");
    scratch.git(&["-C", "one", "add", "b.txt"]);
    until(
        &others,
        "the linked worktree's index did not read the listing again",
        || others.refreshes() > refreshes,
    );
}

/// The sessions in other worktrees, of any repository, are offered while they
/// listen, each once, and none that works here.
#[test]
fn away_agents_read() {
    let scratch = three_trees("others-away");
    let far = Scratch::new("others-away-far");
    far.write("a.txt", "a\n");
    far.commit_all("initial");
    let state = scratch.path_of("state");
    let one = scratch.path_of("one");
    let place = |id: &str, tree: &std::path::Path, socket: &str, at: u64| {
        let registry = vigia_core::Registry::open(&state, tree).expect("registry");
        registry
            .put(&vigia_core::Registration {
                session: id.to_owned(),
                socket: socket.to_owned(),
                token: "token".to_owned(),
                written: std::time::UNIX_EPOCH + Duration::from_secs(at),
            })
            .expect("register");
        vigia_core::Whereabouts::open(&state)
            .set(id, tree, tree.to_str().expect("UTF-8"))
            .expect("place");
    };
    place("here", scratch.root(), "here.sock", 1);
    place("linked", &one, "linked.sock", 3);
    place("far", far.root(), "far.sock", 2);
    place("dead", far.root(), "dead.sock", 4);
    place("cleared", far.root(), "far.sock", 1);
    // Cleared while it worked elsewhere, and now here.
    place("was-away", far.root(), "here.sock", 0);
    // Cleared while it worked here, and now elsewhere.
    place("was-here", scratch.root(), "gone.sock", 1);
    place("moved", far.root(), "gone.sock", 5);
    vigia_core::Servers::open(&state)
        .add("far.sock", 1)
        .expect("a server");

    let (others, _) = started_with(&scratch, Some(state.clone()));
    others.show(true);
    until(&others, "the sessions were never read", || {
        others.agent_reads() > 0
    });
    others.offer_away(|socket| socket != "dead.sock");
    others.want_sessions(true);
    until(&others, "no agent elsewhere was read", || {
        !others.away().is_empty()
    });
    let away = others.away();
    let found: Vec<(&str, bool)> = away
        .iter()
        .map(|it| (it.agent.id.as_str(), it.answers))
        .collect();
    assert_eq!(found, [("far", true), ("linked", false), ("moved", false)]);
    assert_eq!(
        away[0].workdir,
        fs::canonicalize(far.root()).expect("canonical")
    );

    place("linked", scratch.root(), "linked.sock", 3);
    until(&others, "a session that came here stayed elsewhere", || {
        others.away().len() == 2
    });
}

/// The worktree menu alone asks no session elsewhere whether it runs.
#[test]
fn away_agents_unasked() {
    let scratch = three_trees("others-away-unasked");
    let state = scratch.path_of("state");
    let one = scratch.path_of("one");
    register(&state, &one, SESSION);
    vigia_core::Whereabouts::open(&state)
        .set(SESSION, &one, one.to_str().expect("UTF-8"))
        .expect("place");
    let (others, _) = started_with(&scratch, Some(state));
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    others.offer_away(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        true
    });
    let reads = others.agent_reads();
    others.show(true);
    until(&others, "the rows were never read", || {
        others.agent_reads() > reads
    });
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    others.want_sessions(true);
    until(&others, "the wanted sessions were not read", || {
        others.away().len() == 1
    });
}

/// Each worktree's agents are read with its sessions, and one that starts while
/// the menu is open wakes the pane.
#[test]
fn agents_listed_by_worktree() {
    let scratch = three_trees("others-subagents");
    let state = scratch.path_of("state");
    let (one, two) = (scratch.path_of("one"), scratch.path_of("two"));
    register(&state, scratch.root(), SESSION);
    let main = scratch.root().to_str().expect("UTF-8");
    vigia_core::Whereabouts::open(&state)
        .set(SESSION, scratch.root(), main)
        .expect("place");
    let agents = vigia_core::Subagents::open(&state);
    let start = |id: &str, tree: &std::path::Path| {
        let cwd = tree.to_str().expect("UTF-8");
        let done = agents.start(id, SESSION, "general-purpose", tree, cwd);
        assert!(done.expect("start"));
    };
    start("a1", &one);
    let (others, woken) = started_with(&scratch, Some(state));
    others.show(true);
    let key = |tree: &std::path::Path| vigia_core::worktree_key(tree);
    let named = |tree: &std::path::Path| -> Vec<String> {
        let found = others.subagents(&key(tree)).into_iter();
        found.map(|agent| agent.id).collect()
    };
    until(&others, "the agent was not read", || named(&one) == ["a1"]);
    assert!(named(&two).is_empty() && named(scratch.root()).is_empty());
    assert_eq!(others.agents(&key(scratch.root())).len(), 1);
    assert!(others.agents(&key(&one)).is_empty());

    std::thread::sleep(IDLE);
    let before = woken.load(Ordering::SeqCst);
    start("a2", &two);
    until(&others, "an agent that started was not heard", || {
        named(&two) == ["a2"] && woken.load(Ordering::SeqCst) > before
    });
}

/// Three linked worktrees, `up` one commit ahead of its upstream, `down` one
/// behind and `flat` level, and one more each with no upstream (`bare`), an
/// upstream that is gone (`gone`) and no branch (`loose`).
fn tracked_trees(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write("a.txt", "x\n");
    scratch.commit_all("first");
    for tree in ["up", "down", "flat", "bare", "gone"] {
        scratch.git(&["worktree", "add", "-q", "-b", tree, tree]);
    }
    scratch.git(&["worktree", "add", "-q", "--detach", "loose"]);
    for branch in ["up", "down", "flat", "gone"] {
        scratch.track(branch);
    }
    scratch.git(&["update-ref", "-d", "refs/remotes/origin/gone"]);
    commit_in(&scratch, "up");
    let theirs = apart(&scratch, "HEAD", "theirs");
    fetched(&scratch, "down", &theirs);
    scratch.settled()
}

fn commit_in(scratch: &Scratch, tree: &str) {
    scratch.git(&["-C", tree, "commit", "-q", "--allow-empty", "-m", "more"]);
}

/// The marks `others` has for `tree`: nothing until counted, then ahead and behind.
fn drift_in(others: &Others, tree: &str) -> Option<Option<(u32, u32)>> {
    let counted = others.drift_of(&key_of(others, tree))?;
    Some(counted.drift.map(|drift| (drift.ahead, drift.behind)))
}

/// `others` with the rows shown and every drift of [`tracked_trees`] counted.
fn drifts_shown(scratch: &Scratch) -> (Others, Arc<AtomicU64>) {
    let (others, woken) = started(scratch);
    others.show(true);
    until(&others, "the drifts were never counted", || {
        let trees = ["up", "down", "flat", "bare", "gone", "loose"];
        trees.iter().all(|tree| drift_in(&others, tree).is_some())
    });
    (others, woken)
}

/// Wait for the end of `looks` timed looks. With no session changing, nothing
/// else moves `agent_reads`.
fn looked(others: &Others, looks: u64) {
    let from = others.agent_reads();
    until(others, "no timed look", || {
        others.agent_reads() > from + looks
    });
}

#[test]
fn marks_three_states() {
    let scratch = tracked_trees("others-marks");
    let (others, _) = drifts_shown(&scratch);
    assert_eq!(drift_in(&others, "up"), Some(Some((1, 0))));
    assert_eq!(drift_in(&others, "down"), Some(Some((0, 1))));
    assert_eq!(drift_in(&others, "flat"), Some(Some((0, 0))));
}

#[test]
fn marks_absent() {
    let scratch = tracked_trees("others-marks-absent");
    let (others, _) = drifts_shown(&scratch);
    for tree in ["bare", "gone", "loose"] {
        assert_eq!(drift_in(&others, tree), Some(None), "{tree}");
    }
}

#[test]
fn marks_follow_commit() {
    let scratch = tracked_trees("others-marks-commit");
    let (others, woken) = drifts_shown(&scratch);
    let before = woken.load(Ordering::SeqCst);
    commit_in(&scratch, "flat");
    until(&others, "a commit was never counted", || {
        drift_in(&others, "flat") == Some(Some((1, 0)))
    });
    assert!(woken.load(Ordering::SeqCst) > before, "it woke nothing");
}

/// A push and a fetch write only a remote-tracking ref, which no watch here sees.
#[test]
fn marks_follow_push() {
    let scratch = tracked_trees("others-marks-push");
    let (others, woken) = drifts_shown(&scratch);
    std::thread::sleep(IDLE);
    let before = woken.load(Ordering::SeqCst);
    fetched(&scratch, "up", "up");
    until(&others, "a push was never counted", || {
        drift_in(&others, "up") == Some(Some((0, 0)))
    });
    fetched(&scratch, "flat", "up");
    until(&others, "a fetch was never counted", || {
        drift_in(&others, "flat") == Some(Some((0, 1)))
    });
    assert!(woken.load(Ordering::SeqCst) > before, "neither woke it");
}

/// `git push -u` writes the upstream into the config of a repository held open.
#[test]
fn marks_follow_config() {
    let scratch = tracked_trees("others-marks-config");
    let (others, _) = drifts_shown(&scratch);
    commit_in(&scratch, "bare");
    scratch.git(&["branch", "-q", "--set-upstream-to=origin/flat", "bare"]);
    until(&others, "a new upstream was never counted", || {
        drift_in(&others, "bare") == Some(Some((1, 0)))
    });
}

/// With nothing moved a look counts nothing and wakes nothing, and with the rows
/// hidden nothing is looked at.
#[test]
fn marks_idle() {
    let scratch = tracked_trees("others-marks-idle");
    let (others, woken) = drifts_shown(&scratch);
    looked(&others, 1);
    let (counts, wakes) = (others.drift_counts(), woken.load(Ordering::SeqCst));
    looked(&others, 2);
    assert_eq!(others.drift_counts(), counts, "an idle look counted");
    assert_eq!(woken.load(Ordering::SeqCst), wakes, "an idle look woke it");

    // An amend moves `HEAD` and leaves the marks as they were.
    let head = |others: &Others| {
        let counted = others.drift_of(&key_of(others, "up"))?;
        Some(counted.drift?.head)
    };
    let was = head(&others);
    let amend = ["commit", "-q", "--amend", "--allow-empty", "-m", "again"];
    scratch.git(&[&["-C", "up"][..], &amend].concat());
    until(&others, "the amend was never counted", || {
        head(&others) != was
    });

    others.show(false);
    std::thread::sleep(IDLE);
    commit_in(&scratch, "flat");
    std::thread::sleep(IDLE * 5);
    assert_eq!(drift_in(&others, "flat"), Some(Some((0, 0))), "hidden");
    others.show(true);
    until(&others, "opening again did not count it", || {
        drift_in(&others, "flat") == Some(Some((1, 0)))
    });
}

/// A worktree whose status walk fails has no tally and still has its marks.
#[test]
fn marks_survive_failed_walk() {
    let scratch = tracked_trees("others-marks-failed");
    let index = scratch.path_of(".git/worktrees/up/index");
    std::fs::write(index, [b'x'; 200]).expect("break the index");
    let (others, _) = drifts_shown(&scratch);
    let tally = others.tally(&key_of(&others, "up"));
    assert!(tally.is_none(), "the walk did not fail");
    assert_eq!(drift_in(&others, "up"), Some(Some((1, 0))));
}

/// A worktree removed and added again at its folder, on another branch, has the
/// marks of that branch.
#[test]
fn marks_remade() {
    let scratch = tracked_trees("others-marks-remade");
    let (others, _) = drifts_shown(&scratch);
    scratch.git(&["worktree", "remove", "--force", "up"]);
    scratch.git(&["worktree", "remove", "--force", "down"]);
    scratch.git(&["worktree", "add", "-q", "up", "down"]);
    until(&others, "the new worktree was never counted", || {
        let list = others.list();
        list.iter().any(|other| name(other) == "up")
            && drift_in(&others, "up") == Some(Some((0, 1)))
    });
}

/// A worktree read while git was still making it is read again once it is
/// whole. Found upward from its folder, it would be the worktree around it.
#[test]
fn half_made_counted() {
    for part in [
        "up/.git",
        ".git/worktrees/up/commondir",
        ".git/worktrees/up/HEAD",
    ] {
        let scratch = tracked_trees("others-half-made");
        scratch.write("a.txt", "x\ny\nz\n");
        let part = scratch.path_of(part);
        let aside = scratch.path_of(".git/aside");
        std::fs::rename(&part, &aside).expect("unmake it");
        // Git makes a file before it writes it.
        if part.ends_with("commondir") {
            std::fs::write(&part, "").expect("an empty file");
        }
        let (others, _) = started(&scratch);
        others.show(true);
        until(&others, "the others were never counted", || {
            drift_in(&others, "down") == Some(Some((0, 1)))
        });
        looked(&others, 1);
        let key = key_of(&others, "up");
        let reach = |others: &Others| {
            let up = |other: &Other| other.key() == key;
            others
                .list()
                .iter()
                .find(|other| up(other))
                .map(|other| (other.reach, other.coverage))
        };
        assert_eq!(
            reach(&others),
            Some((Reach::Unreadable, Coverage::Unwatched)),
            "without {}",
            part.display()
        );
        assert_eq!(others.tally(&key), None, "another worktree's lines");
        assert_eq!(others.drift_of(&key), None, "another worktree's marks");
        std::fs::rename(&aside, &part).expect("make it whole");
        until(&others, "the whole worktree was never counted", || {
            drift_in(&others, "up") == Some(Some((1, 0)))
                && others
                    .tally(&key)
                    .is_some_and(|tally| (tally.files, tally.ahead) == (0, 1))
        });
        assert_eq!(reach(&others), Some((Reach::Open, Coverage::Files)));
    }
}

/// Deepening a shallow clone moves neither commit and changes the count.
#[test]
fn marks_follow_shallow() {
    let scratch = tracked_trees("others-marks-shallow");
    commit_in(&scratch, "up");
    commit_in(&scratch, "up");
    let cut = scratch.git(&["rev-parse", "up~1"]);
    let shallow = scratch.path_of(".git/shallow");
    std::fs::write(&shallow, &cut).expect("shallow");
    let (others, _) = drifts_shown(&scratch);
    assert_eq!(drift_in(&others, "up").flatten().map(|it| it.0), Some(2));
    std::fs::remove_file(&shallow).expect("deepen");
    until(&others, "the deeper history was never counted", || {
        drift_in(&others, "up") == Some(Some((3, 0)))
    });
}

/// A count that fails, here on a broken commit, reads as not counted and
/// not as level, and is taken again once it can be.
#[test]
fn marks_failed_count() {
    let scratch = tracked_trees("others-marks-missing");
    commit_in(&scratch, "up");
    let object = scratch.lose("up~1");
    std::fs::write(&object, "not a commit").expect("break it");
    let (others, _) = started(&scratch);
    others.show(true);
    until(&others, "the others were never counted", || {
        drift_in(&others, "down").is_some() && drift_in(&others, "flat").is_some()
    });
    looked(&others, 1);
    assert_eq!(drift_in(&others, "up"), None, "a failed count read as done");
    std::fs::remove_file(&object).expect("clear it");
    std::fs::rename(scratch.path_of(".git/aside"), &object).expect("bring it back");
    until(&others, "the failed count was never taken again", || {
        drift_in(&others, "up") == Some(Some((2, 0)))
    });
}

fn ids<const N: usize>(ids: [&str; N]) -> std::collections::HashSet<String> {
    ids.map(str::to_owned).into()
}

/// A pane that asks after an agent pays one read for it, and none while nothing
/// changes.
#[test]
fn sought_agent_read_once() {
    let scratch = three_trees("others-sought-once");
    let state = scratch.path_of("state");
    register(&state, scratch.root(), SESSION);
    let (others, _) = started_with(&scratch, Some(state));
    others.seek(ids(["gone"]));
    others.want_sessions(true);
    until(&others, "the sought agent was never looked for", || {
        others.ended() == ids(["gone"])
    });
    assert!(others.seek(ids(["gone"])), "the read did not answer for it");
    std::thread::sleep(IDLE);
    let reads = others.agent_reads();
    // A pane asks on every paint.
    for _ in 0..20 {
        assert!(others.seek(ids(["gone", SESSION])), "listed, and not known");
    }
    std::thread::sleep(IDLE);
    assert_eq!(others.agent_reads(), reads, "read again for nothing");

    assert!(!others.seek(ids(["gone", "more"])), "answered for unread");
    for _ in 0..20 {
        others.seek(ids(["gone", "more"]));
    }
    until(&others, "the second agent was never looked for", || {
        others.ended() == ids(["gone", "more"])
    });
    std::thread::sleep(IDLE);
    assert_eq!(others.agent_reads(), reads + 1, "more than one read");
}

/// An agent the pane first asks after while a read is under way is not ended by
/// that read, which can have looked before it registered.
#[test]
fn late_agent_not_ended() {
    let scratch = three_trees("others-late-agent");
    let state = scratch.path_of("state");
    let one = scratch.path_of("one");
    at_work(&state, &one, SESSION);
    let (others, _) = started_with(&scratch, Some(state.clone()));
    // Asked in the middle of a read, so it can be held there.
    let (entered, inside) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = std::sync::Mutex::new(held);
    others.offer_away(move |_| {
        let _ = entered.send(());
        let _ = held.lock().expect("held").recv();
        true
    });
    others.seek(ids(["gone"]));
    others.want_sessions(true);
    inside.recv().expect("no read began");
    let reads = others.agent_reads();
    others.seek(ids(["gone", "late"]));
    release.send(()).expect("release");
    until(&others, "the read never landed", || {
        others.agent_reads() == reads + 1
    });
    assert_eq!(others.ended(), ids(["gone"]));
    // Registered before the read its asking costs.
    register(&state, scratch.root(), "late");
    drop(release);
    until(&others, "the late agent was never looked for", || {
        others.seek(ids(["gone", "late"]))
    });
    assert_eq!(others.ended(), ids(["gone"]));
}

/// While the registrations cannot be read, an ended agent stays ended and one
/// found running does not, and the read is made again a few times only.
#[test]
fn failed_read_keeps_ended() {
    let scratch = three_trees("others-read-fails");
    let state = scratch.path_of("state");
    at_work(&state, &scratch.path_of("one"), "dead");
    let (others, _) = started_with(&scratch, Some(state.clone()));
    others.offer_away(|_| false);
    others.seek(ids(["gone", SESSION]));
    others.want_sessions(true);
    until(&others, "nobody had ended", || {
        others.ended() == ids(["gone", SESSION])
    });
    // First, so no read succeeds between the two steps below.
    let marks = unreadable(&state);
    let places = vigia_core::Whereabouts::open(&state).dir().to_path_buf();
    let _ = fs::remove_dir_all(&places);
    fs::create_dir_all(places.parent().expect("a parent")).expect("state");
    fs::write(&places, "not a folder").expect("block");
    register(&state, scratch.root(), SESSION);
    until(&others, "a running agent stayed ended", || {
        others.ended() == ids(["gone"])
    });
    let reads = others.agent_reads();
    std::thread::sleep(std::time::Duration::from_secs(5));
    let after = others.agent_reads();
    assert!(after > reads, "a failed read was not made again");
    assert_eq!(others.ended(), ids(["gone"]), "the mark went");
    assert_eq!(others.silent(), ids(["dead"]), "a killed one came back");
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert_eq!(others.agent_reads(), after, "it never gave up");
    fs::remove_file(&places).expect("unblock");
    fs::remove_file(&marks).expect("unblock");
}

/// `tree` with the session `id` at work in it, on a socket of its own.
fn at_work(state: &std::path::Path, tree: &std::path::Path, id: &str) {
    let registry = vigia_core::Registry::open(state, tree).expect("registry");
    registry
        .put(&vigia_core::Registration {
            session: id.to_owned(),
            socket: format!("{id}.sock"),
            token: "token".to_owned(),
            written: std::time::SystemTime::now(),
        })
        .expect("register");
    vigia_core::Whereabouts::open(state)
        .set(id, tree, tree.to_str().expect("UTF-8"))
        .expect("place");
}

/// A killed session elsewhere is told apart from one that ended, and an agent
/// goes by the session that started it, having no socket to ask.
#[test]
fn killed_elsewhere_silent() {
    let scratch = three_trees("others-silent");
    let far = Scratch::new("others-silent-far");
    far.write("a.txt", "a\n");
    far.commit_all("initial");
    let state = scratch.path_of("state");
    let (one, two) = (scratch.path_of("one"), scratch.path_of("two"));
    at_work(&state, scratch.root(), "dead-here");
    at_work(&state, &one, "dead-beside");
    at_work(&state, far.root(), "dead-far");
    at_work(&state, far.root(), "live");
    // On the socket of one that runs, as after a `/clear` whose end was not told.
    let cleared = vigia_core::Registration {
        session: "cleared".to_owned(),
        socket: "live.sock".to_owned(),
        token: "token".to_owned(),
        written: std::time::UNIX_EPOCH,
    };
    at_work(&state, far.root(), "cleared");
    vigia_core::Registry::open(&state, far.root())
        .and_then(|registry| registry.put(&cleared))
        .expect("register");
    let agents = vigia_core::Subagents::open(&state);
    let start = |id: &str, session: &str, tree: &std::path::Path| {
        let cwd = tree.to_str().expect("UTF-8");
        let done = agents.start(id, session, "Explore", tree, cwd);
        assert!(done.expect("start"));
    };
    start("a1", "live", scratch.root());
    start("a2", "live", &two);
    start("a3", "dead-far", &two);
    start("a4", "live", &one);
    agents.finish("a4").expect("finish");
    // At work there by path, from its session's folder.
    let cwd = far.root().to_str().expect("UTF-8");
    let by_path = agents.start("a5", "live", "Explore", &two, cwd);
    assert!(by_path.expect("start"));
    // Back beside its session, which was killed since.
    start("a6", "dead-far", &two);
    let back = agents.start("a6", "dead-far", "Explore", far.root(), cwd);
    assert!(!back.expect("back"));

    let (others, woken) = started_with(&scratch, Some(state));
    let killed = Arc::new(std::sync::Mutex::new(false));
    let is_killed = Arc::clone(&killed);
    others.offer_away(move |socket| match socket {
        "live.sock" => !*is_killed.lock().expect("killed"),
        socket => !socket.starts_with("dead"),
    });
    let sought = ids(["dead-here", "dead-beside", "dead-far", "live", "cleared"]);
    let started = ids(["a1", "a2", "a3", "a4", "a5", "a6"]);
    others.seek(&sought | &started);
    others.want_sessions(true);
    until(&others, "nobody was asked", || !others.silent().is_empty());
    assert_eq!(others.silent(), ids(["dead-beside", "dead-far", "a3"]));
    assert_eq!(others.ended(), ids(["a4", "a6"]), "not those that ended");

    // The next session that registers has them asked again.
    *killed.lock().expect("killed") = true;
    let before = woken.load(Ordering::SeqCst);
    register(&scratch.path_of("state"), scratch.root(), SESSION);
    until(&others, "a kill was not seen", || {
        others.silent() == &(&sought | &started) - &ids(["dead-here", "a4", "a6"])
    });
    assert!(woke(&woken, before), "it woke nothing");

    // Asked nobody, so an old answer does not stand for one resumed since.
    others.show(true);
    others.want_sessions(false);
    until(&others, "an old answer stood", || {
        others.silent().is_empty()
    });
}

/// An agent back at work beside its session goes on as it, and one that finished
/// has ended.
#[test]
fn agent_back_not_ended() {
    let scratch = three_trees("others-agent-back");
    let state = scratch.path_of("state");
    let one = scratch.path_of("one");
    at_work(&state, &one, "live");
    let agents = vigia_core::Subagents::open(&state);
    let start = |id: &str, tree: &std::path::Path| {
        let cwd = one.to_str().expect("UTF-8");
        agents.start(id, "live", "Explore", tree, cwd)
    };
    assert!(start("a1", scratch.root()).expect("start"));
    assert!(start("a2", scratch.root()).expect("start"));
    let (others, _) = started_with(&scratch, Some(state));
    others.offer_away(|_| true);
    others.seek(ids(["a1", "a2"]));
    others.want_sessions(true);
    let running = || others.subagents(others.own_key()).len();
    until(&others, "the agents were never read", || running() == 2);
    assert!(!start("a1", &one).expect("back"), "still on record");
    agents.finish("a2").expect("finish");
    until(&others, "nobody finished", || others.ended() == ids(["a2"]));
    until(&others, "it went on as nobody", || {
        others.went_on("a1").as_deref() == Some("live")
    });
    assert_eq!(others.ended(), ids(["a2"]));
    assert_eq!(others.went_on("a2"), None);
    // The next to finish there takes the record of the one before. Asked after too,
    // or its mark would hang on whether a read came between its start and its end.
    others.seek(ids(["a1", "a2", "a3"]));
    assert!(start("a3", scratch.root()).expect("start"));
    agents.finish("a3").expect("finish");
    assert!(agents.get("a2").is_none(), "still on record");
    until(&others, "the third never finished", || {
        let here = others.subagents(others.own_key());
        here.iter().any(|it| it.id == "a3" && !it.runs())
    });
    assert_eq!(others.ended(), ids(["a2", "a3"]));
    assert_eq!(others.went_on("a2"), None, "it finished");
    // Marked as ended before what it went on as was known.
    others.seek(ids(["a1", "a2", "a3", "old"]));
    until(&others, "one never registered did not end", || {
        others.ended() == ids(["a2", "a3", "old"])
    });
    let lineage = vigia_core::Lineage::open(&scratch.path_of("state"));
    lineage.put("old", "live").expect("lineage");
    others.want_sessions(false);
    others.want_sessions(true);
    until(&others, "the mark stuck", || {
        others.went_on("old").as_deref() == Some("live")
    });
    assert_eq!(others.ended(), ids(["a2", "a3"]));
}

/// An agent that ended with its session stays ended when that is resumed.
#[test]
fn agent_ends_with_session() {
    let scratch = three_trees("others-agent-session");
    let state = scratch.path_of("state");
    let one = scratch.path_of("one");
    at_work(&state, &one, "live");
    let agents = vigia_core::Subagents::open(&state);
    let cwd = one.to_str().expect("UTF-8");
    let started = agents.start("a1", "live", "Explore", scratch.root(), cwd);
    assert!(started.expect("start"));
    let (others, _) = started_with(&scratch, Some(state.clone()));
    others.offer_away(|_| true);
    others.seek(ids(["a1"]));
    others.want_sessions(true);
    until(&others, "the agent was never read", || {
        others.subagents(others.own_key()).len() == 1
    });
    let registry = vigia_core::Registry::open(&state, &one).expect("registry");
    registry.remove("live").expect("end");
    agents.end("live").expect("end");
    // Its session too, when one read finds both gone.
    until(&others, "it did not end", || others.ended().contains("a1"));
    at_work(&state, &one, "live");
    let key = key_of(&others, "one");
    // A read under way when it ended can still list it, and marks it as ended.
    until(&others, "the session was not resumed", || {
        !others.ended().contains("live") && others.agents(&key).len() == 1
    });
    assert_eq!(
        others.went_on("a1"),
        None,
        "the box would go to its session"
    );
    assert_eq!(others.ended(), ids(["a1"]));
}

/// One the pane listed and never asked after is seen to end by the next read.
#[test]
fn listed_agent_ends() {
    let scratch = three_trees("others-listed-ends");
    let state = scratch.path_of("state");
    register(&state, scratch.root(), SESSION);
    // What each read marked: with nobody asking after it, the mark goes with the
    // next read, which can come before a look from here.
    let reads = Arc::new(std::sync::Mutex::new(Vec::new()));
    let shared = Arc::new(std::sync::OnceLock::<std::sync::Weak<Others>>::new());
    let worktree = scratch.worktree();
    let wake = {
        let (reads, shared) = (Arc::clone(&reads), Arc::clone(&shared));
        move || {
            if let Some(others) = shared.get().and_then(std::sync::Weak::upgrade) {
                reads.lock().expect("reads").push(others.ended());
            }
        }
    };
    let others = Arc::new(Others::start(
        worktree.workdir(),
        worktree.common_dir(),
        Some(state.clone()),
        |_| false,
        wake,
    ));
    assert!(shared.set(Arc::downgrade(&others)).is_ok());
    others.want_sessions(true);
    until(&others, "the session was never listed", || {
        others.agents(others.own_key()).len() == 1
    });
    let registry = vigia_core::Registry::open(&state, scratch.root()).expect("registry");
    registry.remove(SESSION).expect("end");
    until(&others, "a listed agent never ended", || {
        reads.lock().expect("reads").contains(&ids([SESSION]))
    });
    others.seek(ids([SESSION]));
    until(&others, "one asked after lost its mark", || {
        others.ended() == ids([SESSION])
    });
}

/// The registrations made unreadable, in a folder no watch is on.
fn unreadable(state: &std::path::Path) -> PathBuf {
    let marks = state.join("sessions").join("lineage");
    fs::create_dir_all(marks.parent().expect("a parent")).expect("state");
    let _ = fs::remove_dir_all(&marks);
    fs::write(&marks, "not a folder").expect("block");
    marks
}

/// `others` with the sessions wanted, and nothing left to read.
fn reading(scratch: &Scratch, state: &std::path::Path) -> Others {
    register(state, scratch.root(), SESSION);
    let (others, _) = started_with(scratch, Some(state.to_path_buf()));
    others.want_sessions(true);
    until(&others, "the sessions were never read", || {
        others.agent_reads() > 0
    });
    std::thread::sleep(IDLE);
    others
}

/// With nothing heard after it, only the retry makes a failed read good.
#[test]
fn failed_read_retried() {
    let scratch = three_trees("others-made-again");
    let state = scratch.path_of("state");
    let others = reading(&scratch, &state);
    let marks = unreadable(&state);
    std::thread::sleep(IDLE);
    let reads = others.agent_reads();
    assert!(!others.seek(ids(["gone"])), "answered for unread");
    until(&others, "the new agent cost no read", || {
        others.agent_reads() > reads
    });
    assert!(others.ended().is_empty(), "the read did not fail");
    assert!(others.seek(ids(["gone"])), "a failed read was waited for");
    fs::remove_file(&marks).expect("unblock");
    until(&others, "the failed read was not made again", || {
        others.ended() == ids(["gone"])
    });
}

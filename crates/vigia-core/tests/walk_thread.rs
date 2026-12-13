//! The status walk's own thread: it ends when the walk is dropped, it exists
//! only while a walk runs, and a panic on it is left to the base hook.
//! One test, because the count of walk threads is shared by the process.
//! It runs with no global or system Git config: a Git LFS setup in either,
//! which Git for Windows installs, drains the walk before it is handed over,
//! and the test would then prove nothing.

mod support;

use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use support::Scratch;
use vigia_core::{ChangeOptions, Stage, live_walks, panic_next};

/// About ten times the longest a walk took to see its stop flag at its start,
/// on a tree of 110,000 folders, far larger than this fixture.
const ENDS_WITHIN: Duration = Duration::from_millis(250);

fn ended_within(bound: Duration) -> Option<Duration> {
    let start = Instant::now();
    while live_walks() > 0 {
        if start.elapsed() > bound {
            return None;
        }
        // Not `sleep`: on Windows its shortest wait is about 15 ms.
        std::thread::yield_now();
    }
    Some(start.elapsed())
}

#[test]
fn walk_thread() {
    let scratch = Scratch::new("walk-thread");
    let home = scratch.root().join(".home");
    std::fs::create_dir_all(&home).expect("home");
    // SAFETY: the only test in this binary, and no thread has started yet.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_CONFIG_HOME", &home);
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
    }
    let start = Instant::now();
    let step = |name: &str| eprintln!("step: {name} at {:?}", start.elapsed());
    for n in 0..5_000 {
        // One content, so the commit hashes and writes one blob.
        scratch.write(&format!("d{}/f{n}.txt", n % 200), "x\n");
    }
    step("written");
    // Without fsync or gc: the commit is most of this test's time on Windows.
    let quick = ["-c", "core.fsync=none", "-c", "gc.auto=0"];
    scratch.git(&[&quick[..], &["add", "-A"]].concat());
    scratch.git(&[&quick[..], &["commit", "-q", "-m", "initial"]].concat());
    step("committed");
    for n in 0..200 {
        scratch.write(&format!("d{n}/new.txt"), "new\n");
    }
    let worktree = scratch.worktree();
    let streamed = || ChangeOptions {
        track_renames: false,
        ..ChangeOptions::default()
    };
    assert_eq!(live_walks(), 0, "a walk thread runs with no walk asked for");

    let started = Instant::now();
    let whole = worktree.changes_with(streamed()).expect("walk").count();
    let whole_took = started.elapsed();
    step("whole walk done");
    assert_eq!(whole, 200, "the fixture lists other than its new files");
    assert!(
        ended_within(ENDS_WITHIN).is_some(),
        "a finished walk's thread is still running"
    );

    step("first thread ended");
    // Dropped at once, while the walk still loads the index.
    let walk = worktree.changes_with(streamed()).expect("walk");
    assert_eq!(live_walks(), 1, "the walk did not start on its own thread");
    drop(walk);
    let ended = ended_within(ENDS_WITHIN)
        .unwrap_or_else(|| panic!("an abandoned walk's thread outlived {ENDS_WITHIN:?}"));
    assert!(
        ended < whole_took / 2,
        "an abandoned walk ran on: it ended after {ended:?}, and a whole walk takes {whole_took:?}"
    );

    step("abandoned walk ended");
    let listed = worktree.changes().expect("walk").count();
    assert_eq!(listed, 200, "the fixture lists other than its new files");
    assert!(
        ended_within(ENDS_WITHIN).is_some(),
        "a finished walk's thread is still running"
    );

    // As the app's base hook, which ends the process on any panic outside a
    // picture's catch.
    static UNCAUGHT: AtomicBool = AtomicBool::new(false);
    std::panic::set_hook(Box::new(|_| {
        if !vigia_core::catching() {
            UNCAUGHT.store(true, Ordering::SeqCst);
        }
    }));
    step("drained walk ended");
    panic_next(Stage::Walk);
    let walked = std::panic::catch_unwind(AssertUnwindSafe(|| {
        worktree
            .changes_with(streamed())
            .and_then(|changes| changes.collect::<Result<Vec<_>, _>>())
    }));
    drop(std::panic::take_hook());
    assert!(
        UNCAUGHT.load(Ordering::SeqCst),
        "the walk's panic was caught, where the base hook must end the process"
    );
    assert!(
        walked.is_err(),
        "a panicked walk reads as finished on the caller's thread"
    );
    assert!(
        ended_within(ENDS_WITHIN).is_some(),
        "a panicked walk's thread is counted as running"
    );
}

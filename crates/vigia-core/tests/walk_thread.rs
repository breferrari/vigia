//! The status walk's own thread: it ends when the walk is dropped, it exists
//! only while a walk runs, and a panic on it reaches the caller as an error.
//! One test, because the count of walk threads is shared by the process.
//! It runs with an empty HOME: a global Git LFS setup drains the walk before
//! it is handed over, and the test would then prove nothing.

mod support;

use std::time::{Duration, Instant};

use support::Scratch;
use vigia_core::{ChangeOptions, Stage, live_walks, panic_next};

/// About ten times the longest a walk took to see its stop flag at its start,
/// on 110,000 folders.
const ENDS_WITHIN: Duration = Duration::from_millis(250);

fn ended_within(bound: Duration) -> Option<Duration> {
    let start = Instant::now();
    while live_walks() > 0 {
        if start.elapsed() > bound {
            return None;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Some(start.elapsed())
}

#[test]
fn walk_thread() {
    let scratch = Scratch::new("walk-thread");
    // A global Git LFS setup makes the pane drain the walk before handing it
    // over, which leaves nothing to abandon.
    let home = scratch.root().join(".home");
    std::fs::create_dir_all(&home).expect("home");
    // SAFETY: the only test in this binary, and no thread has started yet.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_CONFIG_HOME", &home);
    }
    for n in 0..20_000 {
        scratch.write(&format!("d{}/f{n}.txt", n % 200), format!("{n}\n"));
    }
    scratch.commit_all("initial");
    for n in 0..200 {
        scratch.write(&format!("d{n}/new.txt"), "new\n");
    }
    let worktree = scratch.worktree();
    let streamed = || ChangeOptions {
        track_renames: false,
        ..ChangeOptions::default()
    };
    assert_eq!(live_walks(), 0, "a walk thread runs with no walk asked for");

    let start = Instant::now();
    let whole = worktree.changes_with(streamed()).expect("walk").count();
    let whole_took = start.elapsed();
    assert_eq!(whole, 200, "the fixture lists other than its new files");
    ended_within(ENDS_WITHIN);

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

    let listed = worktree.changes().expect("walk").count();
    assert_eq!(listed, 200, "the fixture lists other than its new files");
    assert!(
        ended_within(ENDS_WITHIN).is_some(),
        "a finished walk's thread is still running"
    );

    panic_next(Stage::Walk);
    let walked = worktree
        .changes_with(streamed())
        .and_then(|changes| changes.collect::<Result<Vec<_>, _>>());
    let error = walked.expect_err("a panic on the walk's thread reads as a finished walk");
    assert!(
        error.to_string().contains("the status walk panicked"),
        "the error does not say the walk panicked: {error}"
    );
    assert!(
        ended_within(ENDS_WITHIN).is_some(),
        "a panicked walk's thread is counted as running"
    );
}

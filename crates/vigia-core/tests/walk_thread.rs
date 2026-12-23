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

/// How long a thread may take before it is taken to run for good. Far over any
/// pause of a busy machine, since it decides no timing.
const STUCK: Duration = Duration::from_secs(20);

/// How many walks of each kind are timed. A pause only ever adds time, so the
/// fastest of each is compared. With five, one run in five failed on a machine
/// with ten times more work than cores.
const ROUNDS: usize = 40;

/// How long until no walk thread runs.
fn ended(whose: &str) -> Duration {
    let start = Instant::now();
    while live_walks() > 0 {
        assert!(start.elapsed() < STUCK, "{whose} thread is still running");
        // Not `sleep`: on Windows its shortest wait is about 15 ms.
        std::thread::yield_now();
    }
    start.elapsed()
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

    let (mut whole, mut finished, mut abandoned) = (Duration::MAX, Duration::MAX, Duration::MAX);
    let mut threads = 0;
    for _ in 0..ROUNDS {
        let started = Instant::now();
        let listed = worktree.changes_with(streamed()).expect("walk").count();
        whole = whole.min(started.elapsed());
        assert_eq!(listed, 200, "the fixture lists other than its new files");
        finished = finished.min(ended("a finished walk's"));

        // Dropped at once, while the walk still loads the index.
        let walk = worktree.changes_with(streamed()).expect("walk");
        let running = live_walks();
        drop(walk);
        let took = ended("an abandoned walk's");
        // With none running, this thread was paused until the walk had finished,
        // and the time says nothing of a walk that was dropped.
        if running > 0 {
            threads = threads.max(running);
            abandoned = abandoned.min(took);
        }
    }
    assert_eq!(threads, 1, "no walk was seen on a thread of its own");
    eprintln!("fastest: whole {whole:?}, finished {finished:?}, abandoned {abandoned:?}");
    for (whose, took) in [("a finished", finished), ("an abandoned", abandoned)] {
        assert!(
            took < ENDS_WITHIN,
            "{whose} walk's thread outlived {ENDS_WITHIN:?}: {took:?}"
        );
    }
    assert!(
        abandoned < whole / 2,
        "an abandoned walk ran on: it ended after {abandoned:?}, and a whole walk takes {whole:?}"
    );

    step("timed walks ended");
    let listed = worktree.changes().expect("walk").count();
    assert_eq!(listed, 200, "the fixture lists other than its new files");
    ended("a drained walk's");

    // As the app's base hook, which ends the process on any panic outside a
    // catch.
    static UNCAUGHT: AtomicBool = AtomicBool::new(false);
    std::panic::set_hook(Box::new(|info| {
        if !vigia_core::left_to_catch(info) {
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
    ended("a panicked walk's");
}

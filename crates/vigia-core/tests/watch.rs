//! I1: redraw is event-driven, never a fixed timer.

mod support;

use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use support::{Scratch, budget};
use vigia_core::{Tick, WatchOptions, Watcher};

/// How long to insist that nothing happens.
const IDLE: Duration = Duration::from_millis(600);

/// How long a real change is allowed to take to travel through the OS.
const SETTLE: Duration = Duration::from_secs(10);

/// How long the writer thread waits before touching anything.
const DELAY: Duration = Duration::from_millis(400);

/// Gap between two writes whose *order* is what is under test.
const ORDERING_GAP: Duration = Duration::from_millis(50);

/// Quiet window for the ordering test.
const ORDERING_QUIET: Duration = Duration::from_secs(1);

/// The longest a burst held open by a continuous writer may last, before
/// `budget` loosens it. CI sets the slack on every test step.
const MAX_DELAY_BOUND: Duration = Duration::from_millis(500);

/// Block on `next_tick`, but have another thread stop the watcher after
/// `timeout`.
fn tick_within(watcher: &mut Watcher<'_>, timeout: Duration) -> Option<Tick> {
    let stop = watcher.stopper();
    let (done, finished) = mpsc::channel::<()>();
    let guard = std::thread::spawn(move || {
        // Wakes early once the tick has arrived, so a passing test does not
        // pay the whole timeout.
        if finished.recv_timeout(support::ceiling(timeout)).is_err() {
            step("stop");
            stop.stop();
            step("stopped");
        }
    });

    step("next tick");
    let tick = watcher.next_tick();
    let _ = done.send(());
    let _ = guard.join();
    tick
}

fn committed_scratch(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write("a.txt", "x\n");
    scratch.commit_all("initial");
    // The watcher is created on the caller's next line, so the commit's own
    // `.git/index`, `.git/HEAD` and `.git/refs` writes must have landed before it
    // starts.
    scratch.settled()
}

#[test]
fn the_watcher_sleeps_until_something_actually_changes() {
    let scratch = committed_scratch("watch-blocking");
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    let target = scratch.path_of("a.txt");
    let writer = std::thread::spawn(move || {
        std::thread::sleep(DELAY);
        std::fs::write(&target, "y\n").expect("write from the other thread");
    });

    let started = Instant::now();
    let tick = tick_within(&mut watcher, SETTLE);
    let waited = started.elapsed();
    writer.join().expect("writer thread");

    assert!(tick.is_some(), "a real change produced no tick");
    // The load-bearing assertion. A timer anywhere in the wait would return
    // here before the writer thread had done anything.
    assert!(
        waited >= DELAY,
        "next_tick returned after {waited:?}, before anything had changed"
    );
}

/// Gives a folder back its permissions when the test ends.
#[cfg(unix)]
struct Restore(std::path::PathBuf);

#[cfg(unix)]
impl Drop for Restore {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

/// A committed tree whose `secret/` cannot be entered, or `None` where it still
/// can be, as it can for root.
#[cfg(unix)]
fn closed_secret(name: &str) -> Option<(Scratch, Restore)> {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new(name);
    scratch.write("a.txt", "x\n");
    scratch.write("secret/b.txt", "x\n");
    scratch.commit_all("initial");
    let scratch = scratch.settled();
    let secret = scratch.path_of("secret");
    std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    let restore = Restore(secret.clone());
    if std::fs::read_dir(&secret).is_ok() {
        eprintln!("skipped: the folder is still readable, as it is for root");
        return None;
    }
    Some((scratch, restore))
}

/// Write `rela` from another thread, and whether a tick named it, with the
/// ticks that did not.
#[cfg(unix)]
fn write_ticks(
    watcher: &mut Watcher<'_>,
    scratch: &Scratch,
    rela: &str,
) -> (bool, Vec<Vec<String>>) {
    let target = scratch.path_of(rela);
    let writer = std::thread::spawn(move || {
        std::thread::sleep(DELAY);
        std::fs::write(&target, "y\n").expect("write from the other thread");
    });
    let deadline = Instant::now() + SETTLE;
    let mut seen = Vec::new();
    let found = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match tick_within(watcher, left) {
            Some(tick) if tick.paths.iter().any(|path| path == rela) => break true,
            Some(tick) if !left.is_zero() => seen.push(tick.paths),
            _ => break false,
        }
    };
    writer.join().expect("writer thread");
    (found, seen)
}

/// A folder the watch cannot enter costs that folder only: the rest of the tree
/// still ticks.
#[cfg(unix)]
#[test]
fn unreadable_folder_watch() {
    let Some((scratch, _restore)) = closed_secret("watch-unreadable-folder") else {
        return;
    };
    let worktree = scratch.worktree();
    let mut watcher = worktree
        .watch(WatchOptions::default())
        .expect("a folder the watch cannot enter stopped the whole watch");
    // The chmod can still arrive after the watch is armed, as a tick naming nothing.
    let (found, seen) = write_ticks(&mut watcher, &scratch, "a.txt");
    assert!(
        found,
        "a write beside a folder the watch cannot enter produced no tick; ticks seen: {seen:?}"
    );
}

/// A folder the watch could not enter at start is watched once it can be read:
/// a write inside it then ticks.
#[cfg(unix)]
#[test]
fn folder_readable_again() {
    use std::os::unix::fs::PermissionsExt;
    let Some((scratch, restore)) = closed_secret("watch-readable-again") else {
        return;
    };
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");
    // Whatever the setup sent is spent before the folder opens.
    while tick_within(&mut watcher, IDLE).is_some() {}
    std::fs::set_permissions(&restore.0, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    while tick_within(&mut watcher, IDLE).is_some() {}
    let (found, seen) = write_ticks(&mut watcher, &scratch, "secret/b.txt");
    assert!(
        found,
        "a write inside a folder made readable after the watch armed produced no tick; \
         ticks seen: {seen:?}"
    );
}

#[test]
fn an_idle_worktree_produces_no_tick_and_accepts_nothing() {
    let scratch = committed_scratch("watch-idle");
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "a tick arrived although nothing changed"
    );

    // Deliberately not asserting that the OS delivered nothing. inotify and
    // FSEvents both report reads and attribute touches, so a tree nobody wrote
    // to is not a tree the kernel is silent about, so a test asserting silence
    // fails on Linux and macOS while the engine is behaving correctly.
    let stats = watcher.stats();
    assert_eq!(stats.ticks, 0, "an idle tree produced a tick: {stats:?}");
    assert_eq!(
        stats.wakeups,
        stats.filtered + 1,
        "an idle tree accepted an event; every wakeup but the stop that ended \
         the wait should have been filtered: {stats:?}"
    );
}

#[test]
fn a_burst_of_writes_becomes_one_tick() {
    let scratch = Scratch::new("watch-burst");
    scratch.write("a.txt", "x\n");
    // The burst directory has to exist, and be watched, before the burst lands in it.
    scratch.write("burst/.keep", "\n");
    scratch.commit_all("initial");
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    // A wide quiet window so the whole burst lands inside it even on a loaded
    // machine. The coalescing mechanism is under test, not the default timing.
    let options = WatchOptions {
        quiet: Duration::from_millis(400),
        max_delay: Duration::from_secs(5),
    };
    let mut watcher = worktree.watch(options).expect("watch");

    for i in 0..30 {
        scratch.write(&format!("burst/file_{i}.txt"), "content\n");
    }

    let tick = tick_within(&mut watcher, SETTLE).expect("a burst must produce a tick");
    assert!(
        tick.events >= 2,
        "expected several events folded into one tick, got {}",
        tick.events
    );
    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "one burst produced a second tick"
    );
}

/// I5's input: B2 says follow the write that landed last in the batch.
#[test]
fn a_tick_names_the_file_whose_write_landed_last() {
    let scratch = Scratch::new("watch-newest");
    scratch.write("a.txt", "x\n");
    scratch.write("b.txt", "x\n");
    scratch.commit_all("initial");
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    // Both files sit at the worktree root, which exists when the watch is
    // armed. `a_burst_of_writes_becomes_one_tick` explains why that matters:
    // a recursive watch does not cover a directory created after it.
    let options = WatchOptions {
        quiet: ORDERING_QUIET,
        max_delay: Duration::from_secs(5),
    };
    let mut watcher = worktree.watch(options).expect("watch");

    for (first, last) in [("a.txt", "b.txt"), ("b.txt", "a.txt")] {
        scratch.write(first, "1\n");
        // Far enough apart that the OS reports them in the order they
        // happened, and far inside the quiet window so they still coalesce.
        std::thread::sleep(ORDERING_GAP);
        scratch.write(last, "2\n");

        let tick = tick_within(&mut watcher, SETTLE).expect("a burst must produce a tick");
        assert_eq!(
            tick.newest(),
            Some(last),
            "wrote {first} then {last}, and the tick named {:?}",
            tick.newest()
        );
    }
}

/// A save inside a directory names the file, never the directory. Windows
/// reports a modify on the parent after the file's own events.
#[test]
fn nested_write_is_newest() {
    let scratch = Scratch::new("watch-nested");
    scratch.write(
        "src/a.rs", "x
",
    );
    scratch.commit_all("initial");
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let options = WatchOptions {
        quiet: ORDERING_QUIET,
        max_delay: Duration::from_secs(5),
    };
    let mut watcher = worktree.watch(options).expect("watch");

    // Saved the way an editor saves: a temporary file renamed over the real one,
    // which changes the directory as well as the file.
    let temporary = scratch.path_of("src/a.rs.tmp");
    std::fs::write(
        &temporary, "y
",
    )
    .expect("write the temporary file");
    std::fs::rename(&temporary, scratch.path_of("src/a.rs")).expect("rename it over");
    let tick = tick_within(&mut watcher, SETTLE).expect("a write must produce a tick");
    assert_eq!(
        tick.newest(),
        Some("src/a.rs"),
        "a nested write named {:?}, so follow finds no file to move to",
        tick.paths
    );
    assert!(
        !tick.paths.iter().any(|path| path == "src"),
        "the tick lists the directory as a written file: {:?}",
        tick.paths
    );
}

/// The premise behind the ordering rule, checked against a real filesystem.
#[test]
fn a_rename_is_followed_to_where_the_file_now_is() {
    let scratch = Scratch::new("watch-rename");
    scratch.write("before.txt", "x\n");
    scratch.commit_all("initial");
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let options = WatchOptions {
        quiet: ORDERING_QUIET,
        max_delay: Duration::from_secs(5),
    };
    let mut watcher = worktree.watch(options).expect("watch");

    std::fs::rename(scratch.path_of("before.txt"), scratch.path_of("after.txt"))
        .expect("rename the fixture file");

    let tick = tick_within(&mut watcher, SETTLE).expect("a rename must produce a tick");
    assert_eq!(
        tick.newest(),
        Some("after.txt"),
        "a rename named {:?}, so the view moves to a path that no longer exists",
        tick.newest()
    );
}

#[test]
fn a_continuous_writer_still_gets_a_tick_within_max_delay() {
    let scratch = committed_scratch("watch-max-delay");
    let worktree = scratch.worktree();
    // Quiet is never reached while the writer runs, so only max_delay can end
    // the burst. Without it the display would starve for as long as the writes
    // continued.
    let options = WatchOptions {
        quiet: Duration::from_millis(500),
        max_delay: Duration::from_millis(300),
    };
    let mut watcher = worktree.watch(options).expect("watch");

    let root = scratch.path_of("churn");
    std::fs::create_dir_all(&root).expect("create churn dir");
    let (stop_writing, keep_writing) = mpsc::channel::<()>();
    let writer = std::thread::spawn(move || {
        let mut i = 0u32;
        while keep_writing.try_recv().is_err() {
            let _ = std::fs::write(root.join(format!("f{i}.txt")), "x\n");
            i += 1;
            std::thread::sleep(Duration::from_millis(20));
        }
    });

    let tick = tick_within(&mut watcher, SETTLE).expect("continuous writes produced no tick");
    let _ = stop_writing.send(());
    writer.join().expect("writer thread");

    assert!(
        tick.coalesced_for < budget(MAX_DELAY_BOUND),
        "the burst was held for {:?}, past the {:?} its max_delay allows",
        tick.coalesced_for,
        budget(MAX_DELAY_BOUND)
    );
}

#[test]
fn writes_to_ignored_paths_never_produce_a_tick() {
    let scratch = Scratch::new("watch-ignored");
    scratch.write(".gitignore", "target/\n");
    scratch.write("a.txt", "x\n");
    scratch.commit_all("initial");
    let scratch = scratch.settled();

    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    // The shape of a cargo build: many writes, none of them the user's.
    for i in 0..40 {
        scratch.write(&format!("target/debug/artifact_{i}.o"), "not source\n");
    }

    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "ignored churn woke the monitor"
    );
    assert!(
        watcher.delivered() > 0,
        "this test proved nothing: the OS never reported the ignored writes"
    );
    assert!(
        watcher.stats().filtered > 0,
        "events arrived but none were recorded as filtered"
    );
}

#[test]
fn git_object_churn_never_produces_a_tick() {
    let scratch = committed_scratch("watch-git-noise");
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    // What a commit does in bulk. None of it changes a rendered pixel.
    for i in 0..20 {
        scratch.write(&format!(".git/objects/ab/{i:038x}"), "z");
    }
    scratch.write(".git/COMMIT_EDITMSG", "subject\n");

    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "git internal writes woke the monitor"
    );
    assert!(
        watcher.delivered() > 0,
        "this test proved nothing: the OS never reported the git writes"
    );
}

#[test]
fn staging_a_change_produces_a_tick() {
    let scratch = committed_scratch("watch-index");
    scratch.write("a.txt", "y\n");

    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    // Staging moves the left-hand side of the diff, so the monitor has to
    // notice even though no worktree file was touched.
    scratch.git(&["add", "a.txt"]);

    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "an index write produced no tick"
    );
}

/// Run `git update-index <flag> a.txt` on a clean tree and require a tick. Each
/// flag moves one field of an entry and nothing else, so each is the only
/// thing that can tell the watch the index changed.
fn an_index_flag_produces_a_tick(name: &str, flag: &str) {
    let scratch = committed_scratch(name);
    let before = std::fs::read(scratch.path_of(".git/index")).expect("read the index");

    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    scratch.git(&["update-index", flag, "a.txt"]);
    let after = std::fs::read(scratch.path_of(".git/index")).expect("read the index");
    assert_ne!(
        before, after,
        "this test proved nothing: `{flag}` did not rewrite the index"
    );

    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "`git update-index {flag}` changed an entry and produced no tick"
    );
}

#[test]
fn a_mode_change_in_the_index_produces_a_tick() {
    an_index_flag_produces_a_tick("watch-index-mode", "--chmod=+x");
}

#[test]
fn marking_a_path_skip_worktree_produces_a_tick() {
    an_index_flag_produces_a_tick("watch-index-skip", "--skip-worktree");
}

#[test]
fn marking_a_path_assume_unchanged_produces_a_tick() {
    an_index_flag_produces_a_tick("watch-index-assume", "--assume-unchanged");
}

/// Spend the first index event, which always walks, by rewriting the index
/// byte for byte, and return how many events the OS has delivered so far.
fn spend_the_first_index_event(scratch: &Scratch, watcher: &mut Watcher<'_>) -> u64 {
    let index = std::fs::read(scratch.path_of(".git/index")).expect("read the index");
    scratch.write(".git/index", &index);
    assert!(
        tick_within(watcher, SETTLE).is_some(),
        "the first index event after arming produced no tick"
    );
    watcher.delivered()
}

#[test]
fn the_first_index_write_after_arming_ticks_even_unchanged() {
    // The pane walks before the watch arms, so a staged change written in
    // between reaches no event. Only a walk on the first index event finds it,
    // since every refresh after that matches the index it was written into.
    let scratch = committed_scratch("watch-index-first");
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");
    spend_the_first_index_event(&scratch, &mut watcher);
}

#[test]
fn rewriting_the_index_unchanged_produces_no_tick() {
    let scratch = committed_scratch("watch-index-touch");
    let index = std::fs::read(scratch.path_of(".git/index")).expect("read the index");

    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");
    let spent = spend_the_first_index_event(&scratch, &mut watcher);

    // What a `touch` does: the file is written and nothing in it moves.
    scratch.write(".git/index", &index);

    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "an index rewritten byte for byte woke the monitor"
    );
    assert!(
        watcher.delivered() > spent,
        "this test proved nothing: the OS never reported the index write"
    );
}

#[test]
fn an_index_refresh_that_moves_only_stat_data_produces_no_tick() {
    let scratch = Scratch::new("watch-index-refresh");
    scratch.write("a.txt", "x\n");
    scratch.commit_all("initial");
    // Same bytes, an hour older, so the index's stat data for `a.txt` is stale
    // and the next refresh rewrites it. Moved explicitly rather than by a second
    // write, which can land inside the commit's own timestamp.
    std::fs::File::options()
        .write(true)
        .open(scratch.path_of("a.txt"))
        .and_then(|file| file.set_modified(SystemTime::now() - Duration::from_hours(1)))
        .expect("age a.txt");
    let scratch = scratch.settled();
    let before = std::fs::read(scratch.path_of(".git/index")).expect("read the index");

    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");
    let spent = spend_the_first_index_event(&scratch, &mut watcher);

    // What an IDE, a git GUI or a prompt does on a timer.
    scratch.git_may_fail(&["update-index", "--refresh"]);
    let after = std::fs::read(scratch.path_of(".git/index")).expect("read the index");
    assert_ne!(
        before, after,
        "this test proved nothing: the refresh did not rewrite the index"
    );

    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "a refresh that changed no entry woke the monitor"
    );
    assert!(
        watcher.delivered() > spent,
        "this test proved nothing: the OS never reported the index write"
    );
}

#[test]
fn a_stopper_unblocks_a_waiting_watcher() {
    let scratch = committed_scratch("watch-stop");
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    let stop = watcher.stopper();
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        stop.stop();
    });

    assert_eq!(
        watcher.next_tick(),
        None,
        "stop did not unblock a waiting next_tick"
    );
    stopper.join().expect("stopper thread");
}

/// A stop unblocks with `None` even when a burst is already open.
#[test]
fn a_stop_that_lands_mid_burst_still_returns_none() {
    const QUIET: Duration = Duration::from_millis(500);

    let scratch = committed_scratch("watch-stop-midburst");
    let worktree = scratch.worktree();
    let mut watcher = worktree
        .watch(WatchOptions {
            quiet: QUIET,
            max_delay: Duration::from_secs(5),
        })
        .expect("watch");

    let stop = watcher.stopper();
    // Opens a burst the quiet window will hold open long enough to stop inside.
    scratch.write("a.txt", "y\n");
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(60));
        stop.stop();
    });

    let started = std::time::Instant::now();
    let got = watcher.next_tick();
    let waited = started.elapsed();
    stopper.join().expect("stopper thread");

    // Proves the stop is what ended the wait rather than the quiet window:
    // closing on quiet would take QUIET, and this returns in about 60ms.
    assert!(
        waited < QUIET,
        "the burst closed on its own after {waited:?}, so this never tested a stop"
    );
    assert_eq!(
        got, None,
        "a stop landed while a burst was open and returned a tick instead of ending the wait"
    );
}

/// `settled` returns only once the tree has stopped changing.
#[test]
fn settling_waits_for_a_tree_that_is_still_being_written() {
    let scratch = committed_scratch("watch-settle-mechanism");
    let root = scratch.root().to_path_buf();

    let writing = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let stop = std::sync::Arc::clone(&writing);
    let churn = std::thread::spawn(move || {
        for i in 0..u32::MAX {
            if !stop.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            let _ = std::fs::write(root.join(format!("churn_{i}.txt")), "x");
            std::thread::sleep(Duration::from_millis(5));
        }
    });

    // Long enough that a settle which never waits cannot span it.
    std::thread::sleep(Duration::from_millis(200));
    let started = std::time::Instant::now();
    writing.store(false, std::sync::atomic::Ordering::Relaxed);
    churn.join().expect("churn thread");
    let scratch = scratch.settled();
    let waited = started.elapsed();

    assert!(
        waited >= Duration::from_millis(40),
        "settling returned in {waited:?}, which is less than one sampling interval, \
         so it never took a second reading and cannot have compared two"
    );

    // And a tree nobody is writing to settles without a second thought.
    let quiet = std::time::Instant::now();
    let _ = scratch.settled();
    assert!(
        quiet.elapsed() < budget(Duration::from_secs(1)),
        "a still tree took {:?} to settle, so the wait is not bounded by the tree",
        quiet.elapsed()
    );
}

/// A linked worktree of a repository with two commits, on branch `side`. Its index
/// and `HEAD` live in the main repository's `.git/worktrees/`, outside its own tree.
fn linked_scratch(name: &str) -> Scratch {
    step("setup");
    let scratch = Scratch::new(name);
    scratch.write(
        "a.txt", "x
",
    );
    scratch.commit_all("first");
    scratch.write(
        "a.txt", "y
",
    );
    scratch.commit_all("second");
    scratch.git(&["worktree", "add", "-q", "-b", "side", "linked"]);
    step("settle");
    scratch.settled()
}

fn linked_watch(scratch: &Scratch) -> vigia_core::Worktree {
    step("discover");
    vigia_core::Worktree::discover(scratch.path_of("linked")).expect("discover")
}

/// A watch on `worktree`, between steps.
fn linked_watcher(worktree: &vigia_core::Worktree) -> Watcher<'_> {
    step("watch");
    let watcher = worktree.watch(WatchOptions::default()).expect("watch");
    step("watching");
    watcher
}

/// One step to stderr, which nextest prints when a test times out, so a hang
/// names the step it stopped in.
fn step(name: &str) {
    eprintln!("step: {name}");
}

#[test]
fn staging_in_a_linked_worktree_produces_a_tick() {
    let scratch = linked_scratch("watch-linked-index");
    scratch.write(
        "linked/a.txt",
        "z
",
    );
    let scratch = scratch.settled();
    let worktree = linked_watch(&scratch);
    let mut watcher = linked_watcher(&worktree);

    scratch.git(&["-C", "linked", "add", "a.txt"]);

    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "an index write in a linked worktree produced no tick"
    );
}

#[test]
fn moving_a_linked_worktrees_branch_produces_a_tick() {
    let scratch = linked_scratch("watch-linked-ref");
    let worktree = linked_watch(&scratch);
    let mut watcher = linked_watcher(&worktree);

    // Moves `refs/heads/side` in the common dir and nothing else.
    scratch.git(&["-C", "linked", "reset", "-q", "--soft", "HEAD~1"]);

    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "moving a linked worktree's branch produced no tick"
    );
}

#[test]
fn moving_a_linked_worktrees_head_produces_a_tick() {
    let scratch = linked_scratch("watch-linked-head");
    let worktree = linked_watch(&scratch);
    let mut watcher = linked_watcher(&worktree);

    // Writes the worktree's own `HEAD` and nothing else.
    scratch.git(&["-C", "linked", "symbolic-ref", "HEAD", "refs/heads/main"]);

    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "moving a linked worktree's HEAD produced no tick"
    );
}

#[test]
fn the_main_worktrees_index_and_head_do_not_tick_a_linked_one() {
    let scratch = linked_scratch("watch-linked-main");
    scratch.write(
        "a.txt", "w
",
    );
    let scratch = scratch.settled();
    let worktree = linked_watch(&scratch);
    let mut watcher = linked_watcher(&worktree);

    // The main worktree's index and `HEAD` sit in the common dir.
    scratch.git(&["add", "a.txt"]);
    scratch.git(&["symbolic-ref", "HEAD", "refs/heads/elsewhere"]);

    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "the main worktree's index or HEAD ticked a linked worktree"
    );
}

#[test]
fn a_linked_worktrees_index_does_not_tick_the_main_one() {
    let scratch = linked_scratch("watch-main-linked");
    scratch.write(
        "linked/a.txt",
        "z
",
    );
    let scratch = scratch.settled();
    step("discover");
    let worktree = scratch.worktree();
    let mut watcher = linked_watcher(&worktree);

    // Writes `.git/worktrees/linked/index`, inside the main worktree's `.git`.
    scratch.git(&["-C", "linked", "add", "a.txt"]);

    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "a linked worktree's index write ticked the main worktree"
    );
}

#[test]
fn a_separate_git_dir_ticks_on_its_index_and_its_refs() {
    let store = support::TempDir::new("watch-separate-store");
    let scratch = committed_scratch("watch-separate");
    scratch.write(
        "a.txt", "y
",
    );
    scratch.commit_all("second");
    // Moves the existing `.git` out and leaves a `.git` file pointing at it.
    let separate = format!("--separate-git-dir={}", store.path().join("git").display());
    scratch.git(&["init", "-q", &separate]);
    scratch.write(
        "a.txt", "z
",
    );
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    scratch.git(&["add", "a.txt"]);
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "an index write under a separate git dir produced no tick"
    );

    scratch.git(&["reset", "-q", "--soft", "HEAD~1"]);
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "moving a branch under a separate git dir produced no tick"
    );
}

/// A write the `hide` pattern covers never wakes the watch. The visible write
/// after it is the first tick, and it names nothing hidden.
#[test]
fn hidden_write_sleeps() {
    let scratch = Scratch::new("watch-hidden");
    scratch.write("gen/out.txt", "x\n");
    scratch.write("src/a.rs", "x\n");
    scratch.commit_all("initial");
    // Late setup writes under `.git` would read here as a hidden write waking
    // the watch. Settling narrows that race; it cannot see the event queue.
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let options = WatchOptions {
        quiet: ORDERING_QUIET,
        max_delay: Duration::from_secs(5),
    };
    let mut watcher = worktree.watch(options).expect("watch");
    watcher.hide(Some(vigia_core::Hidden::new("^gen/").expect("a pattern")));

    scratch.write("gen/out.txt", "y\n");
    let woke = tick_within(&mut watcher, ORDERING_QUIET * 3);
    assert!(woke.is_none(), "a hidden write woke the watch: {woke:?}");
    scratch.write("src/a.rs", "y\n");

    let tick = tick_within(&mut watcher, SETTLE).expect("the visible write must tick");
    assert_eq!(
        tick.paths,
        vec!["src/a.rs".to_owned()],
        "the first tick was not the visible write alone, so the hidden one woke the watch"
    );
}

/// A file named like a hidden directory is not hidden: `^build/` covers what is
/// in `build/`, and a file called `build` is shown, so its writes wake.
#[test]
fn slash_file_wakes() {
    let scratch = Scratch::new("watch-slash-file");
    scratch.write("build", "x\n");
    scratch.commit_all("initial");
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let options = WatchOptions {
        quiet: ORDERING_QUIET,
        max_delay: Duration::from_secs(5),
    };
    let mut watcher = worktree.watch(options).expect("watch");
    watcher.hide(Some(vigia_core::Hidden::new("^build/").expect("a pattern")));

    scratch.write("build", "y\n");
    let tick = tick_within(&mut watcher, SETTLE).expect("a shown file must tick");
    assert_eq!(tick.paths, vec!["build".to_owned()]);
}

/// A hidden directory made after the watch is armed, and written into, never
/// wakes it either.
#[test]
fn hidden_dir_sleeps() {
    let scratch = Scratch::new("watch-hidden-dir");
    scratch.write("src/a.rs", "x\n");
    scratch.commit_all("initial");
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let options = WatchOptions {
        quiet: ORDERING_QUIET,
        max_delay: Duration::from_secs(5),
    };
    let mut watcher = worktree.watch(options).expect("watch");
    watcher.hide(Some(vigia_core::Hidden::new("^gen/").expect("a pattern")));

    scratch.write("gen/out.txt", "y\n");
    let woke = tick_within(&mut watcher, ORDERING_QUIET * 3);
    assert!(woke.is_none(), "a hidden write woke the watch: {woke:?}");
    scratch.write("src/a.rs", "y\n");

    let tick = tick_within(&mut watcher, SETTLE).expect("the visible write must tick");
    assert_eq!(
        tick.paths,
        vec!["src/a.rs".to_owned()],
        "a hidden directory made after arming woke the watch"
    );
}

/// A `git config` write with nothing else changing still ticks, since it can
/// change what the clean filter makes of every file.
#[test]
fn config_write_ticks() {
    let scratch = committed_scratch("watch-config");
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");
    scratch.git(&["config", "core.autocrlf", "false"]);
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "a config write produced no tick, so the pane never re-reads the filter"
    );
}

/// A path ignored through `core.excludesFile` wakes the watch once the config
/// stops naming that file, without a restart.
#[test]
fn excludes_file_followed() {
    let scratch = Scratch::new("watch-excludes-file");
    scratch.write("a.txt", "x\n");
    scratch.commit_all("initial");
    let excludes = scratch.path_of(".git/ignores");
    std::fs::write(&excludes, "vigia-excluded/\n").expect("write excludes");
    let excludes = excludes.to_str().expect("utf-8 path").replace('\\', "/");
    scratch.git(&["config", "core.excludesFile", &excludes]);
    scratch.write("vigia-excluded/keep", "x\n");
    let scratch = scratch.settled();

    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");
    scratch.write("vigia-excluded/a.o", "x\n");
    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "the control is wrong: core.excludesFile did not ignore vigia-excluded/"
    );

    scratch.git(&["config", "--unset", "core.excludesFile"]);
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "the config write produced no tick"
    );
    while tick_within(&mut watcher, IDLE).is_some() {}

    scratch.write("vigia-excluded/b.o", "x\n");
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "a path the config stopped ignoring never woke the watch"
    );
}

/// The same in a linked worktree, whose config lives in the common dir.
#[test]
fn linked_excludes_followed() {
    let scratch = linked_scratch("watch-linked-excludes");
    let excludes = scratch.path_of(".git/ignores");
    std::fs::write(&excludes, "vigia-excluded/\n").expect("write excludes");
    let excludes = excludes.to_str().expect("utf-8 path").replace('\\', "/");
    scratch.git(&["config", "core.excludesFile", &excludes]);
    scratch.write("linked/vigia-excluded/keep", "x\n");
    let scratch = scratch.settled();

    let worktree = linked_watch(&scratch);
    let mut watcher = linked_watcher(&worktree);
    scratch.write("linked/vigia-excluded/a.o", "x\n");
    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "the control is wrong: core.excludesFile did not ignore vigia-excluded/"
    );

    scratch.git(&["config", "--unset", "core.excludesFile"]);
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "a config write in the common dir produced no tick"
    );
    while tick_within(&mut watcher, IDLE).is_some() {}

    scratch.write("linked/vigia-excluded/b.o", "x\n");
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "a path the common config stopped ignoring never woke the watch"
    );
}

/// A `core.excludesFile` set after the worktree opened and before the watch
/// armed sends no event the watch can see, and still applies.
#[test]
fn excludes_before_watch() {
    let scratch = committed_scratch("watch-excludes-early");
    let worktree = scratch.worktree();
    let excludes = scratch.path_of(".git/ignores");
    std::fs::write(&excludes, "vigia-excluded/\n").expect("write excludes");
    let excludes = excludes.to_str().expect("utf-8 path").replace('\\', "/");
    scratch.git(&["config", "core.excludesFile", &excludes]);
    scratch.write("vigia-excluded/keep", "x\n");
    let scratch = scratch.settled();

    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");
    scratch.write("vigia-excluded/a.o", "x\n");
    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "a config written before the watch armed was never loaded"
    );
    scratch.write("a.txt", "changed\n");
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "the watch was not live, so the quiet above proves nothing"
    );
}

/// A config that fails to load is tried again on the next tick, without
/// another config write.
#[test]
fn failed_excludes_retried() {
    let scratch = committed_scratch("watch-excludes-retry");
    scratch.write("vigia-excluded/keep", "x\n");
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    // An include gix fails on, so the reload this config write asks for fails.
    let excludes = scratch.path_of(".git/ignores");
    std::fs::write(&excludes, "vigia-excluded/\n").expect("write excludes");
    let excludes = excludes.to_str().expect("utf-8 path").replace('\\', "/");
    std::fs::write(scratch.path_of(".git/extra"), "[core\n").expect("write include");
    scratch.git(&["config", "core.excludesFile", &excludes]);
    scratch.git(&["config", "include.path", "extra"]);
    while tick_within(&mut watcher, IDLE).is_some() {}
    scratch.write("vigia-excluded/a.o", "x\n");
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "the control is wrong: the reload was expected to fail"
    );
    while tick_within(&mut watcher, IDLE).is_some() {}

    std::fs::write(scratch.path_of(".git/extra"), "").expect("mend include");
    scratch.write("vigia-excluded/b.o", "x\n");
    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "a failed reload was not tried again on the next tick"
    );
    scratch.write("a.txt", "changed\n");
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "the watch was not live, so the quiet above proves nothing"
    );
}

/// A linked worktree's `info/attributes` lives in the common dir, outside its
/// tree, and a write to it still wakes the pane.
#[test]
fn linked_info_attributes_ticks() {
    let scratch = linked_scratch("watch-linked-info");
    std::fs::create_dir_all(scratch.path_of(".git/info")).expect("info dir");
    let scratch = scratch.settled();
    let worktree = linked_watch(&scratch);
    let mut watcher = linked_watcher(&worktree);

    std::fs::write(scratch.path_of(".git/info/attributes"), "a.txt binary\n")
        .expect("write attributes");
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "an info/attributes write in the common dir produced no tick"
    );
}

/// A path `.git/info/exclude` stops ignoring wakes the watch, with the config
/// unchanged.
#[test]
fn info_exclude_followed() {
    let scratch = committed_scratch("watch-info-exclude");
    std::fs::create_dir_all(scratch.path_of(".git/info")).expect("info dir");
    std::fs::write(scratch.path_of(".git/info/exclude"), "vigia-excluded/\n")
        .expect("write exclude");
    scratch.write("vigia-excluded/keep", "x\n");
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    scratch.write("vigia-excluded/a.o", "x\n");
    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "the control is wrong: info/exclude did not ignore vigia-excluded/"
    );

    std::fs::write(scratch.path_of(".git/info/exclude"), "\n").expect("clear exclude");
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "an info/exclude edit produced no tick, so the file list kept its rows"
    );
    while tick_within(&mut watcher, IDLE).is_some() {}
    scratch.write("vigia-excluded/b.o", "x\n");
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "a path info/exclude stopped ignoring never woke the watch"
    );
}

/// The same through the file `core.excludesFile` names.
#[test]
fn excludes_target_followed() {
    let scratch = committed_scratch("watch-excludes-target");
    let excludes = scratch.path_of(".git/ignores");
    std::fs::write(&excludes, "vigia-excluded/\n").expect("write excludes");
    let spelled = excludes.to_str().expect("utf-8 path").replace('\\', "/");
    scratch.git(&["config", "core.excludesFile", &spelled]);
    scratch.write("vigia-excluded/keep", "x\n");
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    scratch.write("vigia-excluded/a.o", "x\n");
    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "the control is wrong: core.excludesFile did not ignore vigia-excluded/"
    );

    std::fs::write(&excludes, "\n").expect("clear excludes");
    while tick_within(&mut watcher, IDLE).is_some() {}
    scratch.write("vigia-excluded/b.o", "x\n");
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "a path the excludes file stopped ignoring never woke the watch"
    );
}

/// A config change that moves no rule file, here `core.ignoreCase`, still
/// rebuilds the rules.
#[test]
fn ignore_case_followed() {
    let scratch = committed_scratch("watch-ignore-case");
    scratch.git(&["config", "core.ignoreCase", "true"]);
    std::fs::create_dir_all(scratch.path_of(".git/info")).expect("info dir");
    std::fs::write(scratch.path_of(".git/info/exclude"), "VIGIA-EXCLUDED/\n")
        .expect("write exclude");
    scratch.write("vigia-excluded/keep", "x\n");
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    scratch.write("vigia-excluded/a.o", "x\n");
    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "the control is wrong: core.ignoreCase did not fold the pattern"
    );

    scratch.git(&["config", "core.ignoreCase", "false"]);
    while tick_within(&mut watcher, IDLE).is_some() {}
    scratch.write("vigia-excluded/b.o", "x\n");
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "a config change that moved no rule file left the old rules"
    );
}

/// A path the root `.gitignore` stops ignoring wakes the watch.
#[test]
fn gitignore_edit_followed() {
    let scratch = Scratch::new("watch-gitignore-edit");
    scratch.write(".gitignore", "vigia-excluded/\n");
    scratch.write("a.txt", "x\n");
    scratch.commit_all("initial");
    scratch.write("vigia-excluded/keep", "x\n");
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    scratch.write("vigia-excluded/a.o", "x\n");
    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "the control is wrong: .gitignore did not ignore vigia-excluded/"
    );

    scratch.write(".gitignore", "\n");
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "a .gitignore edit produced no tick"
    );
    while tick_within(&mut watcher, IDLE).is_some() {}
    scratch.write("vigia-excluded/b.o", "x\n");
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "a path .gitignore stopped ignoring never woke the watch"
    );
}

/// An exclude edit reaches a watch that is already blocked waiting, with an
/// ignored write between: one wait, not one per step.
#[test]
fn exclude_edit_mid_wait() {
    let scratch = committed_scratch("watch-exclude-mid-wait");
    // Named by core.excludesFile under `.git`, where no event wakes the pane,
    // so only the next path judged can notice the edit.
    let excludes = scratch.path_of(".git/ignores");
    std::fs::write(&excludes, "vigia-excluded/\n").expect("write excludes");
    let spelled = excludes.to_str().expect("utf-8 path").replace('\\', "/");
    scratch.git(&["config", "core.excludesFile", &spelled]);
    scratch.write("vigia-excluded/keep", "x\n");
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    let root = scratch.path_of("");
    let writer = std::thread::spawn(move || {
        std::thread::sleep(DELAY);
        std::fs::write(root.join("vigia-excluded/a.o"), "x\n").expect("write a.o");
        std::thread::sleep(DELAY);
        std::fs::write(root.join(".git/ignores"), "\n").expect("clear excludes");
        std::thread::sleep(DELAY);
        std::fs::write(root.join("vigia-excluded/b.o"), "x\n").expect("write b.o");
    });
    let tick = tick_within(&mut watcher, SETTLE);
    writer.join().expect("writer");
    assert!(
        tick.is_some(),
        "an exclude edit during one wait never reached the paths judged after it"
    );
}

/// Renaming the root `.gitignore` away drops its rules, though the event names
/// the new path first.
#[test]
fn gitignore_renamed_away() {
    let scratch = Scratch::new("watch-gitignore-renamed");
    scratch.write(".gitignore", "vigia-excluded/\n");
    scratch.write("a.txt", "x\n");
    scratch.commit_all("initial");
    scratch.write("vigia-excluded/keep", "x\n");
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    std::fs::rename(scratch.path_of(".gitignore"), scratch.path_of("ignore.bak"))
        .expect("rename .gitignore");
    while tick_within(&mut watcher, IDLE).is_some() {}
    scratch.write("vigia-excluded/b.o", "x\n");
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "a path a renamed-away .gitignore ignored never woke the watch"
    );
}

/// Where an object lands in an LFS store, under `objects`.
const OBJECT: &str =
    "objects/ab/cd/abcd0000000000000000000000000000000000000000000000000000000000ef";

/// Write one object into the LFS store at `store`, as `git lfs fetch` leaves it.
fn land_object(store: &std::path::Path) {
    let object = store.join(OBJECT);
    std::fs::create_dir_all(object.parent().expect("a fan-out dir")).expect("fan-out dirs");
    std::fs::write(object, "image bytes\n").expect("write the object");
}

#[test]
fn lfs_store_write_ticks() {
    let scratch = committed_scratch("watch-lfs-store");
    std::fs::create_dir_all(scratch.path_of(".git/lfs/objects")).expect("store");
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    land_object(&scratch.path_of(".git/lfs"));
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "an object landing in the LFS store produced no tick"
    );
}

#[test]
fn lfs_tmp_wakes_nothing() {
    let scratch = committed_scratch("watch-lfs-tmp");
    std::fs::create_dir_all(scratch.path_of(".git/lfs/tmp")).expect("tmp");
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    std::fs::write(scratch.path_of(".git/lfs/tmp/download"), "part\n").expect("write tmp");
    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "a download in progress woke the pane"
    );
}

/// A committed repository whose `rela` attributes file holds `line`, with its
/// `lfs.storage` at `store`.
fn lfs_scratch(name: &str, rela: &str, line: &str, store: &std::path::Path) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write("a.txt", "x\n");
    scratch.write(rela, line);
    scratch.commit_all("initial");
    scratch.git(&["config", "lfs.storage", &store.to_string_lossy()]);
    scratch.settled()
}

const LFS_LINE: &str = "*.png filter=lfs diff=lfs merge=lfs -text\n";

/// Only a guard against a hang: a passing wait returns when the arm does. Each
/// arm restarts a macOS event stream, which took tens of seconds with six
/// watch suites running at once. `VIGIA_TEST_CEILING` (seconds) shortens it for
/// a mutation run, where the hang is the kill.
fn arming() -> Duration {
    support::ceiling(Duration::from_secs(180))
}

/// Drive `watcher` until its store's own watch covers exactly `paths`, since a
/// finished arm is only taken while it waits for a tick.
fn store_covers(watcher: &mut Watcher<'_>, paths: &[&std::path::Path], within: Duration) {
    let canonical = |path: &std::path::Path| path.canonicalize().ok();
    let deadline = Instant::now() + within;
    loop {
        let watched = watcher.store_watched();
        if watched.len() == paths.len()
            && paths.iter().all(|path| {
                watched
                    .iter()
                    .any(|held| canonical(held) == canonical(path))
            })
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the store watched {watched:?}, not {paths:?}"
        );
        let _ = tick_within(watcher, Duration::from_millis(50));
    }
}

/// An `lfs.storage` outside the worktree that does not exist when the watch arms.
#[test]
fn lfs_storage_write_ticks() {
    let holder = support::TempDir::new("watch-lfs-storage");
    let store = holder.path().join("store");
    let scratch = lfs_scratch("watch-lfs-storage-repo", ".gitattributes", LFS_LINE, &store);
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");
    store_covers(&mut watcher, &[holder.path()], arming());

    land_object(&store);
    // Waited on directly: a stop mid-burst, as `store_covers` sends, drops the tick.
    assert!(
        tick_within(&mut watcher, arming()).is_some(),
        "the first object, landing as its store armed, produced no tick"
    );
    store_covers(&mut watcher, &[&store.join("objects")], arming());
    while tick_within(&mut watcher, IDLE).is_some() {}
    std::fs::write(store.join(OBJECT).with_extension("next"), "more\n").expect("second");
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "an object landing in the armed store produced no tick"
    );
}

/// Once the missing store appears and is watched, its ancestor's watch goes.
#[test]
fn lfs_ancestor_released() {
    let holder = support::TempDir::new("watch-lfs-released");
    let store = holder.path().join("store");
    let scratch = lfs_scratch(
        "watch-lfs-released-repo",
        ".gitattributes",
        LFS_LINE,
        &store,
    );
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");
    store_covers(&mut watcher, &[holder.path()], arming());

    std::fs::create_dir_all(store.join("objects")).expect("the store");
    store_covers(&mut watcher, &[&store.join("objects")], arming());
}

#[test]
fn linked_lfs_store_ticks() {
    let scratch = linked_scratch("watch-linked-lfs");
    std::fs::create_dir_all(scratch.path_of(".git/lfs/objects")).expect("store");
    scratch.write(".git/info/attributes", "*.png filter=lfs\n");
    let scratch = scratch.settled();
    let worktree = linked_watch(&scratch);
    let mut watcher = linked_watcher(&worktree);
    store_covers(
        &mut watcher,
        &[&scratch.path_of(".git/lfs/objects")],
        arming(),
    );
    while tick_within(&mut watcher, IDLE).is_some() {}

    land_object(&scratch.path_of(".git/lfs"));
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "an object landing in the common dir's LFS store produced no tick"
    );
}

#[test]
fn nested_lfs_attributes_arm() {
    let holder = support::TempDir::new("watch-lfs-nested");
    let store = holder.path().join("store");
    std::fs::create_dir_all(store.join("objects")).expect("store");
    let scratch = lfs_scratch(
        "watch-lfs-nested-repo",
        "assets/.gitattributes",
        LFS_LINE,
        &store,
    );
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");
    store_covers(&mut watcher, &[&store.join("objects")], arming());
    while tick_within(&mut watcher, IDLE).is_some() {}

    land_object(&store);
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "LFS named only in a nested .gitattributes left the store unwatched"
    );
}

#[test]
fn lfs_comment_does_not_arm() {
    let holder = support::TempDir::new("watch-lfs-comment");
    let store = holder.path().join("store");
    std::fs::create_dir_all(store.join("objects")).expect("store");
    let scratch = lfs_scratch(
        "watch-lfs-comment-repo",
        ".gitattributes",
        "# *.png filter=lfs\n",
        &store,
    );
    let worktree = scratch.worktree();
    let watcher = worktree.watch(WatchOptions::default()).expect("watch");
    assert!(
        !watcher.store_wanted(),
        "a commented-out LFS line armed the store"
    );
}

/// A repository that names no LFS filter, with a store set as a shared cache
/// would be.
#[test]
fn no_lfs_no_store_watch() {
    let holder = support::TempDir::new("watch-lfs-none");
    let store = holder.path().join("store");
    std::fs::create_dir_all(store.join("objects")).expect("store");
    let scratch = committed_scratch("watch-lfs-none-repo");
    // Attributes that name no LFS filter are not LFS.
    scratch.write(".gitattributes", "*.txt text eol=lf\n");
    scratch.commit_all("attributes");
    scratch.git(&["config", "lfs.storage", &store.to_string_lossy()]);
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");
    assert!(
        !watcher.store_wanted(),
        "a repository without LFS armed the store"
    );

    land_object(&store);
    assert!(
        tick_within(&mut watcher, IDLE).is_none(),
        "a repository without LFS watched the store"
    );
    assert_eq!(
        watcher.take_store_notice(),
        None,
        "a repository without LFS was told"
    );
}

#[test]
fn lfs_adopted_mid_session_arms() {
    let holder = support::TempDir::new("watch-lfs-adopted");
    let store = holder.path().join("store");
    std::fs::create_dir_all(store.join("objects")).expect("store");
    let scratch = committed_scratch("watch-lfs-adopted-repo");
    scratch.git(&["config", "lfs.storage", &store.to_string_lossy()]);
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    scratch.write(".gitattributes", LFS_LINE);
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "the attributes write produced no tick"
    );
    store_covers(&mut watcher, &[&store.join("objects")], arming());
    while tick_within(&mut watcher, IDLE).is_some() {}
    land_object(&store);
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "adopting LFS mid-session left the store unwatched"
    );
}

#[test]
fn ignored_attributes_do_not_arm() {
    let holder = support::TempDir::new("watch-lfs-ignored");
    let store = holder.path().join("store");
    std::fs::create_dir_all(store.join("objects")).expect("store");
    let scratch = committed_scratch("watch-lfs-ignored-repo");
    scratch.write(".gitignore", "vendor/\n");
    scratch.commit_all("ignore vendor");
    scratch.git(&["config", "lfs.storage", &store.to_string_lossy()]);
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    scratch.write("vendor/pkg/.gitattributes", LFS_LINE);
    while tick_within(&mut watcher, IDLE).is_some() {}
    assert!(
        !watcher.store_wanted(),
        "an ignored .gitattributes armed the store"
    );
}

#[test]
fn user_attributes_arm() {
    let holder = support::TempDir::new("watch-lfs-user");
    let store = holder.path().join("store");
    std::fs::create_dir_all(store.join("objects")).expect("store");
    let attributes = holder.path().join("attributes");
    std::fs::write(&attributes, LFS_LINE).expect("user attributes");
    let scratch = committed_scratch("watch-lfs-user-repo");
    scratch.git(&["config", "lfs.storage", &store.to_string_lossy()]);
    scratch.git(&[
        "config",
        "core.attributesFile",
        &attributes.to_string_lossy(),
    ]);
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let watcher = worktree.watch(WatchOptions::default()).expect("watch");
    assert!(
        watcher.store_wanted(),
        "LFS named in core.attributesFile left the store unwatched"
    );
}

#[test]
fn info_attributes_adopted_arms() {
    let holder = support::TempDir::new("watch-lfs-info");
    let store = holder.path().join("store");
    std::fs::create_dir_all(store.join("objects")).expect("store");
    let scratch = committed_scratch("watch-lfs-info-repo");
    scratch.git(&["config", "lfs.storage", &store.to_string_lossy()]);
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");

    scratch.write(".git/info/attributes", LFS_LINE);
    store_covers(&mut watcher, &[&store.join("objects")], arming());
}

/// Once armed, the store is not armed again by the events that follow.
#[test]
fn store_armed_once() {
    let holder = support::TempDir::new("watch-lfs-once");
    let store = holder.path().join("store");
    std::fs::create_dir_all(store.join("objects")).expect("store");
    let scratch = lfs_scratch("watch-lfs-once-repo", ".gitattributes", LFS_LINE, &store);
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");
    store_covers(&mut watcher, &[&store.join("objects")], arming());
    while tick_within(&mut watcher, IDLE).is_some() {}

    for round in 0..3 {
        scratch.write("a.txt", format!("{round}\n"));
        assert!(
            tick_within(&mut watcher, SETTLE).is_some(),
            "the write did not tick"
        );
        while tick_within(&mut watcher, IDLE).is_some() {}
    }
    assert_eq!(
        watcher.store_watched().len(),
        1,
        "the store was armed again: {:?}",
        watcher.store_watched()
    );
}

/// A store inside the worktree is under the tree's watch, and its directories
/// appearing never arm one of its own.
#[test]
fn inside_store_never_armed() {
    let scratch = Scratch::new("watch-lfs-inside");
    scratch.write("a.txt", "x\n");
    scratch.write(".gitattributes", LFS_LINE);
    scratch.commit_all("initial");
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let mut watcher = worktree.watch(WatchOptions::default()).expect("watch");
    land_object(&scratch.path_of(".git/lfs"));
    assert!(
        tick_within(&mut watcher, SETTLE).is_some(),
        "the object did not tick"
    );
    while tick_within(&mut watcher, IDLE).is_some() {}
    assert!(
        !watcher.store_wanted(),
        "a store inside the tree armed a watch of its own"
    );
}

/// `VIGIA_TEST_CEILING` lowers a wait and never raises one.
#[test]
fn ceiling_lowers_only() {
    let wait = Duration::from_secs(10);
    assert_eq!(
        support::ceiling_of(wait, None),
        wait,
        "unset changed the wait"
    );
    assert_eq!(
        support::ceiling_of(wait, Some("3")),
        Duration::from_secs(3),
        "a lower ceiling did not apply"
    );
    assert_eq!(
        support::ceiling_of(wait, Some("60")),
        wait,
        "a higher ceiling raised the wait"
    );
    assert_eq!(
        support::ceiling_of(wait, Some("soon")),
        wait,
        "garbage changed the wait"
    );
}

/// Wait for a wake from `rx`, draining any that follow it.
fn woke(rx: &mpsc::Receiver<()>, what: &str) {
    rx.recv_timeout(budget(SETTLE))
        .unwrap_or_else(|_| panic!("{what} was not reported"));
    while rx.recv_timeout(IDLE).is_ok() {}
}

#[test]
fn file_watch_saves() {
    // A file is watched through its folder: an edit in place, a save that renames a
    // new file over it, a removal, and a file made again are each reported. A
    // neighbour's write is not.
    let scratch = Scratch::new("file-watch");
    let folder = scratch.root().join("home");
    std::fs::create_dir_all(&folder).expect("make the folder");
    let path = folder.join("config");
    // The seed is written under a probe watch and seen there first. Once FSEvents
    // has handed it to one stream, a stream armed later starts after it, so the
    // seed cannot arrive late and read as the neighbour's write.
    let (probe_tx, probe_rx) = mpsc::channel();
    let probe = vigia_core::watch_file(&path, move || {
        let _ = probe_tx.send(());
    })
    .expect("arm the probe")
    .expect("the folder exists");
    std::fs::write(&path, "rail = on\n").expect("seed");
    woke(&probe_rx, "the seed");
    drop(probe);
    let (tx, rx) = mpsc::channel();
    let _watch = vigia_core::watch_file(&path, move || {
        let _ = tx.send(());
    })
    .expect("arm")
    .expect("the folder exists");
    while rx.recv_timeout(IDLE).is_ok() {}

    std::fs::write(folder.join("neighbour"), "x").expect("a neighbour");
    assert!(
        rx.recv_timeout(IDLE).is_err(),
        "a neighbour's write was reported"
    );
    std::fs::write(&path, "rail = off\n").expect("edit in place");
    woke(&rx, "an edit in place");
    let temp = folder.join("config.swp");
    std::fs::write(&temp, "rail = on\n").expect("the editor's copy");
    std::fs::rename(&temp, &path).expect("rename over");
    woke(&rx, "a rename over the file");
    std::fs::remove_file(&path).expect("remove");
    woke(&rx, "a removal");
    std::fs::write(&path, "rail = on\n").expect("make again");
    woke(&rx, "a file made again");
}

#[test]
fn file_watch_link() {
    // A file kept elsewhere and linked in is watched where it is kept.
    let scratch = Scratch::new("file-watch-link");
    std::fs::create_dir_all(scratch.root().join("dots")).expect("make the folder");
    let kept = scratch.root().join("dots/config");
    std::fs::write(&kept, "rail = on\n").expect("seed");
    if !support::made_link(&scratch, &kept.to_string_lossy(), "home/config") {
        return;
    }
    let (tx, rx) = mpsc::channel();
    let _watch = vigia_core::watch_file(&scratch.root().join("home/config"), move || {
        let _ = tx.send(());
    })
    .expect("arm")
    .expect("the folders exist");
    let temp = scratch.root().join("dots/config.tmp");
    std::fs::write(&temp, "rail = off\n").expect("the editor's copy");
    std::fs::rename(&temp, &kept).expect("rename over the kept file");
    woke(&rx, "a save where the link points");
}

#[test]
fn file_watch_no_folder() {
    // With neither the folder nor the one above it there, nothing is watched, and
    // neither is made for it.
    let scratch = Scratch::new("file-watch-none");
    let above = scratch.root().join("never");
    let armed = vigia_core::watch_file(&above.join("made/config"), || {}).expect("not an error");
    assert!(armed.is_none(), "there is no folder to arm on");
    assert!(!above.exists(), "and none was made");
}

#[test]
fn file_watch_folder_swapped() {
    // A folder removed and made again before anyone looks, or renamed away,
    // leaves the watch on something that is no longer the folder, and says so.
    let scratch = Scratch::new("file-watch-swapped");
    let folder = scratch.root().join("home");
    std::fs::create_dir(&folder).expect("make the folder");
    let path = folder.join("config");
    let (watch, rx) = file_armed(&path);
    std::fs::remove_dir(&folder).expect("remove the folder");
    std::fs::create_dir(&folder).expect("make it again at once");
    woke(&rx, "the folder's removal");
    assert!(watch.lost(), "a folder made again is not the one watched");
    drop(watch);
    let (watch, rx) = file_armed(&path);
    std::fs::write(&path, "rail = off\n").expect("save");
    woke(&rx, "a save in the folder made again");
    drop(watch);

    let (watch, rx) = file_armed(&path);
    std::fs::rename(&folder, scratch.root().join("home.bak")).expect("rename it away");
    if !cfg!(windows) {
        woke(&rx, "the folder renamed away");
        assert!(
            watch.lost(),
            "the folder renamed away is not the one watched"
        );
    }
}

/// Arm on `path`, sending each wake to a fresh channel, with nothing queued.
fn file_armed(path: &std::path::Path) -> (vigia_core::FileWatch, mpsc::Receiver<()>) {
    let (tx, rx) = mpsc::channel();
    let watch = vigia_core::watch_file(path, move || {
        let _ = tx.send(());
    })
    .expect("arm")
    .expect("a folder to arm on");
    // FSEvents can deliver a write made just before the watch armed.
    while rx.recv_timeout(IDLE).is_ok() {}
    (watch, rx)
}

#[test]
fn file_watch_folder_made() {
    // A folder made after the watch is seen from the folder above it, and the
    // watch armed again on it sees the file saved there.
    let scratch = Scratch::new("file-watch-made");
    let folder = scratch.root().join("home");
    let path = folder.join("config");
    let (watch, rx) = file_armed(&path);
    assert!(watch.waiting(), "armed on the folder above");

    std::fs::create_dir(scratch.root().join("other")).expect("a neighbour");
    assert!(
        rx.recv_timeout(IDLE).is_err(),
        "a neighbour folder was reported"
    );
    std::fs::create_dir(&folder).expect("make the folder");
    woke(&rx, "the folder being made");

    drop(watch);
    let (watch, rx) = file_armed(&path);
    assert!(!watch.waiting(), "armed on the folder itself");
    std::fs::write(&path, "rail = off\n").expect("save");
    woke(&rx, "a save in the folder made after launch");
}

#[test]
fn file_watch_folder_gone() {
    // A folder removed under the watch is reported, and one made again is seen.
    let scratch = Scratch::new("file-watch-gone");
    let folder = scratch.root().join("home");
    std::fs::create_dir(&folder).expect("make the folder");
    let path = folder.join("config");
    std::fs::write(&path, "rail = on\n").expect("seed");
    let (watch, rx) = file_armed(&path);
    assert!(!watch.waiting(), "armed on the folder itself");

    std::fs::remove_dir_all(&folder).expect("remove the folder");
    woke(&rx, "the file's removal with its folder");
    // The file's removal wakes first, and the folder's can come later.
    support::wait_for("the folder's own removal was not seen", || watch.lost());
    drop(watch);
    let (watch, rx) = file_armed(&path);
    assert!(watch.waiting(), "armed on the folder above once it is gone");

    std::fs::create_dir(&folder).expect("make it again");
    woke(&rx, "the folder made again");
    drop(watch);
    let (_watch, rx) = file_armed(&path);
    std::fs::write(&path, "rail = off\n").expect("save");
    woke(&rx, "a save in the folder made again");
    std::fs::remove_file(&path).expect("remove the file");
    woke(&rx, "the file's removal");
    std::fs::remove_dir(&folder).expect("remove the empty folder");
    if !cfg!(windows) {
        woke(&rx, "an empty folder's removal");
    }
}

#[test]
fn folder_watch_inside() {
    // What is made in the folder is told, and so is the folder's own end.
    let scratch = Scratch::new("folder-watch");
    let folder = scratch.root().join("b");
    std::fs::create_dir(&folder).expect("make the folder");
    let (tx, rx) = mpsc::channel();
    let watch = vigia_core::watch_folder(&folder, move || {
        let _ = tx.send(());
    })
    .expect("arm");
    while rx.recv_timeout(IDLE).is_ok() {}
    std::fs::write(folder.join(".git"), "gitdir: x\n").expect("write");
    woke(&rx, "a file made in the folder");
    std::fs::remove_dir_all(&folder).expect("remove the folder");
    support::wait_for("the folder's own removal was not seen", || watch.lost());
}

/// The worktree's folder removed and made again: the watch says it lost it, or
/// still hears a new file, as on macOS.
#[test]
fn root_remade() {
    let scratch = Scratch::new("watch-root-remade");
    let beside = support::TempDir::new("watch-root-remade-b");
    scratch.write("a.txt", "first\n");
    scratch.commit_all("first");
    let root = beside.path().join("b");
    scratch.git(&["worktree", "add", "-q", "-b", "b", &root.to_string_lossy()]);
    let link = std::fs::read(root.join(".git")).expect("link");
    let (tx, rx) = mpsc::channel();
    let (armed, ready) = mpsc::channel();
    let tree = root.clone();
    std::thread::spawn(move || {
        let worktree = vigia_core::Worktree::discover(&tree).expect("open");
        let mut watcher = worktree.watch(WatchOptions::default()).expect("arm");
        armed.send(watcher.stopper()).expect("ready");
        while let Some(tick) = watcher.next_tick() {
            let _ = tx.send(Ok(tick.paths));
        }
        let _ = tx.send(Err(watcher.lost()));
    });
    let _stop = ready.recv().expect("armed");

    std::fs::remove_dir_all(&root).expect("remove");
    // Windows can keep the name until the watch lets go of it.
    support::wait_for("the folder was never made again", || {
        std::fs::create_dir(&root).is_ok()
    });
    std::fs::write(root.join(".git"), link).expect("link");
    std::thread::sleep(IDLE);
    std::fs::write(root.join("fresh.txt"), "x\n").expect("write");
    let until = Instant::now() + support::ceiling(SETTLE);
    loop {
        let left = until.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left).expect("neither lost nor heard") {
            Err(lost) => {
                assert!(lost, "the watch ended and did not say why");
                break;
            }
            Ok(paths) if paths.iter().any(|path| path == "fresh.txt") => break,
            Ok(_) => {}
        }
    }
}

/// Removals that arrive while the callback is busy, as on a loaded machine.
/// Windows then tells the folder's as an error.
#[test]
fn file_watch_busy() {
    let scratch = Scratch::new("file-watch-busy");
    let folder = scratch.root().join("home");
    std::fs::create_dir(&folder).expect("make the folder");
    let (path, beside) = (folder.join("config"), folder.join("other"));
    for file in [&path, &beside] {
        std::fs::write(file, "rail = on\n").expect("seed");
    }
    let (tx, rx) = mpsc::channel();
    let watch = vigia_core::watch_file(&path, move || {
        let _ = tx.send(());
        std::thread::sleep(IDLE);
    })
    .expect("arm")
    .expect("a folder to arm on");
    while rx.recv_timeout(IDLE * 2).is_ok() {}

    std::fs::remove_file(&path).expect("remove the file");
    rx.recv_timeout(budget(SETTLE)).expect("the file's removal");
    std::fs::remove_file(&beside).expect("remove its neighbour");
    std::fs::remove_dir(&folder).expect("remove the folder");
    support::wait_for("the folder's own removal was not seen", || watch.lost());
}

/// A `hide` pattern changed through a [`vigia_core::Hider`] takes effect on the
/// running watch: a path it no longer covers wakes it.
#[test]
fn hider_unhides() {
    let scratch = Scratch::new("watch-hider");
    scratch.write("gen/out.txt", "x\n");
    scratch.commit_all("initial");
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let options = WatchOptions {
        quiet: ORDERING_QUIET,
        max_delay: Duration::from_secs(5),
    };
    let mut watcher = worktree.watch(options).expect("watch");
    watcher.hide(Some(vigia_core::Hidden::new("^gen/").expect("a pattern")));
    watcher.hider().hide(None);

    scratch.write("gen/out.txt", "y\n");
    let tick = tick_within(&mut watcher, SETTLE).expect("a path no longer hidden must tick");
    assert_eq!(tick.paths, vec!["gen/out.txt".to_owned()]);
}

/// How many times `watcher` was told a ref may have moved.
fn told_of_refs(watcher: &mut Watcher<'_>) -> std::sync::Arc<std::sync::atomic::AtomicU64> {
    let told = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let into = std::sync::Arc::clone(&told);
    watcher.on_refs(move || {
        into.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    });
    told
}

/// `written` moves a ref the diff does not depend on: the watcher says so, and
/// makes no tick of it.
fn signals_without_tick(watcher: &mut Watcher<'_>, written: impl FnOnce()) {
    let told = told_of_refs(watcher);
    written();
    assert!(
        tick_within(watcher, IDLE).is_none(),
        "a remote-tracking ref made a tick"
    );
    assert!(
        told.load(std::sync::atomic::Ordering::Relaxed) > 0,
        "a remote-tracking ref moved and nothing was told"
    );
}

#[test]
fn fetch_signals_without_tick() {
    let scratch = committed_scratch("watch-fetch");
    scratch.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let mut watcher = linked_watcher(&worktree);
    signals_without_tick(&mut watcher, || {
        scratch.git(&["update-ref", "refs/remotes/origin/other", "HEAD"]);
    });
}

#[test]
fn linked_fetch_signals() {
    let scratch = linked_scratch("watch-linked-fetch");
    scratch.git(&["update-ref", "refs/remotes/origin/side", "HEAD"]);
    let scratch = scratch.settled();
    let worktree = linked_watch(&scratch);
    let mut watcher = linked_watcher(&worktree);
    signals_without_tick(&mut watcher, || {
        scratch.git(&["update-ref", "refs/remotes/origin/side", "HEAD~1"]);
    });
}

/// A linked worktree's `refs` holds no `remotes` before the first push.
#[test]
fn first_push_signals() {
    let scratch = linked_scratch("watch-first-push");
    assert!(!scratch.path_of(".git/refs/remotes").exists());
    let worktree = linked_watch(&scratch);
    let mut watcher = linked_watcher(&worktree);
    signals_without_tick(&mut watcher, || {
        scratch.git(&["update-ref", "refs/remotes/origin/side", "HEAD"]);
    });
}

#[test]
fn tags_signal_nothing() {
    let scratch = linked_scratch("watch-tags");
    let worktree = linked_watch(&scratch);
    let mut watcher = linked_watcher(&worktree);
    let told = told_of_refs(&mut watcher);
    let before = watcher.delivered();
    scratch.git(&["tag", "v1"]);
    assert!(tick_within(&mut watcher, IDLE).is_none(), "a tag ticked");
    assert!(watcher.delivered() > before, "the tag was never seen");
    assert_eq!(told.load(std::sync::atomic::Ordering::Relaxed), 0);

    // A commit in the other worktree moves a branch, which this one is told of.
    scratch.git(&["commit", "-q", "--allow-empty", "-m", "elsewhere"]);
    assert!(tick_within(&mut watcher, SETTLE).is_some(), "no tick");
    assert!(told.load(std::sync::atomic::Ordering::Relaxed) > 0);
}

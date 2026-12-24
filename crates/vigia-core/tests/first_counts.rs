//! I4: a paint ends before every file is counted, and the worker counts the rest.

mod support;

use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant, SystemTime};

use support::{GONE, Scratch, index_of};
use vigia_core::{Churn, Frame, Named, Rediff, Standing, Worktree};

/// Longer than any count here takes, so a missing wake fails and not hangs.
const PATIENCE: Duration = Duration::from_secs(30);

/// Long enough for a wake that should not come to have come.
const QUIET: Duration = Duration::from_millis(200);

/// Files a paint draws.
const DRAWN: usize = 3;

fn name(at: usize) -> String {
    format!("src/f{at:04}.txt")
}

fn write(scratch: &Scratch, at: usize, lines: usize) {
    scratch.write(&name(at), format!("line of {at}\n").repeat(lines));
}

/// `files` committed files, each with more lines now.
fn changed(tag: &str, files: usize) -> Scratch {
    let scratch = Scratch::new(tag);
    (0..files).for_each(|at| write(&scratch, at, 1));
    scratch.commit_all("base");
    (0..files).for_each(|at| write(&scratch, at, 3));
    scratch
}

/// A walked frame that leaves every first count to its worker, and its wakes.
fn frame(worktree: &Worktree) -> (Frame<'_>, Receiver<()>) {
    let (tx, wakes) = channel();
    let mut frame = worktree.frame();
    frame.hand_to(Rediff::start(
        worktree.workdir().to_path_buf(),
        |diff| Box::new(diff.added),
        move || {
            let _ = tx.send(());
        },
    ));
    frame.count_for(Duration::ZERO);
    frame.advance().expect("advance");
    (frame, wakes)
}

fn hold(frame: &Frame, held: bool) {
    frame.worker().expect("a worker").hold(held);
}

/// One paint that draws the first `drawn` files and asks for the total.
fn paint(frame: &mut Frame, drawn: usize) -> Option<Churn> {
    frame.open_window().expect("open");
    for at in 0..drawn {
        frame.diff(at).expect("diff");
    }
    let total = frame.churn().expect("churn");
    frame.close_window();
    total
}

/// Paint once per wake until there is a total.
fn counted(frame: &mut Frame, wakes: &Receiver<()>) -> Churn {
    loop {
        if let Some(total) = paint(frame, DRAWN) {
            return total;
        }
        wakes
            .recv_timeout(PATIENCE)
            .expect("no wake with the total");
    }
}

/// The total of a frame that counts everything itself.
fn truth(worktree: &Worktree, standing: &Standing) -> Churn {
    let mut frame = worktree.frame();
    frame.stand(standing.clone());
    frame.advance().expect("advance");
    frame.churn().expect("churn").expect("a total")
}

/// The files a paint reads follow what it draws, however many changed.
#[test]
fn reads_follow_the_window() {
    let reads = [40, 400].map(|files| {
        let scratch = changed("counts-window", files);
        let worktree = scratch.worktree();
        let (mut frame, _wakes) = frame(&worktree);
        hold(&frame, true);
        assert_eq!(
            paint(&mut frame, DRAWN),
            None,
            "a part was given as the total"
        );
        let stats = frame.stats();
        assert_eq!(stats.handed, (files - DRAWN) as u64);
        stats.computed + stats.measured
    });
    assert_eq!(reads, [DRAWN as u64; 2], "files read by the first paint");
}

/// One wake, when the last file is counted, and nothing after it.
#[test]
fn one_wake() {
    let scratch = changed("counts-wake", 60);
    scratch.wait_settled();
    let worktree = scratch.worktree();
    let (mut frame, wakes) = frame(&worktree);
    assert_eq!(paint(&mut frame, DRAWN), None);
    wakes.recv_timeout(PATIENCE).expect("the count");
    let total = paint(&mut frame, DRAWN);
    assert_eq!(total, Some(truth(&worktree, &Standing::Current)));
    let after = frame.stats();
    assert_eq!(after.measured, (60 - DRAWN) as u64, "a file counted twice");
    assert_eq!(paint(&mut frame, DRAWN), total);
    assert_eq!(frame.stats().handed, after.handed, "asked again");
    assert_eq!(
        frame.settles_in(SystemTime::now()),
        None,
        "a timer was left"
    );
    assert_eq!(wakes.recv_timeout(QUIET), Err(RecvTimeoutError::Timeout));
}

/// A count that goes on for longer than it should wakes the pane once to say so.
#[test]
fn slow_count_told() {
    let scratch = changed("counts-told", 600);
    scratch.wait_settled();
    let worktree = scratch.worktree();
    let (mut frame, wakes) = frame(&worktree);
    frame.count_briefly(Duration::from_millis(1));
    hold(&frame, true);
    assert_eq!(paint(&mut frame, 0), None);
    std::thread::sleep(Duration::from_millis(2));
    assert!(!frame.count_short());
    hold(&frame, false);
    wakes.recv_timeout(PATIENCE).expect("the pane is not told");
    wakes.recv_timeout(PATIENCE).expect("the count");
    assert!(paint(&mut frame, 0).is_some());
    assert_eq!(wakes.recv_timeout(QUIET), Err(RecvTimeoutError::Timeout));
}

/// A count known to end soon is a short one, and one nothing is known of is not.
#[test]
fn short_count() {
    let scratch = changed("counts-short", 30);
    let worktree = scratch.worktree();
    let (mut frame, _wakes) = frame(&worktree);
    hold(&frame, true);
    paint(&mut frame, 0);
    assert!(!frame.count_short() && !frame.count_known());
    // Told once: a walk does not make a long count a short one.
    frame.count_briefly(PATIENCE);
    frame.advance().expect("advance");
    paint(&mut frame, 0);
    assert!(!frame.count_short());
    let (mut other, _wakes) = self::frame(&worktree);
    other.count_briefly(PATIENCE);
    hold(&other, true);
    paint(&mut other, 0);
    assert!(other.count_short());
}

/// A drawn file the worker has for its diff is not counted beside that.
#[test]
fn drawn_file_asked_once() {
    let scratch = changed("counts-once", 20);
    write(&scratch, 0, 200_000);
    let worktree = scratch.worktree();
    let (mut frame, wakes) = frame(&worktree);
    hold(&frame, true);
    assert_eq!(paint(&mut frame, 1), None);
    assert_eq!(frame.stats().handed, 20);
    hold(&frame, false);
    assert_eq!(counted(&mut frame, &wakes).added, 19 * 2 + 199_999);
}

/// A new file too large to read on the paint is a short count as well.
#[test]
fn large_file_short() {
    let scratch = Scratch::new("counts-large");
    scratch.write("large.txt", "a line of text\n".repeat(200_000));
    let worktree = scratch.worktree();
    let (mut frame, _wakes) = frame(&worktree);
    frame.count_for(PATIENCE);
    hold(&frame, true);
    assert_eq!(paint(&mut frame, 0), None);
    assert!(frame.count_short(), "the pane would say it for one frame");

    // One that takes longer is said at once, for no other file wakes the pane.
    scratch.write("large.txt", "a line of text\n".repeat(400_000));
    let (mut frame, _wakes) = self::frame(&worktree);
    frame.count_for(PATIENCE);
    hold(&frame, true);
    assert_eq!(paint(&mut frame, 0), None);
    assert!(!frame.count_short());
}

/// The count lands with no `stat` of its own where the walk's can say.
#[cfg(unix)]
#[test]
fn landing_stats_nothing() {
    let scratch = changed("counts-stat", 40);
    scratch.wait_settled();
    let worktree = scratch.worktree();
    let (mut frame, wakes) = frame(&worktree);
    paint(&mut frame, 0);
    let before = frame.stats().probes;
    wakes.recv_timeout(PATIENCE).expect("the count");
    assert!(paint(&mut frame, 0).is_some());
    assert_eq!(frame.stats().probes, before);
}

/// Files written moments before the count are counted again once they settle.
#[test]
fn young_files_settle() {
    let scratch = changed("counts-young", 20);
    let worktree = scratch.worktree();
    let (mut frame, wakes) = frame(&worktree);
    // Stamped now, or a slow runner's have settled already.
    write(&scratch, 9, 7);
    frame.advance().expect("advance");
    counted(&mut frame, &wakes);
    assert!(
        frame.settles_in(SystemTime::now()).is_some(),
        "nothing reads a file again that was counted before it settled"
    );
}

/// A tree written faster than it is counted still gets a total: a walk keeps
/// the counts made before it.
#[test]
fn walks_keep_counts() {
    let scratch = changed("counts-walks", 1_000);
    scratch.wait_settled();
    let worktree = scratch.worktree();
    let (mut frame, _wakes) = frame(&worktree);
    let until = Instant::now() + PATIENCE;
    while paint(&mut frame, 0).is_none() {
        assert!(Instant::now() < until, "each walk began the count again");
        std::thread::sleep(Duration::from_millis(2));
        frame.advance().expect("advance");
    }
    assert!(
        frame.stats().walks > 2,
        "the count ended before a walk came"
    );
    assert_eq!(
        paint(&mut frame, 0),
        Some(truth(&worktree, &Standing::Current))
    );
}

/// A file written after it was counted and before the count landed.
#[test]
fn write_during_count() {
    let scratch = changed("counts-write", 30);
    let worktree = scratch.worktree();
    let (mut frame, wakes) = frame(&worktree);
    assert_eq!(paint(&mut frame, DRAWN), None);
    wakes.recv_timeout(PATIENCE).expect("the count");
    write(&scratch, 20, 9);
    let dropped = frame.stats().dropped;
    frame.advance().expect("advance");
    assert_eq!(frame.stats().dropped, dropped + 1, "the old count was held");
    let total = counted(&mut frame, &wakes);
    assert_eq!(total, truth(&worktree, &Standing::Current));
}

/// A count of one comparison does not land in another.
#[test]
fn other_comparison() {
    let scratch = changed("counts-stand", 30);
    scratch.git(&["add", "-A"]);
    scratch.git(&["commit", "-qm", "longer"]);
    (0..30).for_each(|at| write(&scratch, at, 8));
    let worktree = scratch.worktree();
    let (mut frame, wakes) = frame(&worktree);
    assert_eq!(paint(&mut frame, 0), None);
    wakes.recv_timeout(PATIENCE).expect("the count");
    let id = scratch.git(&["rev-parse", "HEAD~1"]);
    let at = gix::ObjectId::from_hex(id.trim().as_bytes()).expect("an id");
    let since = Standing::From {
        at,
        named: String::new(),
    };
    frame.stand(since.clone());
    frame.advance().expect("advance");
    let total = counted(&mut frame, &wakes);
    assert_eq!(total, truth(&worktree, &since));
    assert_ne!(total, truth(&worktree, &Standing::Current));
}

/// Dropping the frame ends the worker, though most files are not counted yet.
#[test]
fn dropped_during_count() {
    let scratch = changed("counts-quit", 400);
    let worktree = scratch.worktree();
    let (mut frame, wakes) = frame(&worktree);
    hold(&frame, true);
    assert_eq!(paint(&mut frame, 0), None);
    drop(frame);
    assert_eq!(
        wakes.recv_timeout(PATIENCE),
        Err(RecvTimeoutError::Disconnected),
        "the worker went on"
    );
}

/// A file that failed to read is counted beside the counts under way.
#[test]
fn failed_file_joins() {
    let scratch = Scratch::with_a_missing_blob("counts-failed");
    (0..20).for_each(|at| write(&scratch, at, 2));
    let worktree = scratch.worktree();
    let (mut frame, wakes) = frame(&worktree);
    hold(&frame, true);
    assert_eq!(paint(&mut frame, 0), None);
    let at = index_of(&frame, GONE);
    let (_, diff) = frame.diff(at).expect("diff");
    assert!(
        diff.unreadable.is_some(),
        "the fixture did not fail the read"
    );
    assert_eq!(paint(&mut frame, 0), None);
    hold(&frame, false);
    // The one readable edit beside it, and the new files.
    assert_eq!(counted(&mut frame, &wakes).added, 1 + 20 * 2);
}

/// Windows lists a file's old length and time while it is written, so one the
/// watcher named is looked at however long its count was put off.
#[test]
fn named_until_looked_at() {
    let scratch = changed("counts-named", 30);
    scratch.wait_settled();
    let worktree = scratch.worktree();
    let (mut frame, wakes) = frame(&worktree);
    frame.undate_walk();
    frame.watcher_named(Named::default());
    frame.advance().expect("advance");
    // Heard while nothing is named, so only the mark below is on the file.
    frame.watcher_named(Named::default());
    frame.advance().expect("advance");
    assert_eq!(paint(&mut frame, 0), None);
    wakes.recv_timeout(PATIENCE).expect("the count");
    // The same length and time with one line fewer.
    let path = scratch.root().join(name(20));
    let old = std::fs::metadata(&path).and_then(|meta| meta.modified());
    let text = std::fs::read_to_string(&path).expect("read");
    scratch.write_at(&name(20), text.replacen('\n', " ", 2), old.expect("a time"));
    frame.watcher_named(Named::of(&[&name(20)]));
    frame.advance().expect("advance");
    let total = counted(&mut frame, &wakes);
    assert_eq!(total, truth(&worktree, &Standing::Current));
}

/// Counted files that are all written again are asked for a few on each paint,
/// however many there are. The total stands meanwhile, and the wakes end with
/// the last of them.
#[test]
fn asks_spread() {
    for files in [40, 160] {
        let scratch = changed("counts-spread", files);
        scratch.wait_settled();
        let worktree = scratch.worktree();
        let (mut frame, wakes) = frame(&worktree);
        let before = counted(&mut frame, &wakes);
        // Each past the size a paint reads itself, however fast it is.
        (0..files).for_each(|at| write(&scratch, at, 2_000));
        scratch.wait_settled();
        frame.advance().expect("advance");
        while wakes.try_recv().is_ok() {}
        frame.ask_for(Duration::ZERO);
        let whole = truth(&worktree, &Standing::Current);
        let mut asked = 0;
        loop {
            let handed = frame.stats().handed;
            let total = paint(&mut frame, 0).expect("the total stands");
            assert!((before.added..=whole.added).contains(&total.added));
            let now = frame.stats().handed - handed;
            assert!(now <= 1, "{files} files: one paint asked for {now}");
            asked += now;
            // A drag asks for the height with no paint under way.
            frame.height(|_, _| 1).expect("height");
            assert_eq!(frame.stats().handed, handed + now, "asked between paints");
            if total == whole {
                break;
            }
            wakes.recv_timeout(PATIENCE).expect("a file left behind");
        }
        assert_eq!(asked, files as u64);
        let handed = frame.stats().handed;
        while wakes.recv_timeout(QUIET).is_ok() {
            assert_eq!(paint(&mut frame, 0), Some(whole));
        }
        assert_eq!(frame.stats().handed, handed, "asked again");
    }
}

//! A large changed file is diffed by a worker, and the frame draws what it had
//! until the answer lands.

mod support;

use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use support::{Scratch, absolute_gates_apply, exclusively_timed, index_of};
use vigia_core::{Frame, Freshness, HANDED_BYTES, HANDED_WAIT, Rediff, Standing, Worktree};

/// Lines of a file past the threshold on one side alone.
const LARGE: usize = 4_000;

/// Longer than any answer here takes, so a missing one fails and not hangs.
const PATIENCE: Duration = Duration::from_secs(30);

fn lines(count: usize, tag: &str) -> String {
    (0..count).map(|n| format!("line {n} of {tag}\n")).collect()
}

/// `large.txt` and `small.txt`, committed, and `large.txt` written again.
fn large(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write("large.txt", lines(LARGE, "a"));
    scratch.write("small.txt", "one\n");
    scratch.commit_all("base");
    edit(&scratch, "first");
    scratch
}

fn edit(scratch: &Scratch, text: &str) {
    let mut body = lines(LARGE, "a");
    body.push_str(text);
    body.push('\n');
    scratch.write("large.txt", body);
}

/// A frame with a worker, and the wakes it sends.
fn handing<'w>(worktree: &'w Worktree) -> (Frame<'w>, Receiver<()>) {
    let (tx, wakes) = channel();
    let mut frame = worktree.frame();
    frame.hand_to(Rediff::start(
        worktree.workdir().to_path_buf(),
        |diff| Box::new(diff.added),
        move || {
            let _ = tx.send(());
        },
    ));
    frame.advance().expect("advance");
    (frame, wakes)
}

/// One paint that draws `path`: how fresh its diff was, and the added lines.
fn paint(frame: &mut Frame, path: &str) -> (Freshness, Vec<String>) {
    frame.open_window().expect("open");
    let at = index_of(frame, path);
    let (_, diff) = frame.diff(at).expect("diff");
    let drawn = (
        diff.freshness,
        diff.hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .filter(|line| line.kind == vigia_core::LineKind::Added)
            .map(|line| line.text.clone())
            .collect(),
    );
    frame.close_window();
    drawn
}

/// Paint `path` once per wake until its diff is current.
fn landed(frame: &mut Frame, wakes: &Receiver<()>, path: &str) -> Vec<String> {
    let until = Instant::now() + PATIENCE;
    loop {
        let (freshness, added) = paint(frame, path);
        if freshness == Freshness::Current {
            return added;
        }
        assert!(Instant::now() < until, "no answer landed");
        wakes
            .recv_timeout(PATIENCE)
            .expect("a stale file with no wake coming");
    }
}

fn hold(frame: &Frame, held: bool) {
    frame.worker().expect("a worker").hold(held);
}

#[test]
fn small_files_stay_here() {
    let scratch = large("rediff-small");
    scratch.write("small.txt", "two\n");
    let worktree = scratch.worktree();
    let (mut frame, _wakes) = handing(&worktree);
    hold(&frame, true);
    assert_eq!(
        paint(&mut frame, "small.txt"),
        (Freshness::Current, vec!["two".to_owned()])
    );
    assert_eq!(frame.stats().handed, 0, "a small file went to the worker");
}

#[test]
fn threshold_counts_both_sides() {
    let half = HANDED_BYTES as usize / 2;
    let scratch = Scratch::new("rediff-threshold");
    scratch.write("at.txt", "x\n".repeat(half / 2));
    scratch.write("past.txt", "x\n".repeat(half / 2));
    scratch.commit_all("base");
    scratch.write("at.txt", "y\n".repeat(half / 2));
    scratch.write("past.txt", format!("{}z", "y\n".repeat(half / 2)));
    let worktree = scratch.worktree();
    let (mut frame, _wakes) = handing(&worktree);
    hold(&frame, true);
    assert_eq!(paint(&mut frame, "at.txt").0, Freshness::Current);
    assert_eq!(paint(&mut frame, "past.txt").0, Freshness::Pending);
}

#[test]
fn large_binary_stays_here() {
    let scratch = large("rediff-binary");
    scratch.write("blob.bin", vec![0u8; 1024 * 1024]);
    let worktree = scratch.worktree();
    let (mut frame, _wakes) = handing(&worktree);
    hold(&frame, true);
    assert_eq!(paint(&mut frame, "blob.bin").0, Freshness::Current);
}

#[test]
fn stale_until_landed() {
    let scratch = large("rediff-stale");
    let worktree = scratch.worktree();
    let (mut frame, wakes) = handing(&worktree);
    hold(&frame, true);
    assert_eq!(
        paint(&mut frame, "large.txt"),
        (Freshness::Pending, vec![]),
        "a file never read has nothing to draw"
    );
    hold(&frame, false);
    assert_eq!(landed(&mut frame, &wakes, "large.txt"), ["first"]);

    hold(&frame, true);
    edit(&scratch, "second");
    frame.advance().expect("advance");
    for _ in 0..3 {
        assert_eq!(
            paint(&mut frame, "large.txt"),
            (Freshness::Stale, vec!["first".to_owned()]),
            "the last diff stays, and says it is old"
        );
    }
    let before = frame.stats();
    hold(&frame, false);
    assert_eq!(landed(&mut frame, &wakes, "large.txt"), ["second"]);
    let after = frame.stats();
    assert_eq!(after.computed - before.computed, 1, "replaced once");
    assert_eq!(after.handed, 2, "asked for once per version");
}

#[test]
fn landing_asks_once() {
    let scratch = large("rediff-loop");
    let worktree = scratch.worktree();
    let (mut frame, wakes) = handing(&worktree);
    landed(&mut frame, &wakes, "large.txt");
    while wakes.try_recv().is_ok() {}
    let handed = frame.stats().handed;
    for _ in 0..20 {
        assert_eq!(paint(&mut frame, "large.txt").0, Freshness::Current);
    }
    assert_eq!(
        frame.stats().handed,
        handed,
        "a paint inside the settle margin asked again, so each answer would \
         bring the paint that asks for the next"
    );
    assert!(
        wakes.recv_timeout(Duration::from_millis(100)).is_err(),
        "an idle worker woke the pane"
    );
    // Not before the margin ends, and once then.
    let left = frame
        .settles_in(std::time::SystemTime::now())
        .expect("an unsettled read is read again once it settles");
    std::thread::sleep(left + Duration::from_millis(50));
    frame
        .advance_if_settled(std::time::SystemTime::now())
        .expect("advance");
    assert_eq!(
        landed(&mut frame, &wakes, "large.txt"),
        ["first"],
        "read again at the margin's end"
    );
    assert_eq!(frame.stats().handed, handed + 1);
    assert_eq!(frame.settles_in(std::time::SystemTime::now()), None);
}

#[test]
fn older_version_dropped() {
    let scratch = large("rediff-older");
    let worktree = scratch.worktree();
    let (mut frame, wakes) = handing(&worktree);
    landed(&mut frame, &wakes, "large.txt");
    while wakes.try_recv().is_ok() {}

    // Asked for with no paint waiting, so the answer sits until the next one.
    edit(&scratch, "second");
    frame.advance().expect("advance");
    let at = index_of(&frame, "large.txt");
    frame.diff(at).expect("diff");
    wakes.recv_timeout(PATIENCE).expect("the second version");
    edit(&scratch, "third, and longer");
    let dropped = frame.stats().dropped;
    hold(&frame, true);
    assert_eq!(
        paint(&mut frame, "large.txt"),
        (Freshness::Stale, vec!["first".to_owned()]),
        "an answer for a version already replaced was drawn"
    );
    assert_eq!(frame.stats().dropped - dropped, 1);
    hold(&frame, false);
    frame.advance().expect("advance");
    assert_eq!(
        landed(&mut frame, &wakes, "large.txt"),
        ["third, and longer"]
    );
}

#[test]
fn other_comparison_dropped() {
    let scratch = large("rediff-standing");
    scratch.commit_all("second");
    let worktree = scratch.worktree();
    edit(&scratch, "on the tree");
    let (mut frame, wakes) = handing(&worktree);
    let at = index_of(&frame, "large.txt");
    frame.diff(at).expect("diff");
    wakes.recv_timeout(PATIENCE).expect("the tree's diff");
    let head = scratch.git(&["rev-parse", "HEAD"]);
    frame.stand(Standing::Only {
        at: head.trim().parse().expect("an id"),
        named: "second".to_owned(),
    });
    frame.advance().expect("advance");
    assert_eq!(landed(&mut frame, &wakes, "large.txt"), ["first"]);
    assert_eq!(frame.stats().dropped, 1);
}

#[test]
fn attributes_keep_diff() {
    let scratch = large("rediff-attributes");
    let worktree = scratch.worktree();
    let (mut frame, wakes) = handing(&worktree);
    landed(&mut frame, &wakes, "large.txt");
    hold(&frame, true);
    scratch.write(".gitattributes", "large.txt -diff\n");
    frame.advance().expect("advance");
    assert_eq!(
        paint(&mut frame, "large.txt"),
        // `-diff` reads nothing, so it is answered here.
        (Freshness::Current, vec![])
    );
    scratch.write(".gitattributes", "*.md -diff\n");
    frame.advance().expect("advance");
    assert_eq!(paint(&mut frame, "large.txt").0, Freshness::Pending);
    hold(&frame, false);
    assert_eq!(landed(&mut frame, &wakes, "large.txt"), ["first"]);
    hold(&frame, true);
    scratch.write(".gitattributes", "*.rs -diff\n");
    frame.advance().expect("advance");
    assert_eq!(
        paint(&mut frame, "large.txt"),
        (Freshness::Stale, vec!["first".to_owned()]),
        "new attributes took the diff off the screen"
    );
}

/// Switched between two walks, so the answer in hand is from this one.
#[test]
fn switched_view_is_stale() {
    let scratch = large("rediff-switch");
    let worktree = scratch.worktree();
    let (mut frame, wakes) = handing(&worktree);
    landed(&mut frame, &wakes, "large.txt");
    hold(&frame, true);
    frame.draw_svg(false);
    assert_eq!(paint(&mut frame, "large.txt").0, Freshness::Stale);
    hold(&frame, false);
    assert_eq!(landed(&mut frame, &wakes, "large.txt"), ["first"]);
}

/// An answer asked for before a switch is of a diff nobody draws now, though
/// neither side of the file moved.
#[test]
fn switched_answer_dropped() {
    let scratch = large("rediff-flight");
    let worktree = scratch.worktree();
    let (mut frame, wakes) = handing(&worktree);
    let at = index_of(&frame, "large.txt");
    frame.diff(at).expect("diff");
    wakes.recv_timeout(PATIENCE).expect("the diff");
    frame.draw_svg(false);
    landed(&mut frame, &wakes, "large.txt");
    assert_eq!(frame.stats().dropped, 1);
}

#[test]
fn queue_follows_window() {
    let scratch = large("rediff-window");
    scratch.write("second.txt", lines(LARGE, "new"));
    let worktree = scratch.worktree();
    let (mut frame, wakes) = handing(&worktree);
    hold(&frame, true);
    paint(&mut frame, "large.txt");
    // The next paint draws another file, so the first is not built.
    paint(&mut frame, "second.txt");
    hold(&frame, false);
    landed(&mut frame, &wakes, "second.txt");
    assert_eq!(frame.stats().computed, 1);
    let at = index_of(&frame, "large.txt");
    assert!(frame.cached_diff(at).is_none(), "built and never drawn");
    assert_eq!(frame.stats().measured, 0);
    let at = index_of(&frame, "second.txt");
    let (_, diff) = frame.diff(at).expect("diff");
    assert_ne!(
        format!("{:?}", diff.hunks[0].digested),
        format!("{:?}", vigia_core::Digested::default()),
        "the paint was left to hash the hunk"
    );
}

/// A file scrolled away before its first diff is read for its count alone.
#[test]
fn undrawn_diff_counts() {
    undrawn(false);
    undrawn(true);
}

/// With a walk between the paints, or with none.
fn undrawn(walked: bool) {
    let scratch = large(&format!("rediff-undrawn-{walked}"));
    let worktree = scratch.worktree();
    let (mut frame, wakes) = handing(&worktree);
    hold(&frame, true);
    let before = frame.stats();
    for drawn in [true, false] {
        frame.open_window().expect("open");
        if drawn {
            let at = index_of(&frame, "large.txt");
            frame.diff(at).expect("diff");
        }
        assert_eq!(frame.churn().expect("churn"), None);
        frame.close_window();
        if walked {
            frame.advance().expect("advance");
        }
    }
    if walked {
        frame.open_window().expect("open");
        frame.churn().expect("churn");
        frame.close_window();
    }
    while wakes.try_recv().is_ok() {}
    hold(&frame, false);
    wakes.recv_timeout(PATIENCE).expect("the count");
    frame.open_window().expect("open");
    frame.close_window();
    let after = frame.stats();
    assert_eq!(
        after.computed, before.computed,
        "a diff nobody drew was built"
    );
    assert_eq!(after.measured - before.measured, 1);
    assert!(
        frame.settles_in(std::time::SystemTime::now()).is_some(),
        "an unsettled count is never read again"
    );
}

/// A count read from a version since replaced is asked for again by the paint
/// that drops it, with no walk to bring it back.
#[test]
fn dropped_count_asked_again() {
    let scratch = large("rediff-recount");
    let worktree = scratch.worktree();
    let (mut frame, wakes) = handing(&worktree);
    frame.churn().expect("churn");
    wakes.recv_timeout(PATIENCE).expect("the first count");
    edit(&scratch, "second, and longer");
    let count = |frame: &mut Frame| {
        frame.open_window().expect("open");
        let total = frame.churn().expect("churn");
        frame.close_window();
        total
    };
    let mut total = count(&mut frame);
    assert_eq!(frame.stats().dropped, 1);
    if total.is_none() {
        wakes.recv_timeout(PATIENCE).expect("the second count");
        total = count(&mut frame);
    }
    assert_eq!(total.expect("a total").added, 1);
}

/// Switching how SVGs are drawn counts the files again, with no walk.
#[test]
fn switched_view_recounts() {
    let scratch = Scratch::new("rediff-svg");
    let svg = |tag: &str| {
        let shapes: String = (0..3_000)
            .map(|n| format!("<path d=\"M{n} 0 {tag}\"/>\n"))
            .collect();
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\">\n{shapes}</svg>\n"
        )
    };
    scratch.write("large.svg", svg("a"));
    scratch.commit_all("base");
    scratch.write("large.svg", svg("b"));
    let worktree = scratch.worktree();
    let (mut frame, wakes) = handing(&worktree);
    frame.draw_svg(false);
    landed(&mut frame, &wakes, "large.svg");
    let measured = frame.stats().measured;
    frame.draw_svg(true);
    let until = Instant::now() + PATIENCE;
    loop {
        frame.open_window().expect("open");
        frame.churn().expect("churn");
        frame.close_window();
        if frame.stats().measured > measured {
            break;
        }
        assert!(Instant::now() < until, "the old count stood");
        let _ = wakes.recv_timeout(Duration::from_millis(100));
    }
}

/// The answer in hand is still asked whether its file moved, before any walk.
#[test]
fn write_before_the_walk() {
    let scratch = large("rediff-early");
    let worktree = scratch.worktree();
    let (mut frame, wakes) = handing(&worktree);
    landed(&mut frame, &wakes, "large.txt");
    hold(&frame, true);
    edit(&scratch, "second, not walked yet");
    assert_eq!(paint(&mut frame, "large.txt").0, Freshness::Stale);
}

#[test]
fn counts_land_later() {
    let rows = |_: &vigia_core::FileChange, span: &vigia_core::FileSpan| span.lines as usize;
    let scratch = large("rediff-heights");
    let worktree = scratch.worktree();
    let (mut frame, wakes) = handing(&worktree);
    hold(&frame, true);
    frame.open_window().expect("open");
    assert_eq!(frame.height(rows).expect("height"), 0);
    assert_eq!(
        frame.churn().expect("churn"),
        None,
        "a total short of one file was given as the run's"
    );
    frame.close_window();
    hold(&frame, false);
    wakes.recv_timeout(PATIENCE).expect("the count");
    frame.open_window().expect("open");
    assert_eq!(frame.churn().expect("churn").expect("a total").added, 1);
    assert_eq!(frame.height(rows).expect("height"), 4, "3 context and 1");
    frame.close_window();
    assert_eq!(frame.stats().measured, 1);
    assert_eq!(frame.stats().computed, 0, "a count built a diff");
}

#[test]
fn unreadable_says_so_once() {
    let scratch = large("rediff-unreadable");
    scratch.point_at_a_missing_blob("large.txt");
    let worktree = scratch.worktree();
    let (mut frame, wakes) = handing(&worktree);
    landed(&mut frame, &wakes, "large.txt");
    let at = index_of(&frame, "large.txt");
    let handed = frame.stats().handed;
    for _ in 0..5 {
        frame.open_window().expect("open");
        let (_, diff) = frame.diff(at).expect("diff");
        assert_eq!(
            diff.unreadable.as_deref(),
            Some("the index names a missing blob")
        );
        assert_eq!(diff.freshness, Freshness::Current);
        frame.close_window();
    }
    assert_eq!(frame.stats().handed, handed, "each paint asked again");
    // A blob can arrive, so a settled failure is still asked again each walk.
    scratch.wait_settled();
    while wakes.try_recv().is_ok() {}
    let handed = frame.stats().handed;
    for walks in 1..=2 {
        frame.advance().expect("advance");
        paint(&mut frame, "large.txt");
        assert_eq!(frame.stats().handed, handed + walks);
        wakes.recv_timeout(PATIENCE).expect("the failure again");
        // Taken here, or the next walk's paint would take it and not ask.
        paint(&mut frame, "large.txt");
    }
    hold(&frame, true);
    edit(&scratch, "second");
    frame.advance().expect("advance");
    assert_eq!(paint(&mut frame, "large.txt").0, Freshness::Stale);
}

#[test]
fn wait_is_spent_once() {
    if !absolute_gates_apply("cargo test --release -p vigia-core --test rediff") {
        return;
    }
    let _timed = exclusively_timed();
    let scratch = large("rediff-wait");
    for n in 0..8 {
        scratch.write(&format!("more_{n}.txt"), lines(LARGE, "new"));
    }
    let worktree = scratch.worktree();
    let (mut frame, _wakes) = handing(&worktree);
    hold(&frame, true);
    let files = frame.files().len();
    let mut draw = || {
        let began = Instant::now();
        frame.open_window().expect("open");
        for at in 0..files {
            frame.diff(at).expect("diff");
        }
        frame.churn().expect("churn");
        frame.close_window();
        began.elapsed()
    };
    let asking = draw();
    let again = (0..5).map(|_| draw()).min().expect("five paints");
    assert!(
        asking >= HANDED_WAIT && asking < HANDED_WAIT * 2,
        "nine files waited {asking:?} between them"
    );
    assert!(
        again < HANDED_WAIT / 2,
        "a paint that asked for nothing new waited: {again:?}"
    );
}

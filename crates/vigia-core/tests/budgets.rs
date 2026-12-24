//! The budgets from `SPEC.md` §3, as gates rather than aspirations.

mod support;

use std::cell::RefCell;
use std::time::Duration;

use support::{
    COARSE_TICK, FLOOR_TICKS, Scratch, absolute_gates_apply, budget, delta, fetch_all,
    highlight_delta, highlight_window, holds_p99, holds_p99_rounds, holds_p99_ticked, materialise,
    settle, time, time_cpu, timed_cpu,
};
use vigia_core::{
    CHECKPOINT_STRIDE, ChangeKind, ChangeOptions, Class, FileChange, Frame, FrameStats,
    HighlightStats, Highlighter, LineKind, RETAINED_HUNKS, Samples, Worktree,
};

/// I4: first paint on a 100k-line diff.
const I4_FIRST_PAINT: Duration = Duration::from_millis(100);
/// I7: startup to first paint.
const I7_STARTUP: Duration = Duration::from_millis(50);
/// I9: steady-state frame time.
const I9_FRAME: Duration = Duration::from_millis(16);

/// Files in the large fixture, and lines in each.
const FILES: usize = 100;
const LINES: usize = 500;

/// Best of `n`, which measures what the code can do rather than what the
/// machine happened to be doing at the time.
fn best_of(n: usize, mut measure: impl FnMut() -> Duration) -> Duration {
    (0..n)
        .map(|_| measure())
        .min()
        .expect("at least one measurement")
}

fn changes_of(worktree: &Worktree) -> Vec<FileChange> {
    worktree
        .changes()
        .expect("enumerate")
        .map(|c| c.expect("change"))
        .collect()
}

/// Frames discarded before sampling begins.
const WARMUP_FRAMES: usize = 50;

/// Frames actually sampled.
const SAMPLED_FRAMES: usize = 250;

/// Untracked files beside the deletion in `deletion_frame`.
const BESIDE_DELETION: usize = 20;

/// Files in the small fixture, which differs from the large one only in count.
const FEW_FILES: usize = 4;

/// The path present in both fixtures, so the content compared is identical.
const SHARED_PATH: &str = "src/mod_0.rs";

/// The one-line edit, identical in both fixtures so the bytes are comparable.
const EDITED_LINE: &str = "fn edited() { let value = 0; }";

/// Settle a frame over `scratch`, edit one line, and report what the next frame
/// cost.
fn cost_of_a_one_line_edit(scratch: &Scratch, files: usize) -> FrameStats {
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    // Guard the fixture. Every assertion below is about a frame over `files`
    // changed files, and would measure nothing if it were not one.
    assert_eq!(
        frame.files().len(),
        files,
        "fixture reported {} changed files, not {files}",
        frame.files().len()
    );
    assert_eq!(
        frame.tracked(),
        files,
        "settled frame holds {} diffs for {files} changed files",
        frame.tracked()
    );

    scratch.edit_line(SHARED_PATH, 0, EDITED_LINE);

    let before = frame.stats();
    materialise(&mut frame);
    delta(before, frame.stats())
}

/// Of `gix`: nothing. Every count here is this crate's own.
#[test]
fn a_frame_recomputes_only_what_changed() {
    // I2a, and the counts are exact rather than ratios, so this gate is
    // hardware-independent and takes no slack.
    let few = Scratch::large_diff("i2a-few", FEW_FILES, LINES);
    let many = Scratch::large_diff("i2a-many", FILES, LINES);

    let few_cost = cost_of_a_one_line_edit(&few, FEW_FILES);
    let many_cost = cost_of_a_one_line_edit(&many, FILES);

    for (label, files, cost) in [("few", FEW_FILES, few_cost), ("many", FILES, many_cost)] {
        assert_eq!(
            cost.computed, 1,
            "{label}: one line changed in one file, and the frame recomputed \
             {} diffs",
            cost.computed
        );
        assert_eq!(
            cost.reused,
            (files - 1) as u64,
            "{label}: the frame reused {} of the {} diffs it was asked for, so \
             it did not visit every file",
            cost.reused,
            files - 1
        );
    }

    // The claim itself: identical content, edited identically, has to cost
    // identical bytes whether three other files changed or ninety-nine did.
    // There is no shared term here for a uniform inflation to cancel against.
    assert_eq!(
        few_cost.bytes, many_cost.bytes,
        "recomputing {SHARED_PATH} read {} bytes among {FEW_FILES} changed files \
         and {} among {FILES}, so the frame path reads files it was not asked \
         about",
        few_cost.bytes, many_cost.bytes
    );

    // Non-vacuity: a frame that read nothing would satisfy the line above.
    let on_disk = std::fs::metadata(many.path_of(SHARED_PATH))
        .expect("stat the fixture file")
        .len();
    assert!(
        many_cost.bytes >= on_disk,
        "the frame reported {} bytes for a {on_disk}-byte file, so it is not \
         measuring the read at all",
        many_cost.bytes
    );
    assert!(
        many_cost.bytes <= on_disk * 4,
        "recomputing one {on_disk}-byte file compared {} bytes",
        many_cost.bytes
    );

    // What a reuse costs. One `stat` per file visited, and no read: this is the
    // trade the whole design rests on, so it is asserted rather than assumed.
    assert_eq!(
        many_cost.probes,
        (FILES + 1) as u64,
        "visiting {FILES} files took {} stat calls; expected one each plus one \
         to re-fingerprint the file that changed",
        many_cost.probes
    );
    assert_eq!(
        many_cost.evicted, 0,
        "editing a file evicted {} cached diffs",
        many_cost.evicted
    );
}

/// Untracked files in the rename fixture: enough that weighing each one as a
/// rename candidate would be most of a walk.
const UNTRACKED: usize = 2_000;

/// With nothing deleted no untracked file is read as a rename candidate, so
/// tracking costs at most three walks without it.
///
/// Of `gix`: a walk that sorts and one that streams cost about the same.
#[test]
fn rename_tracking_costs_nothing_when_nothing_was_deleted() {
    let scratch = Scratch::new("budget-renames-untracked");
    scratch.write("tracked.txt", "a\n");
    scratch.commit_all("initial");
    for i in 0..UNTRACKED {
        scratch.write(&format!("out/d{}/f{i}.txt", i % 20), "line\n");
    }
    let worktree = scratch.worktree();

    let walk = |track_renames: bool| {
        let options = ChangeOptions {
            track_renames,
            ..ChangeOptions::default()
        };
        worktree
            .changes_with(options)
            .expect("enumerate")
            .map(|c| c.expect("change"))
            .collect::<Vec<_>>()
    };
    // A deletion that was restored no longer counts.
    scratch.remove("tracked.txt");
    assert!(walk(true).iter().any(|c| c.kind == ChangeKind::Removed));
    scratch.git(&["checkout", "--", "tracked.txt"]);

    let tracked = walk(true);
    assert_eq!(
        tracked.len(),
        UNTRACKED,
        "the fixture is not what this gate measures"
    );
    assert!(tracked.iter().all(|c| c.kind == ChangeKind::Added));

    // Interleaved, so a machine that slows down slows both sides.
    let (mut on, mut off) = (Duration::MAX, Duration::MAX);
    for _ in 0..15 {
        on = on.min(time(|| drop(walk(true))));
        off = off.min(time(|| drop(walk(false))));
    }
    eprintln!(
        "rename tracking with nothing deleted: {on:?} tracking, {off:?} without, ratio {:.2}",
        on.div_duration_f64(off)
    );
    assert!(
        on <= off * 3,
        "with nothing deleted, the walk took {on:?} tracking renames and {off:?} without, \
         so every untracked file is being weighed as a rename that cannot exist"
    );
}

const TRACKED: usize = 300;

/// Ticks counted in a row once the first has seen the deletion.
const TICKS: usize = 5;

/// Of `gix`: one walk lists the deletion and the untracked files, so pairing
/// them needs no second one.
#[test]
fn deletion_one_walk() {
    let scratch = Scratch::new("budget-renames-deleted");
    for i in 0..TRACKED {
        scratch.write(&format!("src/d{}/f{i}.txt", i % 30), "line\n");
    }
    scratch.commit_all("initial");
    scratch.remove("src/d0/f0.txt");
    let worktree = scratch.worktree();

    let walks = |track_renames: bool| {
        let options = ChangeOptions {
            track_renames,
            ..ChangeOptions::default()
        };
        let before = worktree.status_walks();
        let changes = worktree
            .changes_with(options)
            .expect("enumerate")
            .map(|c| c.expect("change"))
            .collect::<Vec<_>>();
        (changes, worktree.status_walks() - before)
    };
    let (tracked, _) = walks(true);
    assert_eq!(
        tracked.len(),
        1,
        "the fixture is not what this gate measures"
    );
    assert_eq!(tracked[0].kind, ChangeKind::Removed);

    for tick in 1..=TICKS {
        assert_eq!(
            walks(true).1,
            1,
            "tick {tick} with a deletion standing and renames tracked walked the tree other than once"
        );
        assert_eq!(
            walks(false).1,
            1,
            "tick {tick} with renames not tracked walked the tree other than once"
        );
    }
}

/// Of `gix`: reading and diffing one file's blobs costs the same however many
/// other files changed.
#[test]
fn diffing_one_file_costs_the_same_however_much_else_changed() {
    // Comparing one call against the sum of all calls would prove nothing: if `diff`
    // inflated uniformly, the sum would inflate with it and the ratio would hold.
    let few = Scratch::large_diff("budget-scale-few", FEW_FILES, LINES);
    let many = Scratch::large_diff("budget-scale-many", FILES, LINES);

    let few_worktree = few.worktree();
    let many_worktree = many.worktree();
    let few_changes = changes_of(&few_worktree);
    let many_changes = changes_of(&many_worktree);
    assert_eq!(few_changes.len(), FEW_FILES);
    assert_eq!(many_changes.len(), FILES);

    let pick = |changes: &[FileChange]| {
        changes
            .iter()
            .find(|c| c.path == SHARED_PATH)
            .unwrap_or_else(|| panic!("{SHARED_PATH} missing from fixture"))
            .clone()
    };
    let in_few = pick(&few_changes);
    let in_many = pick(&many_changes);

    let few_diff = few_worktree.diff(&in_few).expect("diff");
    let many_diff = many_worktree.diff(&in_many).expect("diff");

    // Exact, and the strongest form of the claim: identical content has to cost
    // identical bytes whether three other files changed or ninety-nine did.
    assert_eq!(
        few_diff.bytes, many_diff.bytes,
        "diffing {SHARED_PATH} compared {} bytes among {FEW_FILES} changes but {} among {FILES}, \
         so the frame path is reading files it was not asked about",
        few_diff.bytes, many_diff.bytes
    );

    // And bounded by the file itself, which catches inflation that happens to
    // be uniform across both fixtures.
    let on_disk = std::fs::metadata(many.path_of(SHARED_PATH))
        .expect("stat the fixture file")
        .len();
    assert!(
        many_diff.bytes <= on_disk * 4,
        "diffing a {on_disk}-byte file compared {} bytes",
        many_diff.bytes
    );

    // The same claim in time. Loose, because timing on a shared machine is
    // noisy, but a frame path that walked every change would be 25x here.
    let few_time = best_of(7, || {
        time(|| {
            few_worktree.diff(&in_few).expect("diff");
        })
    });
    let many_time = best_of(7, || {
        time(|| {
            many_worktree.diff(&in_many).expect("diff");
        })
    });
    assert!(
        many_time <= few_time * 4,
        "diffing {SHARED_PATH} took {few_time:?} among {FEW_FILES} changes but {many_time:?} \
         among {FILES}"
    );
}

/// Of `gix`: the status walk hands back its first change within the first-paint
/// budget; opening, that change and its diff fit the startup budget; and one
/// walk and one diff fit the frame budget.
#[test]
fn absolute_budgets_hold_on_a_100k_line_diff() {
    let scratch = Scratch::large_diff("budget-absolute", FILES, LINES);
    let worktree = scratch.worktree();
    let changes = changes_of(&worktree);

    // Guard the fixture itself. If it silently shrank, every gate below would
    // pass while measuring nothing like what the budgets describe.
    let lines: u32 = changes
        .iter()
        .map(|c| {
            let diff = worktree.diff(c).expect("diff");
            diff.added + diff.removed
        })
        .sum();
    assert!(
        lines >= 100_000,
        "fixture is only {lines} changed lines, so it does not exercise the I4 budget"
    );

    if !absolute_gates_apply("cargo test --release -p vigia-core --test budgets") {
        return;
    }

    // I4: the first change has to be available long before the walk finishes.
    let first_change = best_of(5, || {
        time(|| {
            let mut stream = worktree.changes().expect("enumerate");
            stream.next().expect("a change").expect("change");
        })
    });
    assert!(
        first_change <= budget(I4_FIRST_PAINT),
        "I4: first change took {first_change:?}, over the {:?} budget",
        budget(I4_FIRST_PAINT)
    );

    // I7: open the repository, find the first change, and diff it. Process
    // spawn and dynamic loading are outside a test's reach, so this gates the
    // part the code controls; the harness reports the number including them.
    let root = scratch.path_of(".");
    let first_paint = best_of(5, || {
        time(|| {
            let worktree = Worktree::discover(&root).expect("discover");
            let change = worktree
                .changes()
                .expect("enumerate")
                .next()
                .expect("a change")
                .expect("change");
            worktree.diff(&change).expect("diff");
        })
    });
    assert!(
        first_paint <= budget(I7_STARTUP),
        "I7: open plus first paint took {first_paint:?}, over the {:?} budget",
        budget(I7_STARTUP)
    );

    // I9 over the primitives: one enumeration plus the file that changed.
    let frame = || {
        time_cpu(|| {
            let change = worktree
                .changes()
                .expect("enumerate")
                .next()
                .expect("a change")
                .expect("change");
            worktree.diff(&change).expect("diff");
        })
    };
    for _ in 0..WARMUP_FRAMES {
        frame();
    }
    let mut frames = Samples::new(SAMPLED_FRAMES);
    for _ in 0..SAMPLED_FRAMES {
        frames.push(frame().0);
    }
    holds_p99(
        "I9: an enumeration plus the file that changed",
        budget(I9_FRAME),
        &frames,
        String::new,
        frame,
    );
}

#[test]
fn a_real_frame_holds_the_frame_budget() {
    // I9 through the type a monitor drives, which the gate above does not touch:
    // it times the primitives, and a frame path with no memory of the previous
    // frame is not a frame shape that exists once I2a is in.
    real_frame("i9-frame", FILES);
}

/// Changed files in the wide frame: enough that a dearer `stat` per file shows
/// in the frame budget, few enough that a busy host's noise does not.
const WIDE_FILES: usize = 150;

#[test]
fn wide_frame_budget() {
    real_frame("i9-wide", WIDE_FILES);
}

/// I9 over a frame of `files` changed files, one of them edited each frame.
///
/// Of `gix`: a status walk over `files` changed files, and the diff of the one
/// edited, fit in the frame budget.
fn real_frame(name: &str, files: usize) {
    if !absolute_gates_apply("cargo test --release -p vigia-core --test budgets") {
        return;
    }
    let scratch = Scratch::large_diff(name, files, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    assert_eq!(frame.files().len(), files, "fixture is not {files} files");

    let mut edits = 0usize;
    // A cell rather than a `String`, because `holds_p99` re-measures on a breach,
    // so this closure is still live where the marker is read below. See the same
    // note in the shell's `budgets.rs`.
    let marker = RefCell::new(String::new());
    let mut next_frame = |frame: &mut vigia_core::Frame| {
        *marker.borrow_mut() = format!("fn edited_{edits}() {{ }}");
        scratch.edit_line(SHARED_PATH, 0, &marker.borrow());
        edits += 1;
        time_cpu(|| fetch_all(frame))
    };

    for _ in 0..WARMUP_FRAMES {
        next_frame(&mut frame);
    }

    let before = frame.stats();
    let mut frames = Samples::new(SAMPLED_FRAMES);
    for _ in 0..SAMPLED_FRAMES {
        frames.push(next_frame(&mut frame).0);
    }
    let cost = delta(before, frame.stats());

    // Non-vacuity, and it deliberately does not count recomputes.
    let last = marker.borrow().clone();
    let shared = frame
        .files()
        .iter()
        .position(|change| change.path == SHARED_PATH)
        .expect("the edited file is still a change");
    let (_, diff) = frame.diff(shared).expect("diff");
    assert!(
        diff.hunks.iter().any(|hunk| {
            hunk.lines
                .iter()
                .any(|line| line.kind == LineKind::Added && line.text == last)
        }),
        "the frame's diff for {SHARED_PATH} does not contain {last:?}, so the \
         edits stopped reaching it"
    );
    assert!(
        cost.computed <= (SAMPLED_FRAMES * 2) as u64,
        "{} recomputes over {SAMPLED_FRAMES} frames, so a frame is recomputing \
         files nobody edited",
        cost.computed
    );

    holds_p99(
        &format!("I9: a real frame over {files} files"),
        budget(I9_FRAME),
        &frames,
        || {
            format!(
                "({} recomputed, {} reused, {} read)",
                cost.computed, cost.reused, cost.bytes
            )
        },
        || next_frame(&mut frame),
    );
}

/// Lines between one change and the next in the I2b fixtures.
const HUNK_SPACING: usize = 20;

/// Hunks one screenful of the sparse fixture shows.
const WINDOW_HUNKS: usize = 3;

/// The two file sizes I2b's claim is measured across.
const SMALL_FILE: usize = 500;
const LARGE_FILE: usize = 5_000;

/// Bytes of one hunk's lines, which is what highlighting that hunk has to cost.
fn hunk_bytes(frame: &mut Frame, path: &str, ordinal: usize) -> u64 {
    let index = frame
        .files()
        .iter()
        .position(|change| change.path == path)
        .unwrap_or_else(|| panic!("{path} is not a changed file"));
    let (_, diff) = frame.diff(index).expect("diff");
    diff.hunks[ordinal]
        .lines
        .iter()
        .map(|line| line.text.len() as u64)
        .sum()
}

/// What re-highlighting cost after one line changed, and what it should have.
struct Rehighlight {
    /// What the first window cost, with nothing to reuse.
    first: HighlightStats,
    cost: HighlightStats,
    /// Bytes of the single hunk the edit landed in.
    hunk: u64,
    /// Lines the window drew, so an empty window cannot pass a gate.
    drawn: usize,
}

/// Settle, draw a window, edit one line inside its middle hunk, and draw again.
fn cost_of_rehighlighting_a_one_line_edit(scratch: &Scratch) -> Rehighlight {
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    let mut highlighter = Highlighter::eager();
    let drawn = highlight_window(&mut frame, &mut highlighter, SHARED_PATH, 0, WINDOW_HUNKS).rows;
    assert_eq!(
        highlighter.stats().parsed,
        WINDOW_HUNKS as u64,
        "the first window parsed {} hunks rather than {WINDOW_HUNKS}, so the \
         measurement below starts from the wrong state",
        highlighter.stats().parsed
    );

    let first = highlighter.stats();
    scratch.edit_line(SHARED_PATH, HUNK_SPACING * 2, EDITED_LINE);

    let before = highlighter.stats();
    frame.advance().expect("advance");
    highlight_window(&mut frame, &mut highlighter, SHARED_PATH, 0, WINDOW_HUNKS);

    Rehighlight {
        first,
        cost: highlight_delta(before, highlighter.stats()),
        hunk: hunk_bytes(&mut frame, SHARED_PATH, 1),
        drawn,
    }
}

/// Of `gix`: nothing. Every count here is the highlighter's.
#[test]
fn only_the_hunk_that_changed_is_reparsed() {
    // I2b, and the counts are exact rather than ratios, so this gate is
    // hardware-independent and takes no slack.
    let scratch = Scratch::sparse_edits("i2b-hunks", 1, SMALL_FILE, HUNK_SPACING);
    let after = cost_of_rehighlighting_a_one_line_edit(&scratch);

    assert!(
        after.drawn > 0,
        "the window drew no lines, so nothing was highlighted either way"
    );
    assert_eq!(
        after.cost.parsed, 1,
        "one line changed in one hunk, and the window re-parsed {} hunks",
        after.cost.parsed
    );
    assert_eq!(
        after.cost.reused,
        (WINDOW_HUNKS - 1) as u64,
        "the window reused {} of the {} hunks it drew, so the hunks nobody \
         touched were thrown away",
        after.cost.reused,
        WINDOW_HUNKS - 1
    );

    // The strongest form: not merely "one hunk" but *that* hunk's bytes and no
    // others'. A re-parse that quietly took the whole window would still report
    // one hunk parsed.
    assert_eq!(
        after.cost.bytes, after.hunk,
        "re-highlighting read {} bytes for a hunk of {}",
        after.cost.bytes, after.hunk
    );
    assert!(
        after.hunk > 0,
        "the hunk the edit landed in is empty, so the equality above is two \
         zeroes agreeing"
    );
}

/// Of `gix`: nothing. Every count here is the highlighter's.
#[test]
fn reparsing_after_an_edit_costs_the_same_however_large_the_file() {
    // I2b's budget: re-parse follows the edit, not the file.
    let small = Scratch::sparse_edits("i2b-small", 1, SMALL_FILE, HUNK_SPACING);
    let large = Scratch::sparse_edits("i2b-large", 1, LARGE_FILE, HUNK_SPACING);

    let in_small = cost_of_rehighlighting_a_one_line_edit(&small);
    let in_large = cost_of_rehighlighting_a_one_line_edit(&large);

    // Guard the fixtures first, or the equalities below are two zeroes agreeing.
    assert!(in_small.cost.bytes > 0 && in_small.cost.lines > 0);
    assert_eq!(
        in_small.hunk, in_large.hunk,
        "the edited hunk is {} bytes in the {SMALL_FILE}-line file and {} in \
         the {LARGE_FILE}-line one, so the two fixtures do not overlap and \
         nothing below compares like with like",
        in_small.hunk, in_large.hunk
    );

    assert_eq!(
        in_small.cost.bytes, in_large.cost.bytes,
        "one line changed cost {} bytes of re-parsing in a {SMALL_FILE}-line \
         file and {} in a {LARGE_FILE}-line one, so the cost follows the file \
         rather than the edit",
        in_small.cost.bytes, in_large.cost.bytes
    );
    assert_eq!(
        in_small.cost.lines, in_large.cost.lines,
        "{} lines re-parsed in the small file against {} in the large one",
        in_small.cost.lines, in_large.cost.lines
    );
    assert_eq!(in_small.cost.parsed, in_large.cost.parsed);

    // And the same claim about the cold window, which is the half the re-highlight cost
    // cannot make.
    assert_eq!(
        in_small.drawn, in_large.drawn,
        "the first window drew {} lines in the {SMALL_FILE}-line file and {} in \
         the {LARGE_FILE}-line one",
        in_small.drawn, in_large.drawn
    );
    assert_eq!(
        in_small.first.bytes, in_large.first.bytes,
        "a cold window parsed {} bytes in the {SMALL_FILE}-line file and {} in \
         the {LARGE_FILE}-line one, so highlighting reaches past what it draws",
        in_small.first.bytes, in_large.first.bytes
    );
    assert_eq!(
        in_small.first.lines, in_large.first.lines,
        "a cold window parsed {} lines against {}",
        in_small.first.lines, in_large.first.lines
    );
}

/// Of `gix`: nothing. Every count here is the highlighter's.
#[test]
fn a_redraw_inside_the_settle_margin_reparses_nothing() {
    // The gate that decides how a hunk is identified, and the reason the cache
    // is keyed on content rather than on a counter the frame path bumps.
    let scratch = Scratch::sparse_edits("i2b-margin", 1, SMALL_FILE, HUNK_SPACING);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    let mut highlighter = Highlighter::eager();
    highlight_window(&mut frame, &mut highlighter, SHARED_PATH, 0, WINDOW_HUNKS);

    // Land an edit, and stay inside its margin for the rest of the test.
    scratch.edit_line(SHARED_PATH, HUNK_SPACING * 2, EDITED_LINE);
    frame.advance().expect("advance");
    highlight_window(&mut frame, &mut highlighter, SHARED_PATH, 0, WINDOW_HUNKS);

    let frame_before = frame.stats();
    let highlight_before = highlighter.stats();
    frame.advance().expect("advance");
    highlight_window(&mut frame, &mut highlighter, SHARED_PATH, 0, WINDOW_HUNKS);
    let frame_cost = delta(frame_before, frame.stats());
    let cost = highlight_delta(highlight_before, highlighter.stats());

    // Non-vacuity, and it is the whole point: the frame really did recompute
    // the diff, which is the condition a counter-keyed cache would trip over.
    assert!(
        frame_cost.computed > 0,
        "the frame reused its diff, so this test never reached the settle \
         margin it exists for"
    );
    assert_eq!(
        cost.parsed, 0,
        "{} hunks were re-parsed for a diff that was recomputed but identical",
        cost.parsed
    );
    assert_eq!(cost.lines, 0, "{} lines were re-parsed", cost.lines);
    assert_eq!(cost.bytes, 0, "{} bytes were re-parsed", cost.bytes);
    assert_eq!(
        cost.reused, WINDOW_HUNKS as u64,
        "the window drew {WINDOW_HUNKS} hunks and reused {}",
        cost.reused
    );
}

/// Of `gix`: nothing. Every count here is the highlighter's.
#[test]
fn the_highlight_cache_is_bounded_by_the_viewport() {
    // I3's shape, held against the one structure this change adds.
    const STEPS: usize = 30;

    let scratch = Scratch::sparse_edits("i2b-bounded", 1, LARGE_FILE, HUNK_SPACING);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    let mut highlighter = Highlighter::eager();
    for first in 0..STEPS {
        highlight_window(
            &mut frame,
            &mut highlighter,
            SHARED_PATH,
            first,
            WINDOW_HUNKS,
        );
        // The window, plus the hunks a reader may scroll back to.
        assert!(
            highlighter.tracked() <= WINDOW_HUNKS + RETAINED_HUNKS,
            "after scrolling to hunk {first} the cache holds {} hunks for a \
             window of {WINDOW_HUNKS} and a retired queue of {RETAINED_HUNKS}, \
             so it grows with what has been read rather than with what is on \
             screen",
            highlighter.tracked()
        );
    }

    // Non-vacuity: a cache that never stored anything would satisfy the bound, and one
    // that never *retired* anything would satisfy it for the wrong reason.
    assert_eq!(highlighter.tracked(), WINDOW_HUNKS + RETAINED_HUNKS);

    // Each step retires the one hunk that left the window, and the queue holds
    // the last `RETAINED_HUNKS` of them. Everything before that is gone.
    assert_eq!(
        highlighter.stats().evicted,
        (STEPS - 1 - RETAINED_HUNKS) as u64,
        "scrolling {STEPS} hunks evicted {}, so hunks are being kept after they \
         leave the screen and the retired queue is not turning over",
        highlighter.stats().evicted
    );
}

/// Of `gix`: nothing. Every count here is the highlighter's.
#[test]
fn a_hunk_scrolled_back_to_is_not_re_parsed() {
    // The invariant `RETAINED_HUNKS` exists for, and the one the viewport bound
    // above cannot express: it says the cache does not grow, and a cache of size
    // zero satisfies that perfectly.
    let scratch = Scratch::sparse_edits("i2b-scrollback", 1, LARGE_FILE, HUNK_SPACING);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    let mut highlighter = Highlighter::eager();

    // Read forward over twice the window, so the hunks left behind are genuinely
    // off screen rather than still half drawn.
    for first in 0..=WINDOW_HUNKS {
        highlight_window(
            &mut frame,
            &mut highlighter,
            SHARED_PATH,
            first,
            WINDOW_HUNKS,
        );
    }

    // The premise, checked before the return rather than inferred from it: the three
    // hunks really did leave the screen.
    assert_eq!(
        highlighter.tracked(),
        WINDOW_HUNKS * 2,
        "the cache holds {} hunks after reading {} windows of {WINDOW_HUNKS}, \
         so the hunks about to be scrolled back to are not sitting in the \
         retired queue and this proves nothing",
        highlighter.tracked(),
        WINDOW_HUNKS + 1
    );

    // Then back to where the reader started, which is the motion a wheel flick
    // and its reversal produce.
    let before = highlighter.stats();
    let drawn = highlight_window(&mut frame, &mut highlighter, SHARED_PATH, 0, WINDOW_HUNKS).rows;
    let cost = highlight_delta(before, highlighter.stats());

    assert!(drawn > 0, "the window back at the top drew nothing");
    assert_eq!(
        cost.parsed, 0,
        "scrolling back over {WINDOW_HUNKS} hunks already read re-parsed {} of \
         them, so the retired queue is not being consulted",
        cost.parsed
    );
    assert_eq!(
        cost.lines, 0,
        "scrolling back re-parsed {} lines, so a hunk came out of the queue and \
         was rebuilt rather than reused",
        cost.lines
    );
    assert_eq!(
        cost.reused, WINDOW_HUNKS as u64,
        "the window back at the top reused {} of {WINDOW_HUNKS} hunks",
        cost.reused
    );
}

/// Print the whole frame-time distribution instead of asserting on it.
///
/// Ignored by default because it is a diagnostic rather than a gate. It exists
/// because the I9 gate above was once wrong in two ways at once, sampling too
/// few frames to have a p99 and sampling them cold, and a single failing number
/// could not distinguish that from a real regression. Run it before believing
/// the gate is what is broken:
///
/// ```text
/// cargo test --release --test budgets -- --ignored --nocapture distribution
/// ```
#[test]
#[ignore = "diagnostic, not a gate"]
fn frame_time_distribution() {
    let scratch = Scratch::large_diff("budget-distribution", FILES, LINES);
    let worktree = scratch.worktree();

    let mut warm = Samples::new(SAMPLED_FRAMES);
    let mut over_budget = 0usize;
    for i in 0..(WARMUP_FRAMES + SAMPLED_FRAMES) {
        let elapsed = time(|| {
            let change = worktree
                .changes()
                .expect("enumerate")
                .next()
                .expect("a change")
                .expect("change");
            worktree.diff(&change).expect("diff");
        });
        if i >= WARMUP_FRAMES {
            warm.push(elapsed);
            if elapsed > I9_FRAME {
                over_budget += 1;
            }
        }
    }

    for quantile in [0.50, 0.90, 0.99, 0.999] {
        println!(
            "p{:<6} {:?}",
            quantile * 100.0,
            warm.percentile(quantile).expect("samples")
        );
    }
    println!("max     {:?}", warm.max().expect("samples"));
    println!("over {I9_FRAME:?}: {over_budget}/{SAMPLED_FRAMES} warm frames");
}

/// Of `gix`: nothing. Every count here is the highlighter's.
#[test]
fn a_hunk_edited_while_off_screen_is_re_parsed_when_it_comes_back() {
    // The other half of `a_hunk_scrolled_back_to_is_not_re_parsed`, and the one
    // that decides whether retention is *correct* rather than merely fast.
    let scratch = Scratch::sparse_edits("i2b-scrollback-edit", 1, LARGE_FILE, HUNK_SPACING);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    let mut highlighter = Highlighter::eager();

    // Read the top of the file, then move past it so it is retired rather than
    // live. Off screen and still held is precisely the state under test.
    highlight_window(&mut frame, &mut highlighter, SHARED_PATH, 0, WINDOW_HUNKS);
    for first in 1..=WINDOW_HUNKS {
        highlight_window(
            &mut frame,
            &mut highlighter,
            SHARED_PATH,
            first,
            WINDOW_HUNKS,
        );
    }
    assert_eq!(
        highlighter.tracked(),
        WINDOW_HUNKS * 2,
        "hunk 0 is not being held off screen, so this measures a cache that was \
         never asked to give back something stale"
    );

    // The agent writes to the part the reader has scrolled away from.
    scratch.edit_line(SHARED_PATH, HUNK_SPACING, EDITED_LINE);
    frame.advance().expect("advance");

    // And the reader scrolls back into it.
    let before = highlighter.stats();
    highlight_window(&mut frame, &mut highlighter, SHARED_PATH, 0, WINDOW_HUNKS);
    let cost = highlight_delta(before, highlighter.stats());

    assert_eq!(
        cost.parsed, 1,
        "coming back to a window whose first hunk was rewritten while it was \
         retired re-parsed {} hunks: 0 means a stale parse was handed back, and \
         more than 1 means the hunks that did not change were thrown away with \
         it",
        cost.parsed
    );
    assert_eq!(
        cost.reused,
        (WINDOW_HUNKS - 1) as u64,
        "the untouched hunks in the window were re-parsed rather than recovered",
    );
    assert!(
        cost.lines > 0,
        "the changed hunk was reported as parsed and cost no lines, so nothing \
         was actually re-read"
    );
}

/// A distribution of `slow` samples among `n`, the rest at 1ms.
fn spiked(n: usize, slow: usize) -> Samples {
    let mut samples = Samples::new(n);
    for at in 0..n {
        samples.push(if at < n - slow {
            Duration::from_millis(1)
        } else {
            Duration::from_millis(500)
        });
    }
    samples
}

/// Every sample slow on the wall clock, and `cpu` of CPU time each.
fn every_sample(wall: u64, cpu: u64) -> impl FnMut() -> (Duration, Duration) {
    move || (Duration::from_millis(wall), Duration::from_millis(cpu))
}

#[test]
fn a_breached_p99_is_re_measured_before_it_is_believed() {
    holds_p99(
        "a probe that stalled once",
        Duration::from_millis(10),
        &spiked(10, 1),
        String::new,
        every_sample(1, 1),
    );
}

#[test]
fn a_wall_clock_breach_the_cpu_clock_acquits_is_reported_and_not_failed() {
    // The attribution, and it is why the CPU clock was worth two test-only
    // dependencies.
    holds_p99(
        "a probe on a runner that took the CPU away",
        Duration::from_millis(10),
        &spiked(10, 10),
        String::new,
        every_sample(500, 1),
    );
}

#[test]
#[should_panic(expected = "work done")]
fn a_p99_that_breaches_twice_on_work_done_still_fails() {
    holds_p99(
        "a probe that is simply slow",
        Duration::from_millis(10),
        &spiked(10, 10),
        String::new,
        every_sample(500, 500),
    );
}

#[test]
#[should_panic(expected = "no CPU clock")]
fn a_breach_with_no_cpu_clock_is_treated_as_ours() {
    // The fallback, asserted rather than assumed: where there is no thread clock an
    // overshoot cannot be attributed, and an unattributable breach is ours. Failing
    // closed is the only safe direction for a gate.
    holds_p99_rounds(
        "a probe on a platform with no clock",
        Duration::from_millis(10),
        &spiked(10, 10),
        String::new,
        || (spiked(10, 10), None),
    );
}

/// Windows' cycle clock reads busy spins as at least nine tenths, and at most
/// twice, the time `GetThreadTimes` charged the same spins, once a second has
/// been charged. A rate calibrated
/// too high reads low against the thread's own clock; a spin preempted by the
/// rest of the suite does not.
#[cfg(windows)]
#[test]
fn cycle_clock_direction() {
    assert!(
        support::cycle_rate().is_some(),
        "the cycle rate was not measured"
    );
    // `GetThreadTimes` charges whole ticks, so the judgement waits for a second
    // of them: two ticks of error are then 3% of it.
    const JUDGED: Duration = Duration::from_secs(1);
    let (mut wall, mut cpu, mut charged) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
    for _ in 0..6 {
        let before = support::thread_times().expect("GetThreadTimes failed");
        let (one_wall, one_cpu) = time_cpu(|| support::spin_for(Duration::from_secs(1)));
        charged += support::thread_times().expect("GetThreadTimes failed") - before;
        wall += one_wall;
        cpu += one_cpu;
        if charged >= JUDGED {
            break;
        }
    }
    eprintln!("cycle clock: wall {wall:?}, cycles {cpu:?}, GetThreadTimes {charged:?}");
    assert!(
        charged >= JUDGED,
        "busy spins of {wall:?} were charged only {charged:?}, too little to judge"
    );
    let ratio = cpu.as_secs_f64() / charged.as_secs_f64();
    assert!(
        (0.9..=2.0).contains(&ratio),
        "busy spins charged {charged:?} read as {cpu:?} of cycles, outside nine tenths to twice"
    );
}

#[test]
fn the_cpu_clock_tells_waiting_from_working() {
    // Non-vacuity for the two gates above, and the only thing here that touches the
    // platform.
    //
    // The busy half is asked several times and needs one round to hold, because
    // the claim is that this clock *can* tell the two apart rather than that a
    // loaded machine always lets it: the whole suite's binaries run beside this
    // one, and a thread descheduled through its own measurement reports somebody
    // else's load as its own. A clock that cannot do it once in five is broken,
    // which is what this exists to catch. The sleeping half needs no rounds,
    // since load can only push CPU time down and its bound is an upper one.
    // `GetThreadTimes` counts in scheduler ticks, the coarsest thread clock
    // here. Eight of them keep one lost tick to an eighth of the window.
    let quantum = COARSE_TICK;
    let busy = quantum * 8;
    let mut best = Duration::ZERO;
    let mut wall = Duration::ZERO;
    for _ in 0..5 {
        let (round_wall, cpu) = time_cpu(|| {
            let deadline = std::time::Instant::now() + busy;
            let mut sum = 0u64;
            while std::time::Instant::now() < deadline {
                for at in 0..10_000u64 {
                    sum = sum.wrapping_add(std::hint::black_box(at).wrapping_mul(2_654_435_761));
                }
            }
            std::hint::black_box(sum);
        });
        if cpu > best {
            (best, wall) = (cpu, round_wall);
        }
        if best >= busy / 2 {
            break;
        }
    }
    assert!(
        best >= busy / 2,
        "the CPU clock's best of five reported {best:?} for {wall:?} of work that \
         never waited for anything, so a real overshoot would read as somebody \
         else's load"
    );

    let (slept_wall, slept_cpu) = time_cpu(|| std::thread::sleep(Duration::from_millis(60)));
    assert!(
        slept_wall >= Duration::from_millis(50),
        "a sixty millisecond sleep measured {slept_wall:?} of wall clock"
    );
    assert!(
        slept_cpu < Duration::from_millis(20),
        "a sixty millisecond sleep measured {slept_cpu:?} of CPU time, so this clock \
         cannot tell waiting from working and the whole attribution is unsound"
    );
}

/// `n` samples of `ms` each, with no spike at all.
fn flat(n: usize, ms: u64) -> Samples {
    let mut samples = Samples::new(n);
    for _ in 0..n {
        samples.push(Duration::from_millis(ms));
    }
    samples
}

#[test]
#[should_panic(expected = "work done")]
fn a_long_round_slightly_over_budget_on_work_is_not_excused_by_accumulated_noise() {
    // The gate this instrument was missing, and the defect it now catches was live.
    holds_p99_rounds(
        "a long round that is simply slow",
        Duration::from_millis(10),
        &flat(250, 12),
        String::new,
        || {
            let mut cpu = Samples::new(250);
            for _ in 0..250 {
                cpu.push(Duration::from_micros(11_900));
            }
            (flat(250, 12), Some(cpu))
        },
    );
}

#[test]
fn a_long_round_that_is_genuinely_stalled_is_still_excused() {
    // The other side of the same fixture, and the reason the fix is a unit correction
    // rather than a shape rule.
    holds_p99_rounds(
        "a long round on a runner that took the CPU away",
        Duration::from_millis(10),
        &flat(250, 500),
        String::new,
        || {
            let mut cpu = Samples::new(250);
            for _ in 0..250 {
                cpu.push(Duration::from_millis(1));
            }
            (flat(250, 500), Some(cpu))
        },
    );
}

#[test]
fn the_excess_a_round_spends_over_budget_counts_only_the_samples_that_exceeded_it() {
    // `Samples::excess_over` is what makes the two sides of that comparison the
    // same kind of number, so its own arithmetic is asserted rather than inferred
    // from the gates that consume it.
    let budget = Duration::from_millis(10);

    assert_eq!(
        flat(100, 5).excess_over(budget),
        Duration::ZERO,
        "a round entirely inside budget spent nothing over it"
    );
    assert_eq!(
        flat(100, 10).excess_over(budget),
        Duration::ZERO,
        "a sample exactly at budget has not exceeded it"
    );
    assert_eq!(
        flat(100, 12).excess_over(budget),
        Duration::from_millis(200),
        "a hundred samples 2ms over is 200ms over"
    );

    // The single-spike case, which is what the totals form was protecting and
    // which this must not break: one slow sample contributes its own excess and
    // the ninety-nine fast ones contribute nothing.
    assert_eq!(
        spiked(100, 1).excess_over(budget),
        Duration::from_millis(490),
        "one 500ms sample against a 10ms budget is 490ms, and the rest are under"
    );
}

/// A round of `fast` then `slow` samples, each `(count, wall, cpu)` in
/// microseconds.
fn round_of(fast: (usize, u64, u64), slow: (usize, u64, u64)) -> (Samples, Option<Samples>) {
    let n = fast.0 + slow.0;
    let (mut wall, mut cpu) = (Samples::new(n), Samples::new(n));
    for (count, w, c) in [fast, slow] {
        for _ in 0..count {
            wall.push(Duration::from_micros(w));
            cpu.push(Duration::from_micros(c));
        }
    }
    (wall, Some(cpu))
}

/// [`holds_p99_ticked`] over the same round twice, against a clock of `tick`.
fn judge_round(tick: Duration, budget_ms: u64, fast: (usize, u64, u64), slow: (usize, u64, u64)) {
    let (first, _) = round_of(fast, slow);
    holds_p99_ticked(
        "a fixture round",
        Duration::from_millis(budget_ms),
        &first,
        String::new,
        || round_of(fast, slow),
        tick,
    );
}

/// A clock that reads each frame exactly.
const FINE: Duration = Duration::from_micros(1);

/// 247 fast frames bank 24.7ms of off-CPU noise, which would pay for the 24ms
/// three frames of work spend over budget.
const SHORT_TAIL: ((usize, u64, u64), (usize, u64, u64)) =
    ((247, 5_000, 4_900), (3, 18_000, 18_000));

#[test]
#[should_panic(expected = "work done")]
fn short_tail_fine() {
    judge_round(FINE, 10, SHORT_TAIL.0, SHORT_TAIL.1);
}

#[test]
#[should_panic(expected = "cannot attribute")]
fn short_tail_coarse() {
    judge_round(COARSE_TICK, 10, SHORT_TAIL.0, SHORT_TAIL.1);
}

#[test]
#[should_panic(expected = "cannot attribute")]
fn coarse_clock_fails() {
    // Three 20ms frames of work, each read as one tick: 13.1ms of deficit
    // against 12ms over, so the clock's rounding would acquit the work.
    let tick = COARSE_TICK.as_micros() as u64;
    judge_round(COARSE_TICK, 16, (97, 15_000, 15_000), (3, 20_000, tick));
}

#[test]
fn short_stall_fine() {
    // Three 50ms frames descheduled with 3ms of work each: a fine clock sees
    // the stall frame by frame and acquits it.
    judge_round(FINE, 16, (247, 5_000, 4_900), (3, 50_000, 3_000));
}

#[test]
fn coarse_round_acquits() {
    // How a coarse clock rounds a stall: the breaching frames each read a whole
    // tick and the frames between them read none. Only the round sum sees that
    // 225 frames spent their time off-CPU.
    let tick = COARSE_TICK.as_micros() as u64;
    judge_round(COARSE_TICK, 16, (225, 4_000, 0), (25, 20_000, tick + 5_000));
}

#[test]
fn floor_edge() {
    // At the floor a coarse clock decides, and a round spent off-CPU is acquitted.
    let floor = (COARSE_TICK * FLOOR_TICKS).as_micros() as u64;
    judge_round(COARSE_TICK, 10, (0, 0, 0), (1, floor, 1_000));
    let under =
        std::panic::catch_unwind(|| judge_round(COARSE_TICK, 10, (0, 0, 0), (1, floor - 1, 1_000)));
    assert!(
        under.is_err(),
        "a breach one microsecond under the floor was attributed"
    );
}

#[test]
fn breach_over_pairs() {
    let (wall, cpu) = round_of((2, 5_000, 5_000), (2, 30_000, 10_000));
    let cpu = cpu.expect("a clock");
    assert_eq!(
        wall.breach_over(&cpu, Duration::from_millis(10)),
        (Duration::from_millis(60), Duration::from_millis(40)),
        "two breaching frames of 30ms wall and 10ms CPU are 60ms, 40ms of it off-CPU"
    );
}

/// Frames sampled for the LFS compare gate, each on a fresh worktree.
const LFS_FRAMES: usize = 40;

/// A repository holding one 16 MiB file under `filter=lfs` whose stored blob
/// is a pointer and whose object is fetched, rewritten after the index so the
/// walk reads it again. With `content` the worktree holds the object's bytes,
/// which the walk compares with the object; without, it holds the pointer,
/// which needs no compare.
fn lfs_compare_repo(name: &str, content: bool) -> Scratch {
    let scratch = Scratch::new(name);
    let object: Vec<u8> = (0..16 * 1024 * 1024)
        .map(|i: u32| (i % 251) as u8)
        .collect();
    scratch.write(
        ".gitattributes",
        "*.bin filter=lfs diff=lfs merge=lfs -text\n",
    );
    let (oid, pointer) = support::lfs_pointer(&object, 0x5a);
    scratch.write("big.bin", &pointer);
    scratch.commit_all("initial");
    scratch.git(&["config", "filter.lfs.process", "no-such-filter-process"]);
    scratch.write(
        &format!(".git/lfs/objects/{}/{}/{oid}", &oid[0..2], &oid[2..4]),
        &object,
    );
    std::thread::sleep(std::time::Duration::from_millis(20));
    if content {
        scratch.write("big.bin", &object);
    } else {
        scratch.write("big.bin", pointer.as_bytes());
    }
    scratch
}

/// The I9 fixture beside a committed `src/gone.rs` and [`BESIDE_DELETION`] untracked files, with
/// `src/gone.rs` removed from the worktree when `deleted`.
fn deletion_repo(name: &str, deleted: bool) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write("src/gone.rs", support::generated(LINES, "gone"));
    scratch.fill_large_diff(FILES, LINES);
    for at in 0..BESIDE_DELETION {
        scratch.write(
            &format!("new/untracked_{at}.rs"),
            support::generated(LINES, &format!("new{at}")),
        );
    }
    if deleted {
        scratch.remove("src/gone.rs");
    }
    scratch
}

/// I9 over a steady frame while a deletion stands, so every tick weighs the
/// untracked files as rename candidates, interleaved with the same frame where
/// nothing was deleted.
///
/// Of `gix`: a walk over the untracked files fits in the frame budget.
#[test]
fn deletion_frame() {
    let deleted = deletion_repo("budget-deletion", true);
    let deleted_tree = deleted.worktree();
    let mut deleted_frame = deleted_tree.frame();
    settle(&mut deleted_frame);
    assert!(
        deleted_frame
            .files()
            .iter()
            .any(|change| change.path == "src/gone.rs" && change.kind == ChangeKind::Removed),
        "src/gone.rs is not listed as removed, so no deletion stands"
    );

    let mut edits = 0usize;
    let mut next_frame = |scratch: &Scratch, frame: &mut Frame| {
        scratch.edit_line(SHARED_PATH, 0, &format!("fn edited_{edits}() {{ }}"));
        edits += 1;
        time_cpu(|| materialise(frame))
    };

    // Before the debug return, so the pull request suite counts the walks.
    let walks = deleted_tree.status_walks();
    for _ in 0..TICKS {
        next_frame(&deleted, &mut deleted_frame);
    }
    assert_eq!(
        deleted_tree.status_walks() - walks,
        TICKS as u64,
        "a frame with a deletion standing did not take exactly one walk"
    );

    if !absolute_gates_apply("cargo test --release -p vigia-core --test budgets") {
        return;
    }
    let kept = deletion_repo("budget-deletion-kept", false);
    let kept_tree = kept.worktree();
    let mut kept_frame = kept_tree.frame();
    settle(&mut kept_frame);
    assert!(
        !kept_frame
            .files()
            .iter()
            .any(|change| change.path == "src/gone.rs"),
        "the arm with nothing deleted lists src/gone.rs"
    );
    for _ in 0..WARMUP_FRAMES {
        next_frame(&deleted, &mut deleted_frame);
        next_frame(&kept, &mut kept_frame);
    }
    let (mut with, mut without) = (Samples::new(SAMPLED_FRAMES), Samples::new(SAMPLED_FRAMES));
    for _ in 0..SAMPLED_FRAMES {
        with.push(next_frame(&deleted, &mut deleted_frame).0);
        without.push(next_frame(&kept, &mut kept_frame).0);
    }
    let at = |samples: &Samples, q| samples.percentile(q).expect("samples");
    eprintln!(
        "deletion frame: p50 {:?} p99 {:?}, with nothing deleted p50 {:?} p99 {:?}",
        at(&with, 0.5),
        at(&with, 0.99),
        at(&without, 0.5),
        at(&without, 0.99)
    );
    holds_p99(
        &format!(
            "I9: a frame over {FILES} edited files while a deletion stands beside {BESIDE_DELETION} untracked files"
        ),
        budget(I9_FRAME),
        &with,
        String::new,
        || next_frame(&deleted, &mut deleted_frame),
    );
}

/// I9 over a cold frame that compares one 16 MiB LFS file with its object,
/// interleaved with the same frame where nothing has to be compared.
///
/// Of `gix`: a cold status walk with the comparison fits the frame budget. The
/// comparison itself hashes the file against the LFS store without `gix`.
#[test]
fn lfs_compare_frame() {
    let compared = lfs_compare_repo("budget-lfs-compare", true);
    let plain = lfs_compare_repo("budget-lfs-plain", false);
    let cold = |scratch: &Scratch, compares: u64| {
        let worktree = Worktree::discover(scratch.path_of(".")).expect("discover");
        let mut frame = worktree.frame();
        let took = time_cpu(|| frame.advance().expect("advance"));
        assert!(
            frame.files().is_empty(),
            "a 16 MiB LFS file equal to its object was listed"
        );
        assert_eq!(
            worktree.lfs_compares(),
            compares,
            "the frame did not compare as the fixture intends"
        );
        took
    };
    // Every sample is checked, so the gate measures the compare it names.
    cold(&compared, 1);
    cold(&plain, 0);
    if !absolute_gates_apply("cargo test --release -p vigia-core --test budgets") {
        return;
    }
    let (mut with, mut without) = (Samples::new(LFS_FRAMES), Samples::new(LFS_FRAMES));
    for _ in 0..LFS_FRAMES {
        with.push(cold(&compared, 1).0);
        without.push(cold(&plain, 0).0);
    }
    let at = |samples: &Samples, q| samples.percentile(q).expect("samples");
    eprintln!(
        "lfs compare: cold frame p50 {:?} p99 {:?}, without a compare p50 {:?} p99 {:?}",
        at(&with, 0.5),
        at(&with, 0.99),
        at(&without, 0.5),
        at(&without, 0.99)
    );
    holds_p99(
        "I9: a cold frame comparing a 16 MiB LFS file with its object",
        budget(I9_FRAME),
        &with,
        String::new,
        || cold(&compared, 1),
    );
}

/// A repository whose `a.bin` of 119 KiB is moved and edited, unstaged, so a
/// cold frame reads its header, the new side's first bytes and both sides
/// whole, and scores the pair: 255 KiB of the frame's 256. Without `moved`,
/// the same addition beside the file left in place.
fn rename_repo(name: &str, moved: bool) -> Scratch {
    let old = support::noise(1, 119 * 1024);
    let new = support::tail_changed(&old, 0.1);
    let scratch = Scratch::new(name);
    scratch.write("a.bin", &old);
    scratch.commit_all("initial");
    if moved {
        std::fs::remove_file(scratch.path_of("a.bin")).expect("remove");
    }
    scratch.write("b.bin", &new);
    scratch
}

/// I9 over a cold frame that scores a binary rename with the frame's whole
/// budget, interleaved with the same frame where nothing is scored.
///
/// Of `gix`: reading each side's header and blob fits in the frame budget.
#[test]
fn rename_frame_score() {
    let moved = rename_repo("budget-rename", true);
    let plain = rename_repo("budget-rename-plain", false);
    let cold = |scratch: &Scratch, scored: bool| {
        let worktree = Worktree::discover(scratch.path_of(".")).expect("discover");
        let mut frame = worktree.frame();
        let took = time_cpu(|| frame.advance().expect("advance"));
        assert_eq!(
            frame.stats().pairs_scored,
            u64::from(scored),
            "the frame did not score as the fixture intends"
        );
        took
    };
    cold(&moved, true);
    cold(&plain, false);
    if !absolute_gates_apply("cargo test --release -p vigia-core --test budgets") {
        return;
    }
    let (mut with, mut without) = (Samples::new(LFS_FRAMES), Samples::new(LFS_FRAMES));
    for _ in 0..LFS_FRAMES {
        with.push(cold(&moved, true).0);
        without.push(cold(&plain, false).0);
    }
    let at = |samples: &Samples, q| samples.percentile(q).expect("samples");
    eprintln!(
        "rename score: cold frame p50 {:?} p99 {:?}, without one p50 {:?} p99 {:?}",
        at(&with, 0.5),
        at(&with, 0.99),
        at(&without, 0.5),
        at(&without, 0.99)
    );
    holds_p99(
        "I9: a cold frame scoring a binary rename of 256 KiB",
        budget(I9_FRAME),
        &with,
        String::new,
        || cold(&moved, true),
    );
}

/// A repository whose forty small binaries are each moved and edited,
/// unstaged: every removal weighed against every addition, 1,600 pairs, and
/// all their sides inside one frame's budget. Without `moved`, the same
/// additions beside the files left in place.
fn many_small_repo(name: &str, moved: bool) -> Scratch {
    let scratch = Scratch::new(name);
    let olds: Vec<Vec<u8>> = (0..40).map(|n| support::noise(100 + n, 2_000)).collect();
    for (n, old) in olds.iter().enumerate() {
        scratch.write(&format!("old/{n:02}.bin"), old);
    }
    scratch.commit_all("initial");
    for (n, old) in olds.iter().enumerate() {
        if moved {
            std::fs::remove_file(scratch.path_of(&format!("old/{n:02}.bin"))).expect("remove");
        }
        scratch.write(&format!("new/{n:02}.bin"), support::tail_changed(old, 0.1));
    }
    scratch
}

/// I9 over each frame a burst of 1,600 small pairs brings, from a cold
/// worktree until no side is left to weigh, timed by its slowest frame and
/// interleaved with the same burst where nothing is weighed.
///
/// Of `gix`: reading each side's header and blob fits in the frame budget.
#[test]
fn rename_frame_many_small() {
    let moved = many_small_repo("budget-rename-many", true);
    let plain = many_small_repo("budget-rename-many-plain", false);
    let cold = |scratch: &Scratch, scored: bool| {
        let worktree = Worktree::discover(scratch.path_of(".")).expect("discover");
        let mut frame = worktree.frame();
        let mut slowest = (Duration::ZERO, Duration::ZERO);
        for frames in 1.. {
            let before = frame.stats();
            let took = time_cpu(|| frame.advance().expect("advance"));
            if took.0 > slowest.0 {
                slowest = took;
            }
            let one = support::delta(before, frame.stats());
            assert!(
                one.pairs_scored <= 256,
                "a frame scored {} pairs",
                one.pairs_scored
            );
            assert!(
                one.side_reads <= 32,
                "a frame read {} sides",
                one.side_reads
            );
            assert!(
                frame.unscored_pairs().len() <= 256,
                "a frame listed {} pairs",
                frame.unscored_pairs().len()
            );
            if frame.settles_in(std::time::SystemTime::now()).is_none() {
                break;
            }
            assert!(frames < 20, "the burst still wakes after {frames} frames");
        }
        assert_eq!(
            frame.stats().paired_bytes > 0,
            scored,
            "the burst did not score as the fixture intends"
        );
        slowest
    };
    cold(&moved, true);
    cold(&plain, false);
    if !absolute_gates_apply("cargo test --release -p vigia-core --test budgets") {
        return;
    }
    let (mut with, mut without) = (Samples::new(LFS_FRAMES), Samples::new(LFS_FRAMES));
    for _ in 0..LFS_FRAMES {
        with.push(cold(&moved, true).0);
        without.push(cold(&plain, false).0);
    }
    let at = |samples: &Samples, q| samples.percentile(q).expect("samples");
    eprintln!(
        "rename many small: slowest frame p50 {:?} p99 {:?}, without p50 {:?} p99 {:?}",
        at(&with, 0.5),
        at(&with, 0.99),
        at(&without, 0.5),
        at(&without, 0.99)
    );
    holds_p99(
        "I9: each frame of a burst weighing 1,600 small binary renames",
        budget(I9_FRAME),
        &with,
        String::new,
        || cold(&moved, true),
    );
}

/// A hundred-file refactor, the old files removed only when `moved`.
fn refactor_repo(name: &str, moved: bool) -> Scratch {
    let (files, written) = support::refactor_files(100);
    let scratch = Scratch::new(name);
    for (path, bytes) in &files {
        scratch.write(path, bytes);
    }
    scratch.commit_all("initial");
    for (path, _) in &files {
        if moved {
            std::fs::remove_file(scratch.path_of(path)).expect("remove");
        }
    }
    for (path, bytes) in &written {
        scratch.write(path, bytes);
    }
    scratch
}

/// I9 over each frame of a hundred-file move until every pair is scored, by
/// its slowest frame, against the same files where nothing moved.
///
/// Of `gix`: reading each side's header and blob fits in the frame budget.
#[test]
#[ignore = "scheduled budget"]
fn rename_frame_refactor() {
    let moved = refactor_repo("budget-rename-refactor", true);
    let plain = refactor_repo("budget-rename-refactor-plain", false);
    let cold = |scratch: &Scratch| {
        let worktree = Worktree::discover(scratch.path_of(".")).expect("discover");
        let mut frame = worktree.frame();
        let mut slowest = (Duration::ZERO, Duration::ZERO);
        let mut scorer = vigia_core::Scorer::default();
        for frames in 1.. {
            let took = time_cpu(|| frame.advance().expect("advance"));
            if took.0 > slowest.0 {
                slowest = took;
            }
            let listed = frame.unscored_pairs();
            if listed.is_empty() && frame.settles_in(std::time::SystemTime::now()).is_none() {
                break;
            }
            for candidate in listed {
                frame.learn_pair(candidate.key, scorer.score(&candidate));
            }
            assert!(frames < 80, "the move still wakes after {frames} frames");
        }
        slowest
    };
    cold(&moved);
    cold(&plain);
    if !absolute_gates_apply("cargo test --release -p vigia-core --test budgets") {
        return;
    }
    let (mut with, mut without) = (Samples::new(LFS_FRAMES), Samples::new(LFS_FRAMES));
    for _ in 0..LFS_FRAMES {
        with.push(cold(&moved).0);
        without.push(cold(&plain).0);
    }
    let at = |samples: &Samples, q| samples.percentile(q).expect("samples");
    eprintln!(
        "rename refactor: slowest frame p50 {:?} p99 {:?}, without p50 {:?} p99 {:?}",
        at(&with, 0.5),
        at(&with, 0.99),
        at(&without, 0.5),
        at(&without, 0.99)
    );
    holds_p99(
        "I9: each frame of a hundred similar files moved",
        budget(I9_FRAME),
        &with,
        String::new,
        || cold(&moved),
    );
}

/// Code lines in the fenced block.
const FENCE_LINES: usize = 24;
/// Frames sampled for the fence gate.
const FENCE_FRAMES: usize = 60;

/// A Markdown file with one fenced Rust block, `edit` written into its middle
/// line. A pattern that closes on a backreference is searched at every
/// position inside the block.
fn fenced(edit: usize) -> String {
    let mut text = String::from("# Notes\n\nSome prose before the block.\n\n```rust\n");
    for i in 0..FENCE_LINES {
        if i == FENCE_LINES / 2 {
            text.push_str(&format!("    let edited = {edit};\n"));
        } else {
            text.push_str(&format!(
                "    let value_{i} = compute(&input, {i}).map(|x| x | 1).unwrap_or_default();\n"
            ));
        }
    }
    text.push_str("```\n\nSome prose after it.\n");
    text
}

/// Of `gix`: nothing. It times the highlighter.
#[test]
fn fenced_markdown_budget() {
    // I9 for the parse a fenced block costs, beside the same bytes in a file no
    // grammar claims, so the gap is the grammar's and not the fixture's.
    let scratch = Scratch::new("i9-fence");
    for path in ["notes.md", "notes.txt"] {
        scratch.write(path, "");
    }
    scratch.commit_all("empty");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let mut highlighter = Highlighter::eager();
    let mut edits = 0usize;
    let mut redraw = |frame: &mut Frame, highlighter: &mut Highlighter, path: &str| {
        edits += 1;
        scratch.write(path, fenced(edits));
        frame.advance().expect("advance");
        let before = highlighter.stats();
        let (drawn, wall, cpu) =
            timed_cpu(|| highlight_window(frame, highlighter, path, 0, 1).rows);
        let parsed = highlight_delta(before, highlighter.stats()).parsed;
        assert!(drawn > FENCE_LINES, "the block's lines were not drawn");
        assert_eq!(parsed, 1, "the edited hunk was not parsed again");
        (wall, cpu)
    };
    redraw(&mut frame, &mut highlighter, "notes.md");
    redraw(&mut frame, &mut highlighter, "notes.txt");

    if !absolute_gates_apply("cargo test --release -p vigia-core --test budgets") {
        return;
    }
    let (mut fence, mut control) = (Samples::new(FENCE_FRAMES), Samples::new(FENCE_FRAMES));
    for _ in 0..FENCE_FRAMES {
        fence.push(redraw(&mut frame, &mut highlighter, "notes.md").0);
        control.push(redraw(&mut frame, &mut highlighter, "notes.txt").0);
    }
    let at = |samples: &Samples| samples.percentile(0.99).expect("samples");
    eprintln!(
        "fenced markdown: p99 {:?}, the same bytes without a grammar {:?}",
        at(&fence),
        at(&control)
    );
    let median = |samples: &Samples| samples.percentile(0.5).expect("samples");
    assert!(
        median(&control) < median(&fence),
        "the control costs as much as the block, so the gate is not timing the grammar"
    );
    holds_p99(
        &format!("I9: re-highlighting a {FENCE_LINES}-line fenced block"),
        budget(I9_FRAME),
        &fence,
        String::new,
        || redraw(&mut frame, &mut highlighter, "notes.md"),
    );
}

/// Code lines in the block [`fence_edit_budget`] edits, and the rows of it a
/// pane shows, which are its last.
const LONG_FENCE: usize = 200;
const FENCE_ROWS: usize = 40;

/// Each line of a long fence rewritten in turn, with the pane at its end. Every
/// frame keeps the colours, and parses at most the lines a paint may.
///
/// Of `gix`: nothing. It times the highlighter.
#[test]
fn fence_edit_budget() {
    const PATH: &str = "notes.md";
    // What each line says, so an edit changes its own line and no other.
    let mut said = [0; LONG_FENCE];
    let text = |said: &[usize]| {
        let mut text = String::from("# Notes\n\nSome prose before the block.\n\n```rust\n");
        for (i, round) in said.iter().enumerate() {
            text.push_str(&format!(
                "    let value_{i} = compute(&input, {round:06}).map(|x| x | 1);\n"
            ));
        }
        text.push_str("```\n\nSome prose after it.\n");
        text
    };
    let first_row = text(&said).lines().count() - 3 - FENCE_ROWS;
    let screen = |frame: &mut Frame, highlighter: &mut Highlighter| {
        let (_, diff) = frame.diff(0).expect("diff");
        timed_cpu(|| {
            let mut pass = highlighter.pass();
            (first_row..first_row + FENCE_ROWS)
                .map(|row| pass.spans(PATH, 0, &diff.hunks[0], row, None).to_vec())
                .collect::<Vec<_>>()
        })
    };

    let scratch = Scratch::new("i9-long-fence");
    scratch.write(PATH, "");
    scratch.commit_all("empty");
    scratch.write(PATH, text(&said));
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let (right, ..) = screen(&mut frame, &mut Highlighter::eager());
    let keywords = right.iter().flatten();
    assert!(
        keywords.filter(|span| span.class == Class::Type).count() >= FENCE_ROWS,
        "the rows are not the fence's, or have no colours to keep: {:?}",
        right[0]
    );

    let mut highlighter = Highlighter::new();
    highlighter
        .warm_ahead(scratch.root().to_path_buf(), vec![PATH.to_owned()], None)
        .join()
        .expect("the warmer");
    // Everything the last frame left to the thread, landed.
    let settle = |frame: &mut Frame, highlighter: &mut Highlighter| {
        loop {
            let (tx, landed) = std::sync::mpsc::channel();
            highlighter.parse_ahead(Box::new(move || tx.send(()).expect("the test waits")));
            if landed.recv().is_err() {
                return;
            }
            screen(frame, highlighter);
        }
    };
    screen(&mut frame, &mut highlighter);
    settle(&mut frame, &mut highlighter);

    let mut edit = |line: usize| {
        said[line] += 1;
        scratch.write(PATH, text(&said));
        frame.advance().expect("advance");
        let before = highlighter.stats();
        let (rows, wall, cpu) = screen(&mut frame, &mut highlighter);
        let cost = highlight_delta(before, highlighter.stats());
        assert_eq!(cost.parsed, 1, "line {line}: the edit was not seen");
        assert_eq!(rows, right, "line {line}: a row lost its colours");
        assert!(
            cost.lines <= (CHECKPOINT_STRIDE + FENCE_ROWS) as u64,
            "line {line}: the paint parsed {} lines",
            cost.lines
        );
        settle(&mut frame, &mut highlighter);
        let (rows, ..) = screen(&mut frame, &mut highlighter);
        assert_eq!(rows, right, "line {line}: the parse landed other colours");
        (wall, cpu)
    };
    for line in (1..LONG_FENCE).step_by(33) {
        edit(line);
    }

    if !absolute_gates_apply("cargo test --release -p vigia-core --test budgets") {
        return;
    }
    let mut first = Samples::new(LONG_FENCE);
    for line in 0..LONG_FENCE {
        first.push(edit(line).0);
    }
    let mut line = 0;
    holds_p99(
        &format!("I9: an edit of any line of a {LONG_FENCE}-line fence"),
        budget(I9_FRAME),
        &first,
        String::new,
        || {
            line += 1;
            edit(line % LONG_FENCE)
        },
    );
}

/// Removals and additions with nothing in common, as many as git's rename
/// limit allows on each side.
const UNPAIRED: usize = 1_000;
/// Frames timed in each state of the budget.
const LIMIT_FRAMES: usize = 40;
/// Frames timed on each side of the ratchet.
const UNPAIRED_FRAMES: usize = 15;

/// A frame after `UNPAIRED` removals and additions of nothing in common, as
/// text or as binary.
fn unpaired_frame(scratch: &Scratch, binary: bool) {
    let body = |seed: usize| -> Vec<u8> {
        let text: String = (0..40)
            .map(|line| format!("{seed:05} {line:02} {}\n", "x".repeat(seed % 7 + line % 5)))
            .collect();
        let mut bytes = text.into_bytes();
        if binary {
            bytes.push(0);
        }
        bytes
    };
    for i in 0..UNPAIRED {
        scratch.write(&format!("old/{i:04}.dat"), body(i));
    }
    scratch.commit_all("initial");
    for i in 0..UNPAIRED {
        scratch.remove(&format!("old/{i:04}.dat"));
        scratch.write(&format!("new/{i:04}.dat"), body(UNPAIRED + i * 13));
    }
}

/// I9 over a frame at git's rename limit where nothing pairs, before the worker
/// has answered and then with as many scores as the record holds, which is the
/// frame an agent's move leaves for as long as the files stand.
///
/// Of `gix`: a status walk of two thousand changed files fits in the frame
/// budget.
#[test]
fn unpaired_text_budget() {
    let scratch = Scratch::new("budget-unpaired-limit");
    unpaired_frame(&scratch, false);
    // A file written inside the settle margin is hashed on every walk, whatever
    // its pairs cost.
    std::thread::sleep(support::SETTLE_WAIT);
    let _timed = support::exclusively_timed();
    for full in [false, true] {
        let tree = scratch.worktree();
        let mut frame = tree.frame();
        frame.hand_sides(true);
        frame.advance().expect("advance");
        let rest = frame.take_rest().expect("a rest");
        frame.learn_sides(rest.size_sides());
        frame.advance().expect("advance");
        let rest = frame.take_rest().expect("a rest");
        // The scores are not what is timed, so none is read for.
        let listed = frame.unscored_pairs();
        assert_eq!(
            frame.stats().pairs_scored as usize + listed.len() + rest.len(),
            frame.pairs_kept(),
            "the fixture does not fill the record"
        );
        if full {
            for candidate in listed {
                frame.learn_pair(candidate.key, 0);
            }
            for at in 0..rest.len() {
                let candidate = rest
                    .candidate(at)
                    .expect("a pair short of the rest's length");
                frame.learn_pair(candidate.key, 0);
            }
            frame.advance().expect("advance");
            assert!(
                frame.unscored_pairs().is_empty(),
                "a full record still lists pairs"
            );
        }
        assert_eq!(frame.files().len(), 2 * UNPAIRED, "something paired");
        if !absolute_gates_apply("cargo test --release -p vigia-core --test budgets") {
            continue;
        }
        let mut next = || {
            let took = time_cpu(|| frame.advance().expect("advance"));
            // Dropped untimed, as the pane's rename thread drops it.
            drop(frame.take_rest());
            took
        };
        let mut samples = Samples::new(LIMIT_FRAMES);
        for _ in 0..LIMIT_FRAMES {
            samples.push(next().0);
        }
        holds_p99(
            &format!(
                "I9: a frame over {UNPAIRED} removals and additions that do not pair, {}",
                if full {
                    "the record full"
                } else {
                    "no answer yet"
                }
            ),
            budget(I9_FRAME),
            &samples,
            String::new,
            next,
        );
    }
}

/// A ratchet beside [`unpaired_text_budget`]: weighing unpaired text costs no
/// more than weighing the same number of binary files.
///
/// Of `gix`: nothing. Both sides read the same blobs; the ratchet is on this
/// crate's weighing.
#[test]
fn unpaired_text_ratchet() {
    let (text, binary) = (
        Scratch::new("budget-unpaired-text"),
        Scratch::new("budget-unpaired-binary"),
    );
    unpaired_frame(&text, false);
    unpaired_frame(&binary, true);
    let (text_tree, binary_tree) = (text.worktree(), binary.worktree());
    let (mut text_frame, mut binary_frame) = (text_tree.frame(), binary_tree.frame());
    text_frame.advance().expect("advance");
    binary_frame.advance().expect("advance");
    assert_eq!(
        text_frame.files().len(),
        2 * UNPAIRED,
        "the text fixture paired something"
    );
    assert_eq!(
        binary_frame.files().len(),
        2 * UNPAIRED,
        "the binary fixture paired something"
    );

    if !absolute_gates_apply("cargo test --release -p vigia-core --test budgets") {
        return;
    }
    // Interleaved, so a machine that slows down slows both.
    let (mut on_text, mut on_binary) =
        (Samples::new(UNPAIRED_FRAMES), Samples::new(UNPAIRED_FRAMES));
    for _ in 0..UNPAIRED_FRAMES {
        on_text.push(time(|| text_frame.advance().expect("advance")));
        on_binary.push(time(|| binary_frame.advance().expect("advance")));
    }
    let median = |samples: &Samples| samples.percentile(0.5).expect("samples");
    eprintln!(
        "unpaired at {UNPAIRED} x {UNPAIRED}: text p50 {:?}, binary p50 {:?}",
        median(&on_text),
        median(&on_binary)
    );
    assert!(
        median(&on_text).as_secs_f64() <= median(&on_binary).as_secs_f64() * 1.25,
        "a frame over unpaired text took {:?} at p50 where binary took {:?}",
        median(&on_text),
        median(&on_binary)
    );
}

/// What the pane's fingerprint costs against `std`'s `stat`, per file, on the
/// same files in the same run. Printed, not gated: the frame budget above is the
/// gate.
#[cfg(windows)]
#[test]
fn fingerprint_cost() {
    const STAT_FILES: usize = 1_000;
    const ROUNDS: usize = 20;
    if !absolute_gates_apply("cargo test --release -p vigia-core --test budgets") {
        return;
    }
    let scratch = Scratch::large_diff("fingerprint-cost", STAT_FILES, 1);
    let paths: Vec<_> = (0..STAT_FILES)
        .map(|i| scratch.path_of(&format!("src/mod_{i}.rs")))
        .collect();
    assert!(
        paths.iter().all(|path| vigia_core::fingerprints(path)),
        "a fixture file did not fingerprint"
    );
    let (mut ours, mut std) = (Samples::new(ROUNDS), Samples::new(ROUNDS));
    for _ in 0..ROUNDS {
        std.push(time(|| {
            for path in &paths {
                std::hint::black_box(std::fs::symlink_metadata(path).ok());
            }
        }));
        ours.push(time(|| {
            for path in &paths {
                std::hint::black_box(vigia_core::fingerprints(path));
            }
        }));
    }
    let per_file = |runs: &Samples| {
        runs.percentile(0.5)
            .expect("rounds were timed")
            .as_secs_f64()
            * 1e6
            / STAT_FILES as f64
    };
    let (ours, std) = (per_file(&ours), per_file(&std));
    eprintln!(
        "fingerprint: {ours:.2} us per file p50, std's stat {std:.2} us, {:.2} times",
        ours / std
    );
}

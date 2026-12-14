//! The frame path, behaviourally: I2a.

mod support;

use std::time::{Duration, SystemTime};

use support::{
    Scratch, arm_settle, committed_link, delta, generated, index_of, materialise, settle,
    settle_spans,
};
use vigia_core::{ChangeKind, FileDiff, Frame, Worktree};

/// Small enough to reason about every count, more than one so "all" and "the
/// one that changed" are different numbers.
const FILES: usize = 4;
const LINES: usize = 40;

const FIRST: &str = "src/mod_0.rs";
const SECOND: &str = "src/mod_1.rs";

/// Every diff the frame currently reports, in file order.
fn diffs(frame: &mut Frame) -> Vec<FileDiff> {
    frame.advance().expect("advance");
    (0..frame.files().len())
        .map(|i| frame.diff(i).expect("diff").1.clone())
        .collect()
}

/// The same diffs, computed from scratch with no reuse anywhere.
fn fresh(worktree: &Worktree) -> Vec<FileDiff> {
    worktree
        .changes()
        .expect("enumerate")
        .map(|change| worktree.diff(&change.expect("change")).expect("diff"))
        .collect()
}

/// Assert two sets of diffs are identical, reporting the first disagreement
/// compactly.
fn assert_same(reused: &[FileDiff], fresh: &[FileDiff], what: &str) {
    assert_eq!(
        reused.len(),
        fresh.len(),
        "{what}: the frame reported {} files, a fresh diff {}",
        reused.len(),
        fresh.len()
    );
    for (from_frame, from_scratch) in reused.iter().zip(fresh) {
        assert_eq!(
            from_frame.path, from_scratch.path,
            "{what}: the frame reported files in a different order"
        );
        assert!(
            from_frame == from_scratch,
            "{what}: {} disagrees with a freshly computed diff\n  \
             frame: +{} -{}, {} bytes, {} hunks\n  \
             fresh: +{} -{}, {} bytes, {} hunks\n  {}",
            from_frame.path,
            from_frame.added,
            from_frame.removed,
            from_frame.bytes,
            from_frame.hunks.len(),
            from_scratch.added,
            from_scratch.removed,
            from_scratch.bytes,
            from_scratch.hunks.len(),
            first_difference(from_frame, from_scratch),
        );
    }
}

/// Where two diffs of one file first disagree, in one line.
fn first_difference(left: &FileDiff, right: &FileDiff) -> String {
    for (field, a, b) in [
        ("binary", u32::from(left.binary), u32::from(right.binary)),
        ("added", left.added, right.added),
        ("removed", left.removed, right.removed),
        ("lines", left.lines, right.lines),
    ] {
        if a != b {
            return format!("{field}: frame {a}, fresh {b}");
        }
    }
    if left.bytes != right.bytes {
        return format!("bytes: frame {}, fresh {}", left.bytes, right.bytes);
    }
    if left.first_line != right.first_line {
        return format!(
            "first_line: frame {:?}, fresh {:?}",
            left.first_line, right.first_line
        );
    }

    let lines = |diff: &FileDiff| -> Vec<String> {
        diff.hunks
            .iter()
            .flat_map(|hunk| {
                hunk.lines
                    .iter()
                    .map(|line| format!("{:?} {}", line.kind, line.text))
            })
            .collect()
    };
    let (left, right) = (lines(left), lines(right));
    for (i, (a, b)) in left.iter().zip(&right).enumerate() {
        if a != b {
            return format!("first differing line {i}: frame {a:?}, fresh {b:?}");
        }
    }
    format!(
        "no line differs, but the frame has {} lines and a fresh diff {}",
        left.len(),
        right.len()
    )
}

#[test]
fn a_frame_starts_empty_and_advance_fills_it() {
    let scratch = Scratch::large_diff("frame-empty", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();

    // The first frame is the same shape as every later one rather than a
    // special case, which is why this starts empty instead of walking on
    // construction.
    assert!(frame.files().is_empty(), "a new frame reports files");
    assert_eq!(frame.tracked(), 0, "a new frame holds diffs");

    frame.advance().expect("advance");
    assert_eq!(frame.files().len(), FILES);
    assert_eq!(
        frame.tracked(),
        0,
        "advance diffed something; it must only re-read the file list"
    );
}

#[test]
fn what_a_frame_hands_back_after_an_edit_is_what_a_fresh_diff_computes() {
    // The load-bearing test in this file. Reuse is only correct if it is
    // invisible, so the whole frame is compared against a frame path that has
    // no memory at all.
    let scratch = Scratch::large_diff("frame-fresh", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    let before = diffs(&mut frame);
    scratch.edit_line(FIRST, 7, "fn edited() { let value = 999999; }");

    let after = diffs(&mut frame);
    assert_same(&after, &fresh(&worktree), "after a one-line edit");

    // Non-vacuity. If the edit had changed nothing about the diff, the equality
    // above would hold against a cache that ignores the working tree entirely.
    assert!(
        before != after,
        "editing a line changed no diff, so the comparison above proves nothing"
    );
}

#[test]
fn a_same_length_edit_is_noticed() {
    // Half of what makes an in-place edit hard to see: the file's size does not
    // move, so only the modification time separates the two versions.
    let scratch = Scratch::large_diff("frame-same-length", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    let before = diffs(&mut frame);
    let len_before = std::fs::metadata(scratch.path_of(FIRST))
        .expect("stat")
        .len();

    scratch.scribble_line(FIRST, 3, '@');

    let len_after = std::fs::metadata(scratch.path_of(FIRST))
        .expect("stat")
        .len();
    assert_eq!(
        len_before, len_after,
        "the edit changed the file's length, so it does not test what it claims"
    );

    let after = diffs(&mut frame);
    assert!(
        before != after,
        "a same-length edit was reused as if nothing had changed"
    );
    assert_same(&after, &fresh(&worktree), "after a same-length edit");
}

/// Runs `edit` on `rela`, then puts its modification time back, as `cp -p`,
/// `rsync -t` and `touch -r` do.
fn mtime_restored(scratch: &Scratch, rela: &str, edit: impl FnOnce()) {
    let path = scratch.path_of(rela);
    let before = std::fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .expect("the mtime");
    edit();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_modified(before))
        .expect("restore the mtime");
}

/// Settles a frame, edits [`FIRST`] with its mtime restored, and returns the
/// diffs from before and after with a fresh computation.
fn restored_edit(name: &str, same_length: bool) -> [Vec<FileDiff>; 3] {
    let scratch = Scratch::large_diff(name, FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    let before = diffs(&mut frame);
    let len = || {
        std::fs::metadata(scratch.path_of(FIRST))
            .expect("stat")
            .len()
    };
    let len_before = len();
    mtime_restored(&scratch, FIRST, || {
        if same_length {
            scratch.scribble_line(FIRST, 3, '@');
        } else {
            scratch.edit_line(FIRST, 3, "a line longer than any the fixture writes");
        }
    });
    assert_eq!(
        len() == len_before,
        same_length,
        "the edit's length is not what this test claims"
    );
    let after = diffs(&mut frame);
    [before, after, fresh(&worktree)]
}

/// A file stamped ahead of the clock is read again on every frame, and each
/// such read is counted.
#[test]
fn ahead_of_clock() {
    let scratch = Scratch::large_diff("frame-ahead", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    scratch.edit_line(SECOND, 3, "an edit stamped now");
    let before = (frame.stats(), frame.ahead());
    diffs(&mut frame);
    let cost = (
        delta(before.0, frame.stats()).computed,
        frame.ahead() - before.1,
    );
    assert_eq!(
        cost,
        (1, 0),
        "a file stamped now counted as ahead of the clock"
    );
    settle(&mut frame);
    let ahead = SystemTime::now() + Duration::from_secs(365 * 24 * 3600);
    scratch.edit_line(FIRST, 3, "a line the fixture never writes");
    std::fs::File::options()
        .write(true)
        .open(scratch.path_of(FIRST))
        .and_then(|file| file.set_modified(ahead))
        .expect("stamp a year ahead");
    for round in 1..=3 {
        let before = (frame.stats(), frame.ahead());
        diffs(&mut frame);
        let cost = (
            delta(before.0, frame.stats()).computed,
            frame.ahead() - before.1,
        );
        assert_eq!(
            cost,
            (1, 1),
            "frame {round}: the file stamped ahead was not read again and counted once"
        );
    }
}

#[test]
fn restored_mtime_same_length() {
    let [before, after, fresh] = restored_edit("frame-restored-same", true);
    assert!(
        before != after,
        "a same-length write with its mtime restored was reused as if nothing changed"
    );
    assert_same(
        &after,
        &fresh,
        "after a same-length write with its mtime restored",
    );
}

#[test]
fn restored_mtime_new_length() {
    let [before, after, fresh] = restored_edit("frame-restored-length", false);
    assert!(
        before != after,
        "a length change with its mtime restored was reused as if nothing changed"
    );
    assert_same(
        &after,
        &fresh,
        "after a length change with its mtime restored",
    );
}

/// Writes `contents` at `a<byte>.rs`, a name that is not UTF-8, or says why it
/// cannot: APFS refuses such names.
#[cfg(unix)]
fn byte_named(scratch: &Scratch, byte: u8, contents: &str) -> Option<std::path::PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let path = scratch
        .path_of(".")
        .join(std::ffi::OsStr::from_bytes(&[b'a', byte, b'.', b'r', b's']));
    match std::fs::write(&path, contents) {
        Ok(()) => Some(path),
        Err(error) => {
            eprintln!("skipped: this filesystem refuses a name that is not UTF-8: {error}");
            None
        }
    }
}

/// The diff's lines, each prefixed `+`, `-` or ` `.
#[cfg(unix)]
fn lines_of(diff: &FileDiff) -> Vec<String> {
    diff.hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .map(|line| {
            let mark = match line.kind {
                vigia_core::LineKind::Added => '+',
                vigia_core::LineKind::Removed => '-',
                _ => ' ',
            };
            format!("{mark}{}", line.text)
        })
        .collect()
}

#[cfg(unix)]
#[test]
fn non_utf8_name() {
    let scratch = Scratch::new("frame-non-utf8");
    let Some(file) = byte_named(&scratch, 0xE9, "one\ntwo\n") else {
        return;
    };
    scratch.commit_all("initial");
    std::fs::write(&file, "one\nthree\n").expect("edit");

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let shown = diffs(&mut frame);
    assert_eq!(shown.len(), 1, "one file changed");
    assert_eq!(
        lines_of(&shown[0]),
        [" one", "-two", "+three"],
        "a file whose name is not UTF-8 is not drawn as its edit"
    );
    settle(&mut frame);
    assert_eq!(frame.tracked(), frame.files().len(), "its diff is not kept");
}

#[cfg(unix)]
#[test]
fn non_utf8_twins() {
    let scratch = Scratch::new("frame-non-utf8-twins");
    let (Some(first), Some(second)) = (
        byte_named(&scratch, 0xFE, "one\ntwo\n"),
        byte_named(&scratch, 0xFF, "one\ntwo\n"),
    ) else {
        return;
    };
    scratch.commit_all("initial");
    std::fs::write(&first, "one\nfirst\n").expect("edit");
    std::fs::write(&second, "one\nsecond\n").expect("edit");

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let mut shown: Vec<Vec<String>> = diffs(&mut frame).iter().map(lines_of).collect();
    shown.sort();
    assert_eq!(
        shown,
        [[" one", "-two", "+first"], [" one", "-two", "+second"],],
        "two names that read alike are not each drawn as their own edit"
    );
    settle(&mut frame);
    assert_eq!(
        frame.tracked(),
        frame.files().len(),
        "they share one cached diff"
    );
}

#[test]
fn an_idle_frame_recomputes_nothing() {
    let scratch = Scratch::large_diff("frame-idle", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    let before = frame.stats();
    materialise(&mut frame);
    let cost = delta(before, frame.stats());

    assert_eq!(
        cost.computed, 0,
        "an idle frame recomputed {} diffs",
        cost.computed
    );
    assert_eq!(cost.bytes, 0, "an idle frame read {} bytes", cost.bytes);
    assert_eq!(
        cost.reused, FILES as u64,
        "an idle frame reused {} of {FILES} diffs, so it did not visit them all",
        cost.reused
    );
}

#[test]
fn a_file_written_moments_ago_is_never_reused() {
    // The *producer* half of the racily-clean rule, and the half nothing else here
    // reaches.
    let scratch = Scratch::large_diff("frame-recent", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    scratch.edit_line(FIRST, 0, "fn edited() { let value = 1; }");

    // Frame one: recomputes the edited file because its content changed.
    let before = frame.stats();
    materialise(&mut frame);
    assert_eq!(
        delta(before, frame.stats()).computed,
        1,
        "the edit itself was not picked up"
    );

    // Frame two, with nothing touched in between. The file is unchanged now, and
    // it must *still* be recomputed, because "unchanged" is not yet provable.
    let before = frame.stats();
    materialise(&mut frame);
    let cost = delta(before, frame.stats());
    assert_eq!(
        cost.computed, 1,
        "a file written moments ago was trusted as unchanged, so a same-length \
         rewrite inside its modification-time granule would be served stale"
    );
    assert_eq!(
        cost.reused,
        (FILES - 1) as u64,
        "the other files stopped being reused, so this is measuring the wrong thing"
    );
}

#[test]
fn touching_a_file_costs_one_redundant_diff() {
    // Documenting the trade rather than complaining about it.
    let scratch = Scratch::large_diff("frame-touch", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    let content = std::fs::read(scratch.path_of(FIRST)).expect("read");
    std::fs::write(scratch.path_of(FIRST), &content).expect("rewrite identical content");

    let before = frame.stats();
    materialise(&mut frame);
    let cost = delta(before, frame.stats());

    assert_eq!(
        cost.computed, 1,
        "rewriting one file's own content recomputed {} diffs",
        cost.computed
    );
    assert_eq!(cost.reused, (FILES - 1) as u64);
}

#[test]
fn a_path_that_stops_changing_is_evicted() {
    // I3 forbids unbounded growth over days, and a monitor watching an agent will see
    // thousands of paths become changed and then clean again as work is staged and
    // committed.
    let scratch = Scratch::large_diff("frame-evict", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    assert_eq!(frame.tracked(), FILES);

    scratch.git(&["checkout", "--", SECOND]);

    let before = frame.stats();
    materialise(&mut frame);
    let cost = delta(before, frame.stats());

    assert_eq!(
        frame.files().len(),
        FILES - 1,
        "the reverted file is still reported as changed"
    );
    assert_eq!(
        frame.tracked(),
        FILES - 1,
        "the frame still holds {} diffs for {} changed files",
        frame.tracked(),
        FILES - 1
    );
    assert_eq!(
        cost.evicted, 1,
        "reverting one file evicted {} diffs",
        cost.evicted
    );
    // And nothing else paid for it: the other files were untouched.
    assert_eq!(
        cost.computed, 0,
        "eviction recomputed {} diffs",
        cost.computed
    );
}

/// Total rows over every changed file, from spans alone.
fn total_height(frame: &mut Frame) -> usize {
    frame.height(|_, span| span.lines as usize).expect("height")
}

#[test]
fn a_carried_span_survives_an_edit_only_until_the_file_settles() {
    let scratch = Scratch::large_diff("frame-span-edit", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();

    // Settle without materialising: every span comes from a read, no file has a diff.
    let primed = settle_spans(&mut frame);
    let before = total_height(&mut frame);
    assert_eq!(
        frame.tracked(),
        0,
        "the frame holds {} diffs, so these spans did not come from reads and \
         this test is not about a carried span at all",
        frame.tracked()
    );

    // The premise this test is named for, and without it the whole thing is vacuous.
    assert_eq!(
        primed, FILES as u64,
        "priming measured {primed} of {FILES} files, so there was no walk here \
         to carry anything across"
    );
    let idle = frame.stats();
    frame.advance().expect("advance");
    let unchanged = total_height(&mut frame);
    let idle = delta(idle, frame.stats());
    assert_eq!(
        idle.measured, 0,
        "an idle tick re-measured {} files, so no span is being carried and the \
         assertions below cannot tell a carry from a re-read",
        idle.measured
    );
    assert_eq!(unchanged, before, "an idle tick changed the diff's height");
    assert_eq!(
        idle.deferred, 0,
        "an idle tick kept {} heights waiting, so an unchanged file is being treated \
         as one still being written",
        idle.deferred
    );
    assert_eq!(
        frame.settles_in(SystemTime::now()),
        None,
        "an idle tick armed a settle deadline with nothing waiting"
    );

    // And it proved them with a `stat` each, which nothing else asserts.
    assert_eq!(
        idle.probes, FILES as u64,
        "an idle tick took {} stat calls to re-prove {FILES} carried spans, \
         so the walk is not counting the syscalls it makes",
        idle.probes
    );

    // Twice as many lines in a file the viewport never reached. Inside the margin
    // the file is still being written, so the old height stands, marked as waiting,
    // and nothing is read.
    scratch.rewrite_all(FILES, LINES * 2, 3);
    let moved = frame.stats();
    frame.advance().expect("advance");
    let inside = total_height(&mut frame);
    let moved = delta(moved, frame.stats());
    assert_eq!(
        inside, before,
        "the height moved inside the margin, so a file still being written was read"
    );
    assert_eq!(
        moved.deferred, FILES as u64,
        "the tick kept {} of {FILES} heights waiting, so the walk is not deferring \
         the files that moved",
        moved.deferred
    );
    assert_eq!(
        moved.measured, 0,
        "the tick read {} files inside the margin, which the margin exists to prevent",
        moved.measured
    );
    let due = frame
        .settles_in(SystemTime::now())
        .expect("a tick that kept heights waiting armed no settle deadline");
    assert!(
        due <= Duration::from_secs(2),
        "the settle deadline is {due:?} away, past the two-second margin the wait \
         is measured against"
    );

    // The oracle: a frame with no memory at all, over the same worktree.
    let mut cold = worktree.frame();
    cold.advance().expect("advance");
    let truth = total_height(&mut cold);
    assert!(
        truth > before,
        "the diff doubled and a memoryless frame still counts {before}, so the \
         fixture proves nothing"
    );

    // Once the files settle, one tick reads each of them once and the height is
    // the truth; the tick after reads nothing.
    let re_read = settle_spans(&mut frame);
    let after = total_height(&mut frame);
    assert_eq!(
        after, truth,
        "the frame reports a {after}-row diff after the files settled where a \
         frame with no memory computes {truth}, so a carried span is being \
         trusted past its file"
    );
    assert_eq!(
        re_read, FILES as u64,
        "the settled tick read {re_read} of {FILES} files, so the wait did not \
         end in one read each"
    );
    let again = frame.stats();
    frame.advance().expect("advance");
    total_height(&mut frame);
    let again = delta(again, frame.stats());
    assert_eq!(
        again.measured, 0,
        "the tick after the settled one read {} files again",
        again.measured
    );
    assert_eq!(
        frame.settles_in(SystemTime::now()),
        None,
        "every file settled and a settle deadline is still armed"
    );
}

#[test]
fn a_height_taken_from_a_diff_waits_for_the_margin_like_a_carried_one() {
    // A height that came from a diff earns no exemption: it is asked with a stat,
    // waits while the file is still being written, and is read once when it
    // settles, exactly as a carried one is.
    const REWRITTEN: usize = FILES;
    let scratch = Scratch::large_diff("frame-inhand", REWRITTEN, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    assert_eq!(
        frame.tracked(),
        REWRITTEN,
        "settle left {} diffs for {REWRITTEN} files, so this fixture is not the \
         diff-in-hand case at all",
        frame.tracked()
    );

    let before_height = total_height(&mut frame);

    // Every print moves and every diff doubles, and no diff is recomputed: the
    // frame is asked for the height and nothing else.
    scratch.rewrite_all(REWRITTEN, LINES * 2, 9);

    let before = frame.stats();
    frame.advance().expect("advance");
    let inside = total_height(&mut frame);
    let first = delta(before, frame.stats());
    assert_eq!(
        inside, before_height,
        "the height moved inside the margin, so a file still being written was read"
    );

    // And again, so a per-tick proof cannot be mistaken for a per-frame one.
    let before = frame.stats();
    frame.advance().expect("advance");
    total_height(&mut frame);
    let second = delta(before, frame.stats());

    for (label, cost) in [("the tick after the rewrite", first), ("the next", second)] {
        assert_eq!(
            cost.probes, REWRITTEN as u64,
            "{label} took {} stat calls over {REWRITTEN} files the frame holds diffs \
             for, so a diff in hand is either trusted by presence or asked twice",
            cost.probes
        );
        assert_eq!(
            cost.measured, 0,
            "{label} read {} files that were still being written",
            cost.measured
        );
        assert_eq!(
            cost.deferred, REWRITTEN as u64,
            "{label} kept {} of {REWRITTEN} heights waiting",
            cost.deferred
        );
    }

    // The oracle: a frame with no memory at all, over the same worktree.
    let mut cold = worktree.frame();
    cold.advance().expect("advance");
    let truth = total_height(&mut cold);
    assert!(
        truth > before_height,
        "the diff doubled and a memoryless frame still counts {before_height}"
    );

    // And once they settle, each is read exactly once and the height is the truth.
    let re_read = settle_spans(&mut frame);
    assert_eq!(
        re_read, REWRITTEN as u64,
        "the settled tick read {re_read} of {REWRITTEN} files"
    );
    let after = total_height(&mut frame);
    assert_eq!(
        after, truth,
        "the files settled and the frame still counts {after} where a frame with \
         no memory computes {truth}, so a diff in hand is trusted past its file"
    );

    // And the tick after that reads nothing: the read replaced what the diff in
    // hand said, and nothing is left to disagree with it.
    let again = frame.stats();
    frame.advance().expect("advance");
    total_height(&mut frame);
    let again = delta(again, frame.stats());
    assert_eq!(
        again.measured, 0,
        "the tick after the settled one read {} files again, so the height just taken is not what the next tick asks first",
        again.measured
    );
}

#[test]
fn a_file_the_tick_diffed_is_not_asked_again_by_the_height_walk() {
    // The height goes with the diff it was taken from, proved by the same read, so
    // the walk that follows spends its stats on the other files only.
    let scratch = Scratch::large_diff("frame-diffed-once", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    scratch.edit_line("src/mod_0.rs", 3, "// edited");
    frame.advance().expect("advance");
    let index = index_of(&frame, "src/mod_0.rs");
    let before = frame.stats();
    frame.diff(index).expect("diff");
    let diffed = delta(before, frame.stats());
    assert_eq!(diffed.computed, 1, "the edited file was not recomputed");

    let before = frame.stats();
    total_height(&mut frame);
    let walked = delta(before, frame.stats());
    assert_eq!(
        walked.probes,
        (FILES - 1) as u64,
        "the height walk took {} stat calls after the tick diffed one of {FILES} \
         files, so the file just read is being asked again",
        walked.probes
    );
}

#[test]
fn a_staged_files_height_is_kept_across_ticks_with_no_stat() {
    // A staged change is two blobs and no file on disk, so nothing can go stale
    // between ticks and the walk keeps its height without asking the filesystem.
    let scratch = Scratch::new("frame-staged-height");
    scratch.write(
        "src/staged.rs",
        "one
",
    );
    scratch.commit_all("base");
    scratch.write(
        "src/staged.rs",
        "one
two
three
",
    );
    scratch.git(&["add", "-A"]);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.show_staged(true);
    frame.advance().expect("advance");
    let first = total_height(&mut frame);
    assert!(first > 0, "the staged change has no height to count");

    let before = frame.stats();
    frame.advance().expect("advance");
    let again = total_height(&mut frame);
    let cost = delta(before, frame.stats());
    assert_eq!(again, first, "a tick changed a staged file's height");
    assert_eq!(
        cost.measured, 0,
        "a tick read a staged file again: {}",
        cost.measured
    );
    assert_eq!(
        cost.probes, 0,
        "a tick took {} stat calls for a change that has no file on disk",
        cost.probes
    );
}

#[test]
fn a_waiting_file_is_counted_once_a_tick_and_a_diff_of_it_reads_it_fresh() {
    // The height walk and the screen keep separate caches of the same file, and a
    // height kept waiting leaves the diff behind it stale. Asking the height twice
    // in one tick counts one wait, and drawing the file recomputes its diff rather
    // than serving the one the wait left behind.
    let scratch = Scratch::large_diff("frame-wait-then-diff", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    scratch.rewrite_all(FILES, LINES * 2, 6);
    frame.advance().expect("advance");
    let before = frame.stats();
    total_height(&mut frame);
    frame
        .rows_of(0, |_, span| span.lines as usize)
        .expect("height");
    let counted = delta(before, frame.stats());
    assert_eq!(
        counted.deferred, FILES as u64,
        "asking the height twice in one tick kept {} heights waiting for {FILES} files",
        counted.deferred
    );

    let before = frame.stats();
    frame.diff(0).expect("diff");
    let drawn = delta(before, frame.stats());
    assert_eq!(
        drawn.computed, 1,
        "drawing a file whose height is waiting served the diff the wait left behind"
    );
    assert_eq!(drawn.reused, 0, "a diff of a file that moved was reused");
}

#[test]
fn a_failed_measure_is_asked_again_rather_than_carried() {
    // The narrowest arm in `fill_span`, and the one where carrying is wrong.
    let scratch = Scratch::new("frame-failed-measure");
    scratch.write(FIRST, support::numbered_lines(40));
    // Different content from FIRST on purpose: identical files share one
    // blob object, and deleting that object below would break both.
    scratch.write(SECOND, support::numbered_lines(25));
    scratch.commit_all("base");

    let blob = scratch.git(&["rev-parse", &format!("HEAD:{FIRST}")]);
    let blob = blob.trim();
    scratch.remove(FIRST);

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let whole = total_height(&mut frame);
    assert!(
        whole > 0,
        "the removed file contributes no rows even with its blob present, so \
         this fixture cannot show the difference"
    );

    // Break it, and prove the premise: the walk now reports less.
    let loose = scratch
        .root()
        .join(".git/objects")
        .join(&blob[..2])
        .join(&blob[2..]);
    std::fs::remove_file(&loose).expect("delete the loose object");
    let mut broken_frame = worktree.frame();
    broken_frame.advance().expect("advance");
    let broken = total_height(&mut broken_frame);
    assert!(
        broken < whole,
        "deleting the blob changed nothing about the height ({broken} against \
         {whole}), so the read did not fail and this test proves nothing"
    );

    // Now put the object back, exactly as a finished `git gc` or a filled-in
    // partial clone would, and tick. A frame that carried the failure reports the
    // broken height forever; one that asks again reports the whole diff.
    scratch.write(FIRST, support::numbered_lines(40));
    scratch.git(&["hash-object", "-w", "--", FIRST]);
    scratch.remove(FIRST);
    assert!(loose.exists(), "the loose object was not restored");

    broken_frame.advance().expect("advance");
    let after = total_height(&mut broken_frame);
    assert_eq!(
        after, whole,
        "the blob is readable again and the frame still reports {after} of \
         {whole} rows, so a failed measure was carried instead of retried"
    );
}

#[test]
fn an_attributes_file_rewritten_inside_one_granule_still_drops_the_caches() {
    // The racily-clean case, on the one file whose staleness invalidates every other
    // file's answer.
    let scratch = Scratch::large_diff("frame-attrs-granule", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();

    // Settle the *files* first, so their spans are provable and any re-measure
    // below is the guard's doing rather than the fixture's own youth.
    let primed = settle_spans(&mut frame);
    assert_eq!(
        primed, FILES as u64,
        "the fixture did not measure its files"
    );

    // The attributes arrive, stamped now. This tick drops the caches because a
    // file written a moment ago cannot be proved unchanged, which is the correct
    // and conservative half of the rule.
    let stamp = std::time::SystemTime::now();
    let path = scratch.path_of(".gitattributes");
    stamp_write(
        &path,
        "a.txt binary
",
        stamp,
    );
    frame.advance().expect("advance");
    total_height(&mut frame);

    // Now the collision: different content, the same length, and the same
    // modification time. Nothing a `stat` returns has moved.
    stamp_write(
        &path,
        "b.txt binary
",
        stamp,
    );
    let before = frame.stats();
    frame.advance().expect("advance");
    total_height(&mut frame);
    let cost = delta(before, frame.stats());
    assert!(
        cost.measured >= FILES as u64,
        "the attributes changed inside one granule and only {} files of \
         {FILES} were re-measured, so the guard compared fingerprints, \
         found them equal, and kept every artefact computed under the old \
         rules",
        cost.measured
    );
}

/// Write `contents` and force its modification time, so two writes can be made
/// to collide the way one filesystem granule makes them collide.
fn stamp_write(path: &std::path::Path, contents: &str, at: std::time::SystemTime) {
    std::fs::write(path, contents).expect("write");
    std::fs::File::options()
        .write(true)
        .open(path)
        .expect("open")
        .set_modified(at)
        .expect("stamp");
}

#[test]
fn a_span_for_a_path_that_stops_changing_is_dropped() {
    let scratch = Scratch::large_diff("frame-span-evict", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    total_height(&mut frame);
    assert_eq!(
        frame.tracked_spans(),
        FILES,
        "the walk left {} spans for {FILES} changed files",
        frame.tracked_spans()
    );

    scratch.git(&["checkout", "--", SECOND]);
    frame.advance().expect("advance");

    assert_eq!(
        frame.files().len(),
        FILES - 1,
        "the reverted file is still reported as changed"
    );
    assert_eq!(
        frame.tracked_spans(),
        FILES - 1,
        "the frame still holds {} spans for {} changed files, so the span cache \
         is bounded by the session rather than by the diff",
        frame.tracked_spans(),
        FILES - 1
    );
}

#[test]
fn staging_a_file_recomputes_the_files_still_changed() {
    // Staging rewrites the index, and the index is the left-hand side of every diff on
    // screen.
    let scratch = Scratch::large_diff("frame-stage", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    scratch.git(&["add", "--", FIRST]);

    let after = diffs(&mut frame);
    assert_eq!(
        after.len(),
        FILES - 1,
        "the staged file is still reported as an unstaged change"
    );
    assert_same(&after, &fresh(&worktree), "after staging one file");
}

#[test]
fn a_new_index_blob_invalidates_a_diff_the_worktree_never_touched() {
    // The index is the left-hand side of every diff on screen, and it moves without the
    // working tree moving: `git add`, `git reset` and `git stash` all rewrite entries
    // under files nobody edited.
    let scratch = Scratch::large_diff("frame-index-blob", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    let before = diffs(&mut frame);
    let stat_before = std::fs::metadata(scratch.path_of(FIRST)).expect("stat");

    // Point the first file's index entry at some other content entirely.
    let other = scratch.hash_object("fn staged_from_somewhere_else() {}\n");
    scratch.git(&[
        "update-index",
        "--cacheinfo",
        &format!("100644,{other},{FIRST}"),
    ]);

    // The working tree really did not move, so a fingerprint alone would have
    // said "reuse this".
    let stat_after = std::fs::metadata(scratch.path_of(FIRST)).expect("stat");
    assert_eq!(stat_before.len(), stat_after.len());
    assert_eq!(
        stat_before.modified().expect("mtime"),
        stat_after.modified().expect("mtime"),
        "rewriting the index touched the file, so this tests the wrong thing"
    );

    let after = diffs(&mut frame);
    assert!(
        before != after,
        "the index moved under an untouched file and the frame reused its diff"
    );
    assert_same(
        &after,
        &fresh(&worktree),
        "after the index entry was rewritten",
    );
}

#[test]
fn a_removed_file_is_diffed_from_the_index_alone_and_reused() {
    // A removal has no working-tree side to fingerprint, so reuse cannot lean
    // on a `stat` at all. It leans on the index blob and the kind instead, and
    // this is what says that path is exercised rather than merely written.
    let scratch = Scratch::large_diff("frame-removed", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    scratch.remove(FIRST);
    materialise(&mut frame);

    let removed = frame
        .files()
        .iter()
        .position(|change| change.path == FIRST)
        .expect("the deleted file is still a change against the index");
    assert_eq!(frame.files()[removed].kind, ChangeKind::Removed);
    let diff = frame.diff(removed).expect("diff").1.clone();
    assert!(
        diff.removed == LINES as u32 && diff.added == 0,
        "deleting a {LINES}-line file reported +{} -{}",
        diff.added,
        diff.removed
    );

    // Idle now, and the removal must be reused without a probe: there is
    // nothing left on disk to probe.
    let before = frame.stats();
    materialise(&mut frame);
    let cost = delta(before, frame.stats());
    assert_eq!(cost.computed, 0, "a removal was recomputed");
    assert_eq!(
        cost.probes,
        (FILES - 1) as u64,
        "{} stat calls for {} files that still exist",
        cost.probes,
        FILES - 1
    );
}

#[test]
fn a_failed_advance_leaves_the_frame_intact() {
    // A monitor that discarded its state because one status walk failed would
    // blank the pane for a reason its reader cannot see. The previous frame is
    // still the best answer available, so it survives.
    let scratch = Scratch::large_diff("frame-failure", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    let files = frame.files().to_vec();
    let tracked = frame.tracked();

    scratch.corrupt_index();

    let error = frame
        .advance()
        .expect_err("a corrupt index was walked without complaint");

    std::fs::write(scratch.path_of(".git/index"), vec![0xABu8; 20]).expect("truncate the index");
    worktree
        .frame()
        .advance()
        .expect_err("a 20-byte index no longer reports an error, so #13 may have moved");

    assert_eq!(
        frame.files(),
        files.as_slice(),
        "a failed advance changed the file list"
    );
    assert_eq!(
        frame.tracked(),
        tracked,
        "a failed advance dropped cached diffs"
    );
    // The message is what a user sees, so it has to name the problem.
    let message = error.to_string();
    assert!(
        message.contains("status") || message.contains("index"),
        "unhelpful error for a corrupt index: {message}"
    );
}

#[test]
fn the_settle_deadline_is_the_last_moved_print_plus_the_margin() {
    let scratch = Scratch::large_diff("frame-settle-last", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle_spans(&mut frame);

    // Two writes a tenth of a second apart, walked inside the margin. A loaded
    // runner can walk later than that, and a burst walked late proves nothing, so
    // it is made again, three times before giving up.
    let mut armed = None;
    for round in 0..3 {
        scratch.write(
            FIRST,
            format!("fn first() {{ {round} }}\n").repeat(LINES * 2),
        );
        std::thread::sleep(Duration::from_millis(100));
        scratch.write(
            SECOND,
            format!("fn second() {{ {round} }}\n").repeat(LINES * 2),
        );
        frame.advance().expect("advance");
        total_height(&mut frame);
        let asked = SystemTime::now();
        if let Some(due) = frame.settles_in(asked) {
            armed = Some((asked, due));
            break;
        }
    }
    let (asked, due) = armed.expect(
        "three bursts each landed the walk after the margin closed, so this runner \
         cannot show a settle deadline at all",
    );
    let modified = |rela: &str| {
        std::fs::symlink_metadata(scratch.path_of(rela))
            .and_then(|meta| meta.modified())
            .expect("the fixture's modification time")
    };
    let (earlier, later) = (modified(FIRST), modified(SECOND));
    assert!(
        earlier < later,
        "the two prints share a modification time, so this fixture cannot tell \
         the last print from the first"
    );
    // A wait is the print's modification time plus the margin, so the instant
    // is exact rather than approximate; the margin is `SPEC.md` §6's two seconds.
    assert_eq!(
        asked + due,
        later + Duration::from_secs(2),
        "the settle deadline is {due:?} away, which is the first moved print's \
         margin rather than the last's, so the wake lands while the later file \
         is still inside it"
    );
}

#[test]
fn a_failed_advance_disarms_the_settle_deadline() {
    let scratch = Scratch::large_diff("frame-failure-settle", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle_spans(&mut frame);

    let (asked, due) = arm_settle(&scratch, &mut frame, FILES, LINES * 2, |frame| {
        total_height(frame);
    });

    scratch.corrupt_index();
    frame
        .advance_if_settled(asked + due)
        .expect_err("a corrupt index was walked without complaint");
    assert_eq!(
        frame.settles_in(SystemTime::now()),
        None,
        "a failed walk left the settle deadline armed, so the loop that folds it \
         to a zero wait advances, fails and folds it again without ever blocking"
    );
}

#[test]
fn an_advance_on_the_settle_wake_walks_only_once_the_wait_has_run_out() {
    let scratch = Scratch::large_diff("frame-settle-wake", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle_spans(&mut frame);

    let (asked, due) = arm_settle(&scratch, &mut frame, FILES, LINES * 2, |frame| {
        total_height(frame);
    });

    // Asked while the wait still runs, which is every timeout some other clock
    // caused: nothing is walked and the deadline stands where it was.
    frame.advance_if_settled(asked).expect("advance");
    assert_eq!(
        frame.settles_in(asked),
        Some(due),
        "a timeout before the wait ran out walked status, so every clock the \
         loop owns now costs a tick"
    );

    // Asked at the deadline: the walk runs and the wait is decided again by it.
    frame.advance_if_settled(asked + due).expect("advance");
    assert_eq!(
        frame.settles_in(asked),
        None,
        "the wait ran out and nothing walked, so the total stays where it was \
         until the next event"
    );
}

#[test]
fn a_staged_toggle_disarms_the_settle_deadline_and_the_next_walk_reads() {
    let scratch = Scratch::large_diff("frame-settle-staged", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle_spans(&mut frame);

    let mut stale = 0;
    arm_settle(&scratch, &mut frame, FILES, LINES * 2, |frame| {
        stale = total_height(frame);
    });

    // The toggle drops every cache, so nothing is left waiting, and the walk after
    // it reads rather than keeping a height the toggle threw away.
    frame.show_staged(true);
    assert_eq!(
        frame.settles_in(SystemTime::now()),
        None,
        "a staged toggle dropped the spans and kept their deadline, so the loop \
         wakes for heights that no longer exist"
    );
    frame.advance().expect("advance");
    let read = total_height(&mut frame);
    let mut cold = worktree.frame();
    cold.show_staged(true);
    cold.advance().expect("advance");
    let truth = total_height(&mut cold);
    assert!(
        truth > stale,
        "the diff doubled and a memoryless frame still counts {stale}, so this \
         fixture proves nothing"
    );
    assert_eq!(
        read, truth,
        "the walk after the toggle counted {read} rows where a frame with no memory \
         counts {truth}, so a height the toggle dropped was kept"
    );
}

/// The cache-key gate for `FileDiff::lines`.
#[test]
fn a_same_length_edit_that_changes_the_line_count_is_not_reused() {
    let scratch = Scratch::large_diff("frame-line-count", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    let before = diffs(&mut frame);
    let path = scratch.path_of(FIRST);
    let original = std::fs::read(&path).expect("read the fixture");

    // Every newline becomes a space, so the bytes are identical and the file is
    // one line long. Nothing else can produce that pair.
    let flattened: Vec<u8> = original
        .iter()
        .map(|&byte| if byte == b'\n' { b' ' } else { byte })
        .collect();
    assert_eq!(
        flattened.len(),
        original.len(),
        "the rewrite changed the byte length, so this tests the length check \
         rather than the line count"
    );
    scratch.write(FIRST, &flattened);

    let after = diffs(&mut frame);
    assert_same(&after, &fresh(&worktree), "after a same-length reflow");

    let edited = |diffs: &[FileDiff]| -> u32 {
        diffs
            .iter()
            .find(|diff| diff.path == FIRST)
            .expect("the edited file is in the diff")
            .lines
    };
    assert!(
        edited(&before) > 1,
        "the fixture started at {} lines, so flattening it changes nothing",
        edited(&before)
    );
    assert_eq!(
        edited(&after),
        1,
        "the frame still reports {} lines for a file that is now one line long",
        edited(&after)
    );
}

/// A worktree whose link target is ignored, so editing it never enters the
/// changed set.
fn ignored_target_link(name: &str, target: &str) -> Option<Scratch> {
    let scratch = Scratch::new(name);
    scratch.write(".gitignore", "blob/\n");
    scratch.write("blob/a.txt", "AAAA\n");
    scratch.write("blob/b.txt", "BBBB\n");
    committed_link(&scratch, target, "link.txt").then_some(scratch)
}

#[test]
fn a_repointed_symlink_is_not_reused_from_the_targets_fingerprint() {
    // Mutation-sensitive on all three tier-1 targets, and for two different reasons,
    // which is worth recording rather than leaving to be rediscovered.
    let Some(scratch) = ignored_target_link("frame-symlink-repoint", "blob/a.txt") else {
        return;
    };

    // Two spellings of one file, so the followed metadata is byte-identical by
    // construction.
    assert!(scratch.symlink_file("blob/b.txt", "link.txt"));

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    let before = diffs(&mut frame);

    // Stat the target directly rather than through the link.
    let target = || {
        let meta = std::fs::metadata(scratch.path_of("blob/b.txt")).expect("stat the target");
        (meta.len(), meta.modified().expect("mtime"))
    };
    let resolved_before = target();

    assert!(scratch.symlink_file("blob/../blob/b.txt", "link.txt"));

    // The non-vacuity that makes this gate about the fingerprint and nothing else: the
    // file both spellings name did not move.
    assert_eq!(
        resolved_before,
        target(),
        "the two spellings do not name one unchanged file, so a fingerprint that \
         followed the link could notice this repoint and the gate proves nothing"
    );

    let after = diffs(&mut frame);
    assert!(
        before != after,
        "a repointed symlink was reused: the frame is still showing the old \
         target path, because its fingerprint followed the link to a file that \
         did not change"
    );
    assert_same(&after, &fresh(&worktree), "after a symlink was repointed");
}

#[test]
fn editing_a_symlinks_target_does_not_invalidate_the_links_diff() {
    // The other direction, and `SPEC.md` §7 asks for it by name: an invariant whose two
    // failure modes are not symmetrical gets a gate for each.
    let Some(scratch) = ignored_target_link("frame-symlink-target-edit", "blob/a.txt") else {
        return;
    };

    assert!(scratch.symlink_file("blob/b.txt", "link.txt"));

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    assert_eq!(
        frame.files().len(),
        1,
        "the changed set is not the link alone, so `computed` below is a total \
         rather than this file's number"
    );

    // Ignored, so this never joins the changed set. It is also the file the link
    // resolves to, which is the whole point.
    scratch.write("blob/b.txt", "EDITED, AND LONGER THAN BEFORE\n");

    let before = frame.stats();
    materialise(&mut frame);
    let cost = delta(before, frame.stats());

    assert_eq!(
        cost.computed, 0,
        "editing a link's *target* made the frame recompute the link's diff, so \
         the fingerprint is still following the link to a file git reports no \
         change to"
    );
    assert_eq!(
        cost.reused, 1,
        "the frame did not visit the link at all, so nothing above was tested"
    );
}

#[test]
fn a_symlink_read_reports_the_type_probe_it_spent() {
    // The gate over the counting itself, and without it the counting has no failing
    // test of its own.
    let Some(scratch) = ignored_target_link("frame-symlink-probe", "blob/a.txt") else {
        return;
    };
    assert!(scratch.symlink_file("blob/b.txt", "link.txt"));

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    assert_eq!(
        frame.files().len(),
        1,
        "the changed set is not the link alone, so the counts below are totals"
    );

    // A cold first diff: one type probe to decide how to read, and one
    // fingerprint to record what was read. The reuse pre-check does not run,
    // because nothing is cached yet.
    let before = frame.stats();
    frame.diff(0).expect("diff the link");
    let cold = delta(before, frame.stats());

    assert_eq!(
        cold.computed, 1,
        "the link was not computed, so no read happened and no probe was due"
    );
    assert_eq!(
        cold.probes, 2,
        "a cold symlink read reported {} stats where two are due: one type probe \
         to choose `read_link` over `read`, and one fingerprint over the link. \
         One means the type probe is taken and not counted, which is what let \
         `maybe_symlink` be deleted with the suite green",
        cold.probes
    );

    // And the same read through the height walk, which reaches
    // `Worktree::measure` rather than `Worktree::diff`: a second call site that
    // has to report its own probe.
    let mut fresh_frame = worktree.frame();
    fresh_frame.advance().expect("advance");
    let before = fresh_frame.stats();
    fresh_frame.height(|_, _| 0).expect("height");
    let walked = delta(before, fresh_frame.stats());

    assert_eq!(
        walked.measured, 1,
        "the walk measured {} files, so it did not read the link",
        walked.measured
    );
    assert_eq!(
        walked.probes, 2,
        "the height walk reported {} stats over one symlink where two are due, \
         so `measure`'s type probe is uncounted even though `diff`'s is",
        walked.probes
    );
}

#[test]
fn derived_once_per_diff() {
    let scratch = Scratch::large_diff("frame-derived", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    let before = frame.stats();
    let (_, _, lines) = frame.diff_with(0, |diff| diff.lines).expect("diff");
    let (_, _, again) = frame.diff_with(0, |diff| diff.lines).expect("diff");
    let cost = delta(before, frame.stats());
    assert_eq!(lines, LINES as u32);
    assert_eq!(again, lines, "the kept value is not the one derived");
    assert_eq!(
        cost.derived, 1,
        "two asks over one reused diff derived {} values",
        cost.derived
    );
    assert_eq!(cost.computed, 0, "a settled diff was recomputed");

    // A longer file is a new diff, and the value kept beside the old one goes with it.
    scratch.write(FIRST, generated(LINES + 5, "after"));
    settle(&mut frame);
    let before = frame.stats();
    let (_, _, longer) = frame.diff_with(0, |diff| diff.lines).expect("diff");
    let cost = delta(before, frame.stats());
    assert_eq!(longer, LINES as u32 + 5, "the value kept outlived its diff");
    assert_eq!(
        cost.derived, 1,
        "a recomputed diff derived {} values where one is due",
        cost.derived
    );
}

#[test]
fn svg_switch_disarms_settle() {
    let scratch = Scratch::large_diff("frame-settle-svg", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle_spans(&mut frame);
    arm_settle(&scratch, &mut frame, FILES, LINES * 2, |frame| {
        total_height(frame);
    });
    frame.draw_svg(false);
    assert_eq!(
        frame.settles_in(SystemTime::now()),
        None,
        "the SVG switch dropped the spans and kept their deadline"
    );
}

#[cfg(windows)]
#[test]
fn illformed_untracked() {
    use std::os::windows::ffi::OsStringExt;
    let scratch = Scratch::new("frame-illformed-untracked");
    scratch.write("kept.rs", "one\n");
    scratch.commit_all("one");
    scratch.write("kept.rs", "one\ntwo\n");
    let bad = std::ffi::OsString::from_wide(&[0x61, 0xD800, 0x2E, 0x72, 0x73]);
    std::fs::write(scratch.root().join(&bad), "x\n").expect("create");

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    // The bad name's own creation is an entry moving, so the watch asks for a
    // retry before the walk that first fails.
    worktree.retry_untracked();
    let before = worktree.status_walks();
    frame
        .advance()
        .expect("one bad name takes the whole frame down");
    assert_eq!(
        frame
            .files()
            .iter()
            .map(|c| c.path.as_str())
            .collect::<Vec<_>>(),
        ["kept.rs"],
        "the tracked edit is not listed alone"
    );
    assert!(
        worktree.untracked_lost().is_some(),
        "nothing says untracked files were left out"
    );
    assert_eq!(
        worktree.status_walks() - before,
        2,
        "the failing frame walks twice"
    );

    let before = worktree.status_walks();
    frame.advance().expect("advance");
    assert_eq!(
        worktree.status_walks() - before,
        1,
        "a frame with no entry moved walks the failing walk again"
    );
    assert!(
        worktree.untracked_lost().is_some(),
        "the alert's cause is dropped"
    );

    std::fs::remove_file(scratch.root().join(&bad)).expect("remove");
    worktree.retry_untracked();
    frame.advance().expect("advance");
    assert_eq!(
        worktree.untracked_lost(),
        None,
        "a clean walk does not clear it"
    );
}

#[test]
fn broken_index() {
    let scratch = Scratch::new("frame-broken-index");
    scratch.write("kept.rs", "one\n");
    scratch.commit_all("one");
    scratch.write("kept.rs", "one\ntwo\n");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    std::fs::write(scratch.root().join(".git/index"), b"DIRC not an index")
        .expect("break the index");

    assert!(
        frame.advance().is_err(),
        "a broken index reads as a clean walk"
    );
    assert_eq!(
        worktree.untracked_lost(),
        None,
        "a broken index is blamed on untracked files"
    );
}

/// Each name changes permissions on drop, so a failed assert leaves a scratch
/// directory the cleanup can remove.
#[cfg(unix)]
struct Locked(Vec<std::path::PathBuf>);

#[cfg(unix)]
impl Locked {
    /// Inner folders first, since an outer one locked first cannot be entered.
    fn new(root: &std::path::Path, names: &[&std::ffi::OsStr]) -> Option<Self> {
        Self::with_mode(root, names, 0o000)
    }

    /// The same at `mode`, which leaves each folder unlistable.
    fn with_mode(root: &std::path::Path, names: &[&std::ffi::OsStr], mode: u32) -> Option<Self> {
        use std::os::unix::fs::PermissionsExt;
        let mut locked = Self(Vec::new());
        for name in names {
            let dir = root.join(name);
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).expect("chmod");
            locked.0.push(dir);
        }
        // Root reads through any mode, so there is nothing to test.
        locked
            .0
            .iter()
            .all(|dir| std::fs::read_dir(dir).is_err())
            .then_some(locked)
    }
}

#[cfg(unix)]
impl Drop for Locked {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        for dir in self.0.iter().rev() {
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755));
        }
    }
}

/// The frame's paths, sorted.
#[cfg(unix)]
fn listed(frame: &vigia_core::Frame<'_>) -> Vec<String> {
    let mut listed: Vec<String> = frame.files().iter().map(|c| c.path.clone()).collect();
    listed.sort_unstable();
    listed
}

#[cfg(unix)]
#[test]
fn unenterable_folder() {
    let scratch = Scratch::new("frame-unenterable");
    for name in [
        "top.rs",
        "secret/kept.rs",
        "secret/staged.rs",
        "secret/inner/z.rs",
        "deep/a/b/c/inner.rs",
        "deep/a/b/c/x/y.rs",
    ] {
        scratch.write(name, "one\n");
    }
    scratch.commit_all("one");
    scratch.write("top.rs", "one\ntwo\n");
    scratch.write("secret/kept.rs", "one\ntwo\n");
    scratch.write("secret/staged.rs", "one\nthree\n");
    scratch.git(&["add", "secret/staged.rs"]);
    scratch.write("deep/a/b/c/inner.rs", "one\ntwo\n");
    let Some(locked) = Locked::new(
        scratch.root(),
        &[
            "secret/inner".as_ref(),
            "secret".as_ref(),
            "deep/a/b/c".as_ref(),
        ],
    ) else {
        eprintln!("unenterable_folder: skipped, a folder with no access is still readable");
        return;
    };

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.show_staged(true);
    worktree.retry_untracked();
    let before = worktree.status_walks();
    frame
        .advance()
        .expect("one folder that cannot be entered takes the whole frame down");
    let walks = worktree.status_walks() - before;
    assert_eq!(
        listed(&frame),
        ["secret/staged.rs", "top.rs"],
        "not what git lists"
    );
    for index in 0..frame.files().len() {
        frame
            .diff(index)
            .expect("a listed file's diff fails the frame");
    }
    assert_eq!(
        *worktree.unreadable(),
        ["deep/a/b/c", "secret"],
        "the folders are not each named once, outermost"
    );
    // The failed walk and the one with the folders left out; the staged walk is not counted.
    assert_eq!(walks, 2, "the failing frame walks other than twice");

    let before = worktree.status_walks();
    frame.advance().expect("advance");
    assert_eq!(
        worktree.status_walks() - before,
        1,
        "a frame with no entry moved walks again in full"
    );
    assert_eq!(
        worktree.unreadable().len(),
        2,
        "the alert's cause is dropped"
    );

    drop(locked);
    worktree.retry_untracked();
    frame.advance().expect("advance");
    assert!(
        worktree.unreadable().is_empty(),
        "a clean walk does not clear it"
    );
    assert_eq!(
        listed(&frame),
        [
            "deep/a/b/c/inner.rs",
            "secret/kept.rs",
            "secret/staged.rs",
            "top.rs"
        ]
    );
}

#[cfg(unix)]
#[test]
fn unenterable_names() {
    use std::os::unix::ffi::OsStrExt;
    let scratch = Scratch::new("frame-unenterable-names");
    let mut locked: Vec<&std::ffi::OsStr> = vec!["*".as_ref(), "a[b]".as_ref(), ":x".as_ref()];
    // Linux takes any bytes in a name; macOS refuses a name that is not UTF-8.
    if cfg!(target_os = "linux") {
        locked.push(std::ffi::OsStr::from_bytes(b"n\xff"));
    }
    for dir in locked.iter().copied().chain(["ab".as_ref()]) {
        let dir = scratch.root().join(dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(dir.join("f.rs"), "one\n").expect("write");
    }
    scratch.write("top.rs", "one\n");
    scratch.commit_all("one");
    for dir in locked.iter().copied().chain(["ab".as_ref()]) {
        std::fs::write(scratch.root().join(dir).join("f.rs"), "one\ntwo\n").expect("write");
    }
    scratch.write("top.rs", "one\ntwo\n");
    let Some(_locked) = Locked::new(scratch.root(), &locked) else {
        eprintln!("unenterable_names: skipped, a folder with no access is still readable");
        return;
    };

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    worktree.retry_untracked();
    frame
        .advance()
        .expect("a folder that cannot be entered takes the whole frame down");
    assert_eq!(
        listed(&frame),
        ["ab/f.rs", "top.rs"],
        "a folder's name was read as a pattern"
    );
    assert_eq!(
        worktree.unreadable().len(),
        locked.len(),
        "not every folder is named"
    );
}

/// A folder git cannot list, untracked or holding tracked files, is named, as
/// git warns of it, and the listing is what git lists.
#[cfg(unix)]
#[test]
fn unlistable_folder() {
    for (mode, tracked, edit) in [
        (0o000, false, false),
        (0o111, false, false),
        (0o111, true, false),
        (0o111, true, true),
    ] {
        let case = format!("mode {mode:o}, tracked {tracked}, edit {edit}");
        let scratch = Scratch::new("frame-unlistable");
        scratch.write("top.rs", "one\n");
        if tracked {
            scratch.write("box/kept.rs", "one\n");
        }
        scratch.commit_all("one");
        scratch.write("top.rs", "one\ntwo\n");
        scratch.write("box/new.rs", "one\n");
        if edit {
            scratch.write("box/kept.rs", "one\ntwo\n");
        }
        let Some(locked) = Locked::with_mode(scratch.root(), &["box".as_ref()], mode) else {
            eprintln!("unlistable_folder: skipped, a folder with no access is still readable");
            return;
        };
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        worktree.retry_untracked();
        frame.advance().expect("advance");
        let mut git: Vec<String> = scratch
            .git(&["status", "--porcelain", "-uall"])
            .lines()
            .map(|line| line[3..].to_owned())
            .collect();
        git.sort_unstable();
        assert_eq!(listed(&frame), git, "{case}: not what git lists");
        assert_eq!(
            *worktree.unreadable(),
            ["box"],
            "{case}: the folder is not named"
        );
        assert_eq!(worktree.unreadable_more(), 0, "{case}");

        let searches = worktree.listing_searches();
        frame.advance().expect("advance");
        assert_eq!(
            worktree.listing_searches(),
            searches,
            "{case}: searched again with nothing moved"
        );
        assert_eq!(
            *worktree.unreadable(),
            ["box"],
            "{case}: the name was dropped"
        );

        drop(locked);
        worktree.retry_untracked();
        frame.advance().expect("advance");
        assert!(
            worktree.unreadable().is_empty(),
            "{case}: the name outlived the lock"
        );
        assert!(
            listed(&frame).contains(&"box/new.rs".to_owned()),
            "{case}: the file inside is not listed once readable"
        );
    }
}

/// A folder under an ignored one is not named: git does not warn of it.
#[cfg(unix)]
#[test]
fn unlistable_ignored() {
    let scratch = Scratch::new("frame-unlistable-ignored");
    scratch.write(".gitignore", "build/\n");
    scratch.write("top.rs", "one\n");
    scratch.commit_all("one");
    scratch.write("build/locked/a.o", "x\n");
    scratch.write("top.rs", "one\ntwo\n");
    let Some(_locked) = Locked::new(scratch.root(), &["build/locked".as_ref()]) else {
        eprintln!("unlistable_ignored: skipped, a folder with no access is still readable");
        return;
    };
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    worktree.retry_untracked();
    frame.advance().expect("advance");
    assert_eq!(listed(&frame), ["top.rs"]);
    assert!(
        worktree.unreadable().is_empty(),
        "a folder git ignores is named"
    );
    assert_eq!(
        worktree.unreadable_more(),
        0,
        "a folder git ignores is counted"
    );

    // A folder git does count, deeper than the ignored one, sends the search past it.
    scratch.write("a/b/zz/new.rs", "one\n");
    let Some(_also) = Locked::new(scratch.root(), &["a/b/zz".as_ref()]) else {
        return;
    };
    worktree.retry_untracked();
    frame.advance().expect("advance");
    assert_eq!(
        *worktree.unreadable(),
        ["a/b/zz"],
        "the search named a folder git ignores"
    );
}

/// A folder whose name the filesystem holds decomposed matches an ignore rule
/// written composed, as git matches it with `core.precomposeUnicode` set.
#[cfg(unix)]
#[test]
fn unlistable_decomposed() {
    let scratch = Scratch::new("frame-unlistable-decomposed");
    scratch.git(&["config", "core.precomposeUnicode", "true"]);
    scratch.write(".gitignore", "caf\u{e9}/\n");
    scratch.write("top.rs", "one\n");
    scratch.commit_all("one");
    scratch.write("cafe\u{301}/locked/a.o", "x\n");
    // After `café` in name order, so a search that missed the rule meets the
    // ignored folder first and names it.
    scratch.write("zz/new.rs", "one\n");
    let Some(_locked) = Locked::new(
        scratch.root(),
        &["cafe\u{301}/locked".as_ref(), "zz".as_ref()],
    ) else {
        eprintln!("unlistable_decomposed: skipped, a folder with no access is still readable");
        return;
    };
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    worktree.retry_untracked();
    frame.advance().expect("advance");
    assert_eq!(
        *worktree.unreadable(),
        ["zz"],
        "the search named a folder git ignores under its composed name"
    );
}

/// A folder that cannot be entered and one that cannot be listed are both
/// named, and stay named while nothing moves.
#[cfg(unix)]
#[test]
fn unlistable_beside_unenterable() {
    let scratch = Scratch::new("frame-unlistable-beside");
    scratch.write("secret/kept.rs", "one\n");
    scratch.write("top.rs", "one\n");
    scratch.commit_all("one");
    scratch.write("box/new.rs", "one\n");
    scratch.write("z/new.rs", "one\n");
    let Some(_locked) = Locked::new(scratch.root(), &["secret".as_ref()]) else {
        eprintln!(
            "unlistable_beside_unenterable: skipped, a folder with no access is still readable"
        );
        return;
    };
    let Some(listing) = Locked::with_mode(scratch.root(), &["box".as_ref()], 0o111) else {
        return;
    };
    let worktree = scratch.worktree();
    // Room for the root and `box`: with the left-out folder the count is met
    // there, before `z` and the cap.
    worktree.cap_listing_search(2);
    let mut frame = worktree.frame();
    worktree.retry_untracked();
    frame.advance().expect("advance");
    assert_eq!(*worktree.unreadable(), ["box", "secret"]);
    assert_eq!(
        worktree.unreadable_more(),
        0,
        "a left-out folder is counted"
    );
    frame.advance().expect("advance");
    assert_eq!(
        *worktree.unreadable(),
        ["box", "secret"],
        "a name was dropped with nothing moved"
    );
    // The walk counts nothing it cannot list, so the name goes.
    drop(listing);
    frame.advance().expect("advance");
    assert_eq!(
        *worktree.unreadable(),
        ["secret"],
        "a folder now listed is still named"
    );
}

/// Names are taken literally, and the search stops at its cap, counting the
/// rest.
#[cfg(unix)]
#[test]
fn unlistable_names() {
    let scratch = Scratch::new("frame-unlistable-names");
    scratch.write("top.rs", "one\n");
    scratch.commit_all("one");
    let locked: Vec<&std::ffi::OsStr> = vec!["*".as_ref(), "a[b]".as_ref(), ":x".as_ref()];
    for dir in locked.iter().copied().chain(["ab".as_ref()]) {
        scratch.write(
            &std::path::Path::new(dir).join("f.rs").to_string_lossy(),
            "one\n",
        );
    }
    let Some(_locked) = Locked::new(scratch.root(), &locked) else {
        eprintln!("unlistable_names: skipped, a folder with no access is still readable");
        return;
    };
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    worktree.retry_untracked();
    frame.advance().expect("advance");
    assert_eq!(listed(&frame), ["ab/f.rs"]);
    assert_eq!(
        *worktree.unreadable(),
        ["*", ":x", "a[b]"],
        "a name was read as a pattern"
    );

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    worktree.cap_listing_search(2);
    worktree.retry_untracked();
    frame.advance().expect("advance");
    assert_eq!(
        worktree.unreadable().len() + worktree.unreadable_more(),
        3,
        "a folder went unsaid"
    );
    assert!(
        worktree.unreadable_more() > 0,
        "the cap did not stop the search"
    );
    let searches = worktree.listing_searches();
    frame.advance().expect("advance");
    assert_eq!(
        worktree.listing_searches(),
        searches,
        "a capped search runs on every tick"
    );
}

/// A moved entry with the count unchanged does not search again; a named
/// folder listed again does.
#[cfg(unix)]
#[test]
fn unlistable_swap() {
    let scratch = Scratch::new("frame-unlistable-swap");
    scratch.write("top.rs", "one\n");
    scratch.commit_all("one");
    scratch.write("one/a.rs", "one\n");
    scratch.write("two/a.rs", "one\n");
    let Some(one) = Locked::with_mode(scratch.root(), &["one".as_ref()], 0o111) else {
        eprintln!("unlistable_swap: skipped, a folder with no access is still readable");
        return;
    };
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    worktree.retry_untracked();
    frame.advance().expect("advance");
    assert_eq!(*worktree.unreadable(), ["one"]);

    let searches = worktree.listing_searches();
    scratch.write("top.rs", "one\ntwo\n");
    worktree.retry_untracked();
    frame.advance().expect("advance");
    assert_eq!(
        worktree.listing_searches(),
        searches,
        "a moved entry searched again"
    );

    drop(one);
    let _two = Locked::with_mode(scratch.root(), &["two".as_ref()], 0o111);
    worktree.retry_untracked();
    frame.advance().expect("advance");
    assert_eq!(*worktree.unreadable(), ["two"], "the swap was not seen");
}

/// A named folder that moves is named where it went.
#[cfg(unix)]
#[test]
fn unlistable_renamed() {
    let scratch = Scratch::new("frame-unlistable-renamed");
    scratch.write("top.rs", "one\n");
    scratch.commit_all("one");
    scratch.write("one/a.rs", "one\n");
    let Some(_one) = Locked::with_mode(scratch.root(), &["one".as_ref()], 0o111) else {
        return;
    };
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    worktree.retry_untracked();
    frame.advance().expect("advance");
    assert_eq!(*worktree.unreadable(), ["one"]);
    std::fs::rename(scratch.root().join("one"), scratch.root().join("two")).expect("rename");
    let _two = Locked::with_mode(scratch.root(), &["two".as_ref()], 0o111);
    worktree.retry_untracked();
    frame.advance().expect("advance");
    assert_eq!(*worktree.unreadable(), ["two"], "the old name was kept");
}

/// Under an ignored folder that holds tracked files, git warns of nothing,
/// and neither does the pane.
#[cfg(unix)]
#[test]
fn unlistable_tracked_ignored() {
    let scratch = Scratch::new("frame-unlistable-tracked-ignored");
    scratch.write(".gitignore", "vendor/\n");
    scratch.write("vendor/lib.rs", "one\n");
    scratch.git(&["add", "-f", "vendor/lib.rs", ".gitignore"]);
    scratch.git(&["commit", "-qm", "one"]);
    scratch.write("vendor/cache/a.rs", "one\n");
    let Some(_locked) = Locked::with_mode(scratch.root(), &["vendor/cache".as_ref()], 0o111) else {
        return;
    };
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    worktree.retry_untracked();
    frame.advance().expect("advance");
    assert!(worktree.unreadable().is_empty());
    assert_eq!(
        worktree.unreadable_more(),
        0,
        "a folder git is silent on is counted"
    );
}

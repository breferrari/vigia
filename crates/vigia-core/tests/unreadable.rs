//! One entry that cannot be read is one entry, not the frame.

mod support;

use support::{GONE, KEPT, Scratch, index_of};
use vigia_core::Error;
#[cfg(unix)]
use vigia_core::{RuleCost, UnreadableRule};

/// How tall the shell draws a file, for the two cases these fixtures produce:
/// a note is a heading and one line, anything else is a heading and its hunks.
/// `vigia::view::rows_of` carries the whole rule, including the notes a conflict,
/// a type change and a binary file draw, and is not importable from this crate.
fn rows_of(_: &vigia_core::FileChange, span: &vigia_core::FileSpan) -> usize {
    if span.unreadable {
        2
    } else {
        1 + span.hunks as usize + span.lines as usize
    }
}

#[test]
fn a_nested_repository_diffs_as_an_empty_addition() {
    let scratch = Scratch::with_nested_repository("core-nested-empty");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");

    let index = index_of(&frame, "nested");
    let (_, diff) = frame
        .diff(index)
        .expect("a nested repository is one entry to skip, not a failed frame");
    assert_eq!(
        (diff.added, diff.removed, diff.hunks.len()),
        (0, 0, 0),
        "git stores no bytes for a directory, so there is nothing to draw under it"
    );
    assert!(
        diff.unreadable.is_none(),
        "a directory is forgiven rather than marked: {:?}",
        diff.unreadable
    );
}

#[test]
fn a_nested_repository_leaves_every_other_file_diffable() {
    let scratch = Scratch::with_nested_repository("core-nested-others");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");

    // Every file, and not just the readable one: the defect is that a single
    // entry the walk cannot read costs every entry beside it.
    for index in 0..frame.files().len() {
        let path = frame.files()[index].path.clone();
        frame
            .diff(index)
            .unwrap_or_else(|e| panic!("{path} did not diff: {e}"));
    }

    let index = index_of(&frame, KEPT);
    let (_, diff) = frame.diff(index).expect("diff");
    assert_eq!(
        (diff.added, diff.removed),
        (1, 0),
        "the edit beside the nested repository is one added line"
    );
}

#[test]
fn one_unreadable_entry_leaves_every_other_file_diffable() {
    let scratch = Scratch::with_a_missing_blob("core-blob-others");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");

    let failed = index_of(&frame, GONE);
    let (_, diff) = frame
        .diff(failed)
        .expect("a failure that names one path stays on that path");
    let reason = diff
        .unreadable
        .clone()
        .expect("the row says why it has no lines");
    assert!(
        !reason.contains(GONE),
        "the heading above the note already carries the path: {reason}"
    );
    assert_eq!(
        (diff.added, diff.removed, diff.hunks.len()),
        (0, 0, 0),
        "a diff that could not be computed reports no lines"
    );

    let kept = index_of(&frame, KEPT);
    let (_, diff) = frame.diff(kept).expect("diff");
    assert_eq!(
        (diff.added, diff.removed),
        (1, 0),
        "the readable file beside it is diffed exactly"
    );
}

#[test]
fn an_unreadable_row_is_re_read_rather_than_served_from_cache() {
    // A **removal**, deliberately, and not the modification the tests above use.
    // `reusable` grants reuse outright to a change with no working-tree side, on
    // an unchanged kind and blob alone, so this is the shape where a failure put
    // in the cache would be served back for the life of the process.
    let scratch = Scratch::new("core-blob-retry");
    scratch.write(GONE, "one\n");
    scratch.commit_all("baseline");
    scratch.point_at_a_missing_blob(GONE);
    std::fs::remove_file(scratch.path_of(GONE)).expect("remove");

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let failed = index_of(&frame, GONE);
    let (change, diff) = frame.diff(failed).expect("first diff");
    assert_eq!(
        change.kind,
        vigia_core::ChangeKind::Removed,
        "the fixture stopped producing the shape this test is about"
    );
    assert!(
        diff.unreadable.is_some(),
        "the fixture's blob is present after all, so nothing here fails"
    );

    // A failed diff describes nothing, so it cannot be evidence about the next
    // tick: the entry is retried until it reads, which is how a transient
    // failure corrects itself with no staleness reasoning anywhere.
    let before = frame.stats().reused;
    frame.advance().expect("advance again");
    let failed = index_of(&frame, GONE);
    assert!(
        frame
            .diff(failed)
            .expect("second diff")
            .1
            .unreadable
            .is_some(),
        "the second tick answered with something other than the failure"
    );
    assert_eq!(
        frame.stats().reused,
        before,
        "the unreadable row was served from cache instead of being re-read"
    );
}

#[test]
fn the_height_of_an_unreadable_file_matches_what_a_note_draws() {
    let scratch = Scratch::with_a_missing_blob("core-blob-height");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let failed = index_of(&frame, GONE);

    let span = frame
        .rows_of(failed, rows_of)
        .expect("a span is measured without reading anything");
    assert_eq!(
        span, 2,
        "the height path has to know the row carries a note, or it counts a \
         file the screen draws two rows for as one"
    );
}

#[test]
fn a_files_height_recovers_when_the_file_does_and_no_diff_is_asked_for() {
    let scratch = Scratch::with_a_missing_blob("core-blob-heals");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");

    // Reached through `diff` first, because that is the call that produces the
    // contained failure. A failure kept anywhere the height walk trusts is served
    // back to it forever: `fill_span`'s first branch takes a diff already in hand
    // without asking whether it still describes the file.
    let failed = index_of(&frame, GONE);
    assert!(
        frame.diff(failed).expect("diff").1.unreadable.is_some(),
        "the fixture's blob is present after all, so nothing here fails"
    );
    let note = frame.rows_of(failed, rows_of).expect("height");
    assert_eq!(note, 2, "an unreadable file draws a heading and a note");

    // The index entry goes back to the blob HEAD holds, so the file reads again.
    // Written directly rather than with `git reset`, which reads the entry it is
    // replacing and so cannot replace one that names a blob nothing holds.
    let real = scratch.git(&["rev-parse", &format!("HEAD:{GONE}")]);
    scratch.git(&[
        "update-index",
        "--cacheinfo",
        &format!("100644,{},{GONE}", real.trim()),
    ]);
    frame.advance().expect("advance");
    let healed = index_of(&frame, GONE);
    let rows = frame.rows_of(healed, rows_of).expect("height");

    // Against a frame that never saw the failure, rather than against a number:
    // what this file is worth is the diff's business, and the claim here is only
    // that carrying a failure through does not change it.
    let mut fresh = worktree.frame();
    fresh.advance().expect("advance");
    let oracle = fresh
        .rows_of(index_of(&fresh, GONE), rows_of)
        .expect("height");
    assert!(
        oracle > 2,
        "the oracle draws a note too, so this would pass on a frame that never \
         recovered"
    );
    assert_eq!(
        rows, oracle,
        "the height stayed at the note after the file became readable, so a \
         reader who never scrolls to it keeps a scrollbar scaled to a diff \
         nobody draws"
    );
}

#[test]
fn a_file_that_fails_after_it_diffed_does_not_keep_the_height_it_had() {
    let scratch = Scratch::new("core-blob-then-fails");
    scratch.write(GONE, "one\n");
    scratch.commit_all("baseline");
    scratch.write(GONE, "one\ntwo\n");

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let index = index_of(&frame, GONE);
    frame.diff(index).expect("the file reads on the first tick");
    let whole = frame.rows_of(index, rows_of).expect("height");
    assert!(
        whole > 2,
        "the fixture draws a note before it is broken, so nothing here is tested"
    );

    // `fill_span` takes a diff in hand without revalidating it, so a diff left in
    // the cache by the tick that succeeded is a height nothing draws.
    scratch.point_at_a_missing_blob(GONE);
    frame.advance().expect("advance");
    let index = index_of(&frame, GONE);
    assert!(
        frame.diff(index).expect("contained").1.unreadable.is_some(),
        "the fixture stopped breaking the file this test is about"
    );
    let now = frame.rows_of(index, rows_of).expect("height");
    assert_eq!(
        now, 2,
        "the height still describes the diff from before the file stopped \
         reading, so the scrollbar is scaled to rows the pane does not draw"
    );
}

#[test]
fn a_file_that_stops_reading_loses_the_height_it_had_even_when_nothing_diffs_it() {
    // The sequence the gate above does not drive: the file is never diffed again,
    // so the height walk is the only thing that can notice the read now fails.
    let scratch = Scratch::new("core-blob-then-fails-undrawn");
    scratch.write(GONE, "one\n");
    scratch.commit_all("baseline");
    scratch.write(GONE, "one\ntwo\n");

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let index = index_of(&frame, GONE);
    frame.diff(index).expect("the file reads on the first tick");
    let whole = frame.rows_of(index, rows_of).expect("height");
    assert!(
        whole > 2,
        "the fixture draws a note before it is broken, so nothing here is tested"
    );

    scratch.point_at_a_missing_blob(GONE);
    frame.advance().expect("advance");
    let index = index_of(&frame, GONE);
    let now = frame.rows_of(index, rows_of).expect("height");
    assert_eq!(
        now, 2,
        "the height still describes the diff from before the blob went missing, \
         and nothing drew the file to correct it"
    );
}

/// A fifo is one of the four things `gix` calls untrackable, and the only class
/// where reading the entry does not fail but blocks: `open` on a pipe with no
/// writer waits for one, on the thread the pane draws from.
#[cfg(unix)]
#[test]
fn a_fifo_in_the_worktree_does_not_hang_the_frame() {
    use std::sync::mpsc;
    use std::time::Duration;

    let scratch = Scratch::new("core-fifo");
    scratch.write(KEPT, "one\n");
    scratch.commit_all("baseline");
    scratch.write(KEPT, "one\ntwo\n");
    if !support::made_fifo(&scratch, "pipe") {
        return;
    }

    let root = scratch.root().to_path_buf();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let worktree = vigia_core::Worktree::discover(&root).expect("discover");
        let mut frame = worktree.frame();
        frame.advance().expect("advance");
        let drawn: Vec<bool> = (0..frame.files().len())
            .map(|index| frame.diff(index).is_ok())
            .collect();
        let _ = tx.send(drawn);
    });

    // A bound rather than an assertion about speed: the failure this names is
    // unbounded, so any bound tells it from a pass. Detached on purpose, since a
    // thread parked in `open` never returns and the harness exits over it.
    let drawn = rx
        .recv_timeout(support::ceiling(Duration::from_secs(10)))
        .expect("the frame is still inside a read of the pipe");
    assert!(
        drawn.iter().all(|ok| *ok),
        "a fifo is an entry to skip, not a failed frame: {drawn:?}"
    );
}

#[test]
fn a_failure_that_is_not_one_files_still_ends_the_frame() {
    let io = || std::io::Error::other("probe");
    let one_file: [Error; 3] = [
        Error::Read {
            path: "a.txt".to_owned(),
            source: io(),
        },
        Error::MissingBlob {
            path: "a.txt".to_owned(),
        },
        Error::Filter {
            path: "a.txt".to_owned(),
            source: Box::new(io()),
        },
    ];
    for error in one_file {
        assert!(
            error.of_one_file().is_some(),
            "{error} names one path, so the frame contains it"
        );
    }

    let whole_frame: [Error; 4] = [
        Error::Status(Box::new(io())),
        Error::Watch(Box::new(io())),
        Error::FilterSetup(Box::new(io())),
        Error::Bare,
    ];
    for error in whole_frame {
        assert!(
            error.of_one_file().is_none(),
            "{error} is not one file's failure, and containing it would draw a \
             frame nothing vouches for"
        );
    }
}

/// Makes each file readable again on drop, so a failed assert leaves a scratch
/// directory the cleanup can remove.
#[cfg(unix)]
struct Unreadable(Vec<std::path::PathBuf>);

#[cfg(unix)]
impl Drop for Unreadable {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        for file in &self.0 {
            let mode = if file.is_dir() { 0o755 } else { 0o644 };
            let _ = std::fs::set_permissions(file, std::fs::Permissions::from_mode(mode));
        }
    }
}

/// A tracked file that cannot be read lists as changed, as git lists it, and
/// its diff names the error. Every other change still lists.
#[cfg(unix)]
#[test]
fn unreadable_tracked_file() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("core-unreadable-tracked");
    scratch.write("same.txt", "one\n");
    scratch.write("other.txt", "two\n");
    scratch.commit_all("initial");
    // Same size, so only reading it tells whether it changed.
    scratch.write("same.txt", "uno\n");
    scratch.write("other.txt", "two, longer\n");
    scratch.write("untracked.txt", "new\n");
    let locked = Unreadable(
        ["same.txt", "untracked.txt"]
            .iter()
            .map(|name| scratch.root().join(name))
            .collect(),
    );
    for file in &locked.0 {
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    }
    // Root reads through any mode, so there is nothing to test.
    if std::fs::read(&locked.0[0]).is_ok() {
        eprintln!("skipped: the file is still readable, as it is for root");
        return;
    }

    let mut git: Vec<String> = scratch
        .git(&["status", "--porcelain", "--untracked-files=all"])
        .lines()
        .map(|line| line[3..].to_owned())
        .collect();
    git.sort_unstable();
    assert_eq!(
        git,
        ["other.txt", "same.txt", "untracked.txt"],
        "the fixture is wrong: git lists other than all three"
    );

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame
        .advance()
        .expect("one unreadable file takes the whole frame down");
    let mut listed: Vec<String> = frame.files().iter().map(|c| c.path.clone()).collect();
    listed.sort_unstable();
    assert_eq!(listed, git, "not what git lists");

    let same = index_of(&frame, "same.txt");
    assert_eq!(
        frame.files()[same].kind,
        vigia_core::ChangeKind::Modified,
        "an unreadable tracked file lists other than modified"
    );
    let (_, diff) = frame.diff(same).expect("a read failure stays on its path");
    let reason = diff.unreadable.clone().expect("the diff does not say why");
    assert!(
        reason.contains("Permission denied"),
        "the diff names another error: {reason}"
    );
}

/// A readable file in a folder whose `.gitattributes` cannot be read is not
/// listed for a failure that is not its own.
#[cfg(unix)]
#[test]
fn unreadable_attributes() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("core-unreadable-attributes");
    scratch.write("sub/.gitattributes", "*.txt text\n");
    scratch.write("sub/a.txt", "one\n");
    scratch.write("top.txt", "two\n");
    scratch.commit_all("initial");
    // The same bytes again: its stat moves, so the walk reads it.
    scratch.write("sub/a.txt", "one\n");
    scratch.write("top.txt", "two, longer\n");
    let locked = Unreadable(vec![scratch.root().join("sub/.gitattributes")]);
    std::fs::set_permissions(&locked.0[0], std::fs::Permissions::from_mode(0o000)).expect("chmod");
    if std::fs::read(&locked.0[0]).is_ok() {
        eprintln!("skipped: the file is still readable, as it is for root");
        return;
    }
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    // The walk still fails here, as git's warning has no counterpart yet.
    let _ = frame.advance();
    let listed: Vec<String> = frame.files().iter().map(|c| c.path.clone()).collect();
    assert!(
        !listed.iter().any(|path| path == "sub/a.txt"),
        "a readable, unchanged file lists for its folder's attributes: {listed:?}"
    );
}

/// A tracked file another process holds open without sharing, as an editor or
/// an agent's tool can on Windows, lists as changed like an unreadable one.
#[cfg(windows)]
#[test]
fn held_tracked_file() {
    use std::os::windows::fs::OpenOptionsExt;
    let scratch = Scratch::new("core-held-tracked");
    scratch.write("same.txt", "one\n");
    scratch.write("other.txt", "two\n");
    scratch.commit_all("initial");
    // Same size, so only reading it tells whether it changed.
    scratch.write("same.txt", "uno\n");
    scratch.write("other.txt", "two, longer\n");
    let _held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(scratch.root().join("same.txt"))
        .expect("hold");

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame
        .advance()
        .expect("one held file takes the whole frame down");
    let mut listed: Vec<String> = frame.files().iter().map(|c| c.path.clone()).collect();
    listed.sort_unstable();
    assert_eq!(listed, ["other.txt", "same.txt"], "not every change lists");
    let same = index_of(&frame, "same.txt");
    let (_, diff) = frame.diff(same).expect("a read failure stays on its path");
    let reason = diff.unreadable.clone().expect("the diff does not say why");
    assert!(
        reason.contains("os error 32"),
        "the diff names another error: {reason}"
    );
}

/// A tree whose rule file at `rule` cannot be read, and nothing else: the
/// rule file is older than the index, so no walk reads it as a tracked file.
#[cfg(unix)]
fn locked_rule(name: &str, rule: &str, body: &str, tracked: bool) -> Option<(Scratch, Unreadable)> {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new(name);
    let path = scratch.root().join(rule);
    scratch.write(rule, body);
    scratch.write("sub/a.txt", "one\n");
    scratch.write("top.txt", "two\n");
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_modified(old))
        .expect("age the rule file");
    if tracked {
        scratch.commit_all("initial");
    } else {
        scratch.git(&["add", "sub/a.txt", "top.txt"]);
        scratch.git(&["commit", "-qm", "initial"]);
    }
    // The same bytes again: its stat moves, so the walk reads it, and with it
    // its folder's attributes.
    scratch.write("sub/a.txt", "one\n");
    scratch.write("top.txt", "two, longer\n");
    scratch.write("sub/x.log", "noise\n");
    scratch.write("new.txt", "new\n");
    let locked = Unreadable(vec![path]);
    std::fs::set_permissions(&locked.0[0], std::fs::Permissions::from_mode(0o000)).expect("chmod");
    if std::fs::read(&locked.0[0]).is_ok() {
        eprintln!("skipped: the file is still readable, as it is for root");
        return None;
    }
    Some((scratch, locked))
}

/// An unreadable `.gitignore` is named, as git warns of it.
#[cfg(unix)]
#[test]
fn unreadable_ignore_named() {
    for tracked in [false, true] {
        let Some((scratch, _locked)) = locked_rule(
            "core-unreadable-ignore",
            "sub/.gitignore",
            "*.log\n",
            tracked,
        ) else {
            return;
        };
        assert!(
            scratch.git(&["status", "--short"]).contains("sub/x.log"),
            "git reads the tree as if the file were absent"
        );
        let worktree = scratch.worktree();
        // The folders the index names are opened whatever the cap: the tree
        // search would stop at the root.
        worktree.cap_listing_search(1);
        let mut frame = worktree.frame();
        frame
            .advance()
            .expect("an unreadable .gitignore takes the frame down");
        assert!(
            frame.files().iter().any(|c| c.path == "top.txt"),
            "the tracked change is not listed"
        );
        assert_eq!(
            rule_names(&worktree),
            ["sub/.gitignore"],
            "the file is not named, tracked: {tracked}"
        );
        // Each retry walks untracked files again, which fails again.
        let searched = worktree.listing_searches();
        for round in 0..3 {
            scratch.write(&format!("written-{round}.txt"), "more\n");
            worktree.retry_untracked();
            frame
                .advance()
                .expect("an unreadable .gitignore takes the frame down");
        }
        assert_eq!(
            worktree.listing_searches(),
            searched,
            "ordinary writes searched again"
        );
    }
}

/// An unreadable `.gitattributes` is named, as git warns of it.
#[cfg(unix)]
#[test]
fn unreadable_attributes_named() {
    for tracked in [false, true] {
        let Some((scratch, locked)) = locked_rule(
            "core-unreadable-rules",
            "sub/.gitattributes",
            "*.txt text\n",
            tracked,
        ) else {
            return;
        };
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        let _ = frame.advance();
        assert_eq!(
            rule_names(&worktree),
            ["sub/.gitattributes"],
            "the file is not named, tracked: {tracked}"
        );
        // An agent's writes move entries on every walk and never change the
        // answer, and the search can read the whole tree.
        let searched = worktree.listing_searches();
        for round in 0..3 {
            scratch.write(&format!("written-{round}.txt"), "more\n");
            scratch.write("top.txt", format!("two, round {round}\n"));
            worktree.retry_untracked();
            let _ = frame.advance();
        }
        assert_eq!(
            worktree.listing_searches(),
            searched,
            "ordinary writes searched again"
        );
        // Readable again: the next walk after a retry names nothing.
        drop(locked);
        worktree.retry_untracked();
        frame
            .advance()
            .expect("a readable tree takes the frame down");
        assert!(
            worktree.unreadable_rules().is_empty(),
            "a file readable again is still named"
        );
    }
}

/// A rule file the search stops before finding is said to exist, not left
/// silent and not shown as if it were named.
#[cfg(unix)]
#[test]
fn unreadable_rule_past_cap() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("core-unreadable-rule-cap");
    scratch.write("top.txt", "two\n");
    scratch.commit_all("initial");
    scratch.write("top.txt", "two, longer\n");
    for folder in ["a", "b", "c"] {
        scratch.write(&format!("{folder}/new.txt"), "new\n");
    }
    // In a folder the index does not name, so only the tree search finds it.
    scratch.write("loose/.gitignore", "*.log\n");
    scratch.write("loose/x.log", "noise\n");
    let locked = Unreadable(vec![scratch.root().join("loose/.gitignore")]);
    std::fs::set_permissions(&locked.0[0], std::fs::Permissions::from_mode(0o000)).expect("chmod");
    if std::fs::read(&locked.0[0]).is_ok() {
        eprintln!("skipped: the file is still readable, as it is for root");
        return;
    }
    let worktree = scratch.worktree();
    worktree.cap_listing_search(1);
    let mut frame = worktree.frame();
    frame
        .advance()
        .expect("an unreadable .gitignore takes the frame down");
    assert!(
        worktree.unreadable_rules().is_empty(),
        "past the cap, a file was named"
    );
    assert!(
        worktree.rules_past_cap(),
        "a search stopped at its cap says nothing"
    );

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame
        .advance()
        .expect("an unreadable .gitignore takes the frame down");
    assert_eq!(rule_names(&worktree), ["loose/.gitignore"]);
    assert!(
        !worktree.rules_past_cap(),
        "a search that named the file says it stopped"
    );
}

/// The attributes file `core.attributesFile` names is named too.
#[cfg(unix)]
#[test]
fn unreadable_global_attributes() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("core-unreadable-global-attributes");
    scratch.write("sub/a.txt", "one\n");
    scratch.write("top.txt", "two\n");
    scratch.commit_all("initial");
    scratch.write("sub/a.txt", "one\n");
    scratch.write("top.txt", "two, longer\n");
    scratch.write("global.attributes", "*.txt text\n");
    let global = scratch.root().join("global.attributes");
    scratch.git(&["config", "core.attributesFile", &global.to_string_lossy()]);
    let locked = Unreadable(vec![scratch.root().join("global.attributes")]);
    std::fs::set_permissions(&locked.0[0], std::fs::Permissions::from_mode(0o000)).expect("chmod");
    if std::fs::read(&locked.0[0]).is_ok() {
        eprintln!("skipped: the file is still readable, as it is for root");
        return;
    }
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    if frame.advance().is_ok() {
        eprintln!("skipped: this gix reads past an unreadable global attributes file");
        return;
    }
    assert_eq!(rule_names(&worktree), ["global.attributes"]);
}

/// A rule file is named when a folder that cannot be entered fails the walk
/// first.
#[cfg(unix)]
#[test]
fn rule_beside_closed_folder() {
    use std::os::unix::fs::PermissionsExt;
    let Some((scratch, mut locked)) = locked_rule(
        "core-rule-closed-folder",
        "sub/.gitignore",
        "*.log\n",
        false,
    ) else {
        return;
    };
    scratch.write("closed/kept.txt", "kept\n");
    scratch.git(&["add", "closed/kept.txt"]);
    scratch.git(&["commit", "-qm", "closed"]);
    let closed = scratch.root().join("closed");
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    locked.0.push(closed);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame
        .advance()
        .expect("an unreadable .gitignore takes the frame down");
    assert_eq!(
        worktree.unreadable().to_vec(),
        ["closed"],
        "the folder is not named"
    );
    assert_eq!(
        rule_names(&worktree),
        ["sub/.gitignore"],
        "the folder hid the file"
    );
}

/// A rule file under a name that is not UTF-8 is searched for once.
#[cfg(target_os = "linux")]
#[test]
fn rule_under_raw_name() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("core-rule-raw-name");
    scratch.write("top.txt", "two\n");
    scratch.commit_all("initial");
    scratch.write("top.txt", "two, longer\n");
    let folder = scratch.root().join(std::ffi::OsStr::from_bytes(b"raw\xff"));
    std::fs::create_dir(&folder).expect("a raw name");
    std::fs::write(folder.join(".gitignore"), "*.log\n").expect("write");
    let locked = Unreadable(vec![folder.join(".gitignore")]);
    std::fs::set_permissions(&locked.0[0], std::fs::Permissions::from_mode(0o000)).expect("chmod");
    if std::fs::read(&locked.0[0]).is_ok() {
        eprintln!("skipped: the file is still readable, as it is for root");
        return;
    }
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame
        .advance()
        .expect("an unreadable .gitignore takes the frame down");
    assert_eq!(
        worktree.unreadable_rules().len(),
        1,
        "the file is not named"
    );
    let searched = worktree.listing_searches();
    for round in 0..3 {
        scratch.write(&format!("written-{round}.txt"), "more\n");
        worktree.retry_untracked();
        frame
            .advance()
            .expect("an unreadable .gitignore takes the frame down");
    }
    assert_eq!(
        worktree.listing_searches(),
        searched,
        "a raw name searched again"
    );
}

#[cfg(unix)]
/// The rule files the pane names.
fn rule_names(worktree: &vigia_core::Worktree) -> Vec<String> {
    worktree
        .unreadable_rules()
        .into_iter()
        .map(|rule| rule.name)
        .collect()
}

#[cfg(unix)]
/// The frame's paths, sorted.
fn listed(frame: &vigia_core::Frame<'_>) -> Vec<String> {
    let mut listed: Vec<String> = frame.files().iter().map(|c| c.path.clone()).collect();
    listed.sort_unstable();
    listed
}

#[cfg(unix)]
/// What `git status -u<untracked>` lists, sorted.
fn git_listing(scratch: &Scratch, untracked: &str) -> Vec<String> {
    let mut listed: Vec<String> = scratch
        .git(&["status", "--porcelain=v1", "-z", &format!("-u{untracked}")])
        .split('\0')
        .filter(|entry| entry.len() > 3)
        .map(|entry| entry[3..].to_owned())
        .collect();
    listed.sort_unstable();
    listed
}

/// An attributes file that cannot be read leaves its folder out, and the rest
/// of the tree lists as git lists it: the walk no longer reads the file.
#[cfg(unix)]
#[test]
fn attributes_folder_left_out() {
    for tracked in [false, true] {
        let Some((scratch, _locked)) = locked_rule(
            "core-attributes-left-out",
            "sub/.gitattributes",
            "*.txt text\n",
            tracked,
        ) else {
            return;
        };
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        frame
            .advance()
            .unwrap_or_else(|e| panic!("tracked {tracked}: the walk failed: {e}"));
        let git: Vec<String> = git_listing(&scratch, "all")
            .into_iter()
            .filter(|path| !path.starts_with("sub/"))
            .collect();
        assert_eq!(
            listed(&frame),
            git,
            "tracked {tracked}: not git's listing without sub/"
        );
        assert_eq!(
            worktree.unreadable_rules(),
            [UnreadableRule {
                name: "sub/.gitattributes".to_owned(),
                cost: RuleCost::Folder("sub".to_owned()),
            }],
            "tracked {tracked}: the file or its folder is not named"
        );
    }
}

/// An ignore file that cannot be read leaves no folder out: `gix-dir` still
/// reads it inside a folder an exclude pathspec leaves out. The tree lists its
/// tracked changes only. A gix that skips the file turns this red: list as git
/// lists, and drop the workaround.
#[cfg(unix)]
#[test]
fn ignore_folder_listed() {
    for tracked in [false, true] {
        let Some((scratch, _locked)) =
            locked_rule("core-ignore-listed", "sub/.gitignore", "*.log\n", tracked)
        else {
            return;
        };
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        frame
            .advance()
            .unwrap_or_else(|e| panic!("tracked {tracked}: the walk failed: {e}"));
        // Taken after the frame: `git status` refreshes the index.
        assert_eq!(
            listed(&frame),
            git_listing(&scratch, "no"),
            "tracked {tracked}: not git's tracked-only listing"
        );
        assert_eq!(
            worktree.unreadable_rules(),
            [UnreadableRule {
                name: "sub/.gitignore".to_owned(),
                cost: RuleCost::Untracked,
            }],
            "tracked {tracked}: the file or its cost is not named"
        );
    }
}

/// A rule file at the top cannot be left out with its folder: the pane names
/// it, as before.
#[cfg(unix)]
#[test]
fn root_rule_kept() {
    for (rule, cost) in [
        (".gitignore", RuleCost::Untracked),
        (".gitattributes", RuleCost::Denied),
    ] {
        let Some((scratch, _locked)) = locked_rule("core-root-rule", rule, "*.log\n", true) else {
            return;
        };
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        let walked = frame.advance();
        if rule == ".gitattributes" {
            assert!(
                walked.is_err(),
                "the walk read past an attributes file at the top"
            );
        } else {
            walked.expect("the tracked change still lists");
            assert!(
                frame.files().iter().any(|c| c.path == "top.txt"),
                "the tracked change is not listed"
            );
        }
        assert_eq!(
            worktree.unreadable_rules(),
            [UnreadableRule {
                name: rule.to_owned(),
                cost,
            }],
            "{rule}: not named with its cost"
        );
    }
}

/// Once an attributes file can be read, the next moved entry lists its folder
/// again, with no restart.
#[cfg(unix)]
#[test]
fn rule_folder_back() {
    let Some((scratch, locked)) =
        locked_rule("core-rule-back", "sub/.gitattributes", "*.log\n", true)
    else {
        return;
    };
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("the walk failed");
    assert!(
        matches!(
            worktree.unreadable_rules().as_slice(),
            [UnreadableRule {
                cost: RuleCost::Folder(_),
                ..
            }]
        ),
        "nothing was left out"
    );
    drop(locked);
    scratch.write("sub/b.txt", "inside\n");
    worktree.retry_untracked();
    frame.advance().expect("a readable tree failed");
    let git = git_listing(&scratch, "all");
    assert!(
        git.contains(&"sub/b.txt".to_owned()),
        "the fixture wrote nothing in sub/"
    );
    assert_eq!(listed(&frame), git, "the listing is not git's");
    assert!(worktree.unreadable_rules().is_empty(), "still named");
}

/// An unreadable `core.excludesFile` or `info/exclude` fails the whole walk,
/// and is named.
#[cfg(unix)]
#[test]
fn global_ignore_named() {
    use std::os::unix::fs::PermissionsExt;
    for configured in [true, false] {
        let scratch = Scratch::new("core-global-ignore");
        scratch.write("top.txt", "two\n");
        scratch.commit_all("initial");
        scratch.write("top.txt", "two, longer\n");
        scratch.write("new.txt", "new\n");
        let (global, name) = if configured {
            let global = scratch.root().join("global.ignore");
            scratch.git(&["config", "core.excludesFile", &global.to_string_lossy()]);
            (global, "global.ignore")
        } else {
            (
                scratch.root().join(".git/info/exclude"),
                ".git/info/exclude",
            )
        };
        std::fs::create_dir_all(global.parent().expect("a folder")).expect("mkdir");
        std::fs::write(&global, "*.log\n").expect("write");
        let locked = Unreadable(vec![global]);
        std::fs::set_permissions(&locked.0[0], std::fs::Permissions::from_mode(0o000))
            .expect("chmod");
        if std::fs::read(&locked.0[0]).is_ok() {
            eprintln!("skipped: the file is still readable, as it is for root");
            return;
        }
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        if frame.advance().is_ok() {
            eprintln!("skipped: this gix reads past an unreadable {name}");
            continue;
        }
        assert_eq!(
            worktree.unreadable_rules(),
            [UnreadableRule {
                name: name.to_owned(),
                cost: RuleCost::Denied,
            }],
            "{name}"
        );
    }
}

/// A folder's attributes file does not say its folder is left out when the
/// walk still fails on one at the top.
#[cfg(unix)]
#[test]
fn attributes_folder_and_top() {
    use std::os::unix::fs::PermissionsExt;
    let Some((scratch, mut locked)) = locked_rule(
        "core-attributes-and-top",
        "sub/.gitattributes",
        "*.txt text\n",
        true,
    ) else {
        return;
    };
    let top = scratch.root().join(".gitattributes");
    std::fs::write(&top, "*.md text\n").expect("write");
    // Its committed bytes again: the walk compares it, and reads the top file.
    scratch.write("top.txt", "two\n");
    std::fs::set_permissions(&top, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    locked.0.push(top);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    assert!(
        frame.advance().is_err(),
        "the walk read past the top attributes file"
    );
    let rule = |name: &str| UnreadableRule {
        name: name.to_owned(),
        cost: RuleCost::Denied,
    };
    assert_eq!(
        worktree.unreadable_rules(),
        [rule(".gitattributes"), rule("sub/.gitattributes")]
    );
}

/// A folder's attributes file stops claiming its folder once a search runs
/// and the walk still fails.
#[cfg(unix)]
#[test]
fn left_out_then_top() {
    use std::os::unix::fs::PermissionsExt;
    let Some((scratch, mut locked)) = locked_rule(
        "core-left-out-then-top",
        "sub/.gitattributes",
        "*.txt text\n",
        true,
    ) else {
        return;
    };
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("the folder is left out");
    assert!(matches!(
        worktree.unreadable_rules().as_slice(),
        [UnreadableRule {
            cost: RuleCost::Folder(_),
            ..
        }]
    ));
    let top = scratch.root().join(".gitattributes");
    std::fs::write(&top, "*.md text\n").expect("write");
    std::fs::set_permissions(&top, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    locked.0.push(top);
    scratch.write("top.txt", "two\n");
    worktree.retry_untracked();
    assert!(
        frame.advance().is_err(),
        "the walk read past the top attributes file"
    );
    assert!(
        worktree
            .unreadable_rules()
            .iter()
            .all(|rule| rule.cost == RuleCost::Denied),
        "a folder is claimed while the walk fails: {:?}",
        worktree.unreadable_rules()
    );
}

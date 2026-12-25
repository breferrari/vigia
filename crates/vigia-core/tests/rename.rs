//! A removal and an addition `gix` left unpaired, paired as a rename by git's rule. Spec §11.1.

mod support;

use std::time::{Duration, SystemTime};

use support::{Scratch, changes_sorted, noise, refactor_files, tail_changed};
use vigia_core::{ChangeKind, ChangeOptions, FileChange, Frame, Origin, Standing, pair_score};

/// Files by path.
type Files = Vec<(String, Vec<u8>)>;

/// `list` with each path borrowed.
fn refs(list: &[(String, Vec<u8>)]) -> Vec<(&str, Vec<u8>)> {
    list.iter().map(|(p, b)| (p.as_str(), b.clone())).collect()
}

/// A repository holding `files` committed, then each removed and its
/// replacement written, unstaged.
fn moved(name: &str, files: &[(&str, Vec<u8>)], written: &[(&str, Vec<u8>)]) -> Scratch {
    let scratch = Scratch::new(name);
    for (path, bytes) in files {
        scratch.write(path, bytes);
    }
    scratch.commit_all("initial");
    for (path, _) in files {
        std::fs::remove_file(scratch.path_of(path)).expect("remove");
    }
    for (path, bytes) in written {
        scratch.write(path, bytes);
    }
    scratch
}

/// [`moved`] for a fixture of thousands of files.
fn moved_large(name: &str, files: &[(&str, Vec<u8>)], written: &[(&str, Vec<u8>)]) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.commit_unwritten(files.iter().map(|(path, bytes)| (*path, bytes.as_slice())));
    for (path, bytes) in written {
        scratch.write(path, bytes);
    }
    scratch
}

fn kind_of<'a>(changes: &'a [FileChange], path: &str) -> &'a ChangeKind {
    &changes
        .iter()
        .find(|change| change.path == path)
        .unwrap_or_else(|| panic!("{path} is not listed: {changes:?}"))
        .kind
}

fn renamed(from: &str) -> ChangeKind {
    ChangeKind::Renamed {
        from: from.to_owned(),
    }
}

#[test]
fn binary_rename_best_match() {
    let old = noise(1, 20_000);
    let scratch = moved(
        "rename-best",
        &[("a.bin", old.clone())],
        &[
            ("b.bin", tail_changed(&old, 0.1)),
            ("c.bin", tail_changed(&old, 0.3)),
        ],
    );
    let changes = changes_sorted(&scratch.worktree());
    assert_eq!(kind_of(&changes, "b.bin"), &renamed("a.bin"));
    assert_eq!(kind_of(&changes, "c.bin"), &ChangeKind::Added);
}

#[test]
fn binary_rename_tie_same_name() {
    let old = noise(2, 20_000);
    let new = tail_changed(&old, 0.1);
    let scratch = moved(
        "rename-tie",
        &[("one/x.bin", old)],
        &[("two/w.bin", new.clone()), ("two/x.bin", new)],
    );
    let changes = changes_sorted(&scratch.worktree());
    assert_eq!(kind_of(&changes, "two/x.bin"), &renamed("one/x.bin"));
    assert_eq!(kind_of(&changes, "two/w.bin"), &ChangeKind::Added);
}

#[test]
fn binary_rename_size_gate() {
    // Most of the old bytes kept, in a file more than twice the size.
    let old = noise(3, 10_000);
    let new = [old.clone(), noise(4, 11_000)].concat();
    let scratch = moved("rename-size", &[("a.bin", old)], &[("b.bin", new)]);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    // Not read at all: the sizes decide first.
    assert_eq!(scored(&mut frame), 0, "a pair the sizes rule out was read");
    assert_eq!(kind_of(frame.files(), "a.bin"), &ChangeKind::Removed);
    assert_eq!(kind_of(frame.files(), "b.bin"), &ChangeKind::Added);
}

#[test]
fn binary_rename_below_half() {
    let old = noise(5, 20_000);
    let scratch = moved(
        "rename-below",
        &[("a.bin", old.clone())],
        &[("b.bin", tail_changed(&old, 0.6))],
    );
    let changes = changes_sorted(&scratch.worktree());
    assert_eq!(kind_of(&changes, "b.bin"), &ChangeKind::Added);
}

#[test]
fn binary_rename_score() {
    // Git's numbers: identical is all of 60,000, and the share kept scales it.
    let old = noise(6, 64 * 1000);
    assert_eq!(pair_score(&old, &old), 60_000);
    let score = pair_score(&old, &tail_changed(&old, 0.25));
    assert!((44_000..=46_000).contains(&score), "{score}");
    assert_eq!(pair_score(b"text\n", b"text, more\n"), 0, "text is gix's");
}

/// Advance `frame` and say how many candidate bytes it scored.
fn scored(frame: &mut Frame<'_>) -> u64 {
    let before = frame.stats().paired_bytes;
    frame.advance().expect("advance");
    frame.stats().paired_bytes - before
}

#[test]
fn binary_rename_cached() {
    let old = noise(7, 20_000);
    let scratch = moved(
        "rename-cached",
        &[("a.bin", old.clone())],
        &[("b.bin", tail_changed(&old, 0.1))],
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    assert!(scored(&mut frame) > 0, "the first frame scored nothing");
    assert_eq!(scored(&mut frame), 0, "a quiet frame scored again");
    assert_eq!(kind_of(frame.files(), "b.bin"), &renamed("a.bin"));
}

#[test]
fn binary_rename_over_frame_budget() {
    // Six pairs of 50 KB, and every removal weighed against every addition:
    // far past one frame's 256 KiB.
    let olds: Vec<Vec<u8>> = (0..6).map(|n| noise(10 + n, 50_000)).collect();
    let files: Vec<(String, Vec<u8>)> = olds
        .iter()
        .enumerate()
        .map(|(n, bytes)| (format!("old{n}.bin"), bytes.clone()))
        .collect();
    let written: Vec<(String, Vec<u8>)> = olds
        .iter()
        .enumerate()
        .map(|(n, bytes)| (format!("new{n}.bin"), tail_changed(bytes, 0.1)))
        .collect();
    let scratch = moved("rename-budget", &refs(&files), &refs(&written));
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let mut frames = 0;
    loop {
        let bytes = scored(&mut frame);
        assert!(bytes <= 256 * 1024, "a frame scored {bytes} bytes");
        frames += 1;
        if frame.unscored_pairs().is_empty() {
            break;
        }
        assert!(frames < 100, "the pairs never finished");
    }
    assert!(frames > 1, "one frame scored every pair");
    for n in 0..6 {
        assert_eq!(
            kind_of(frame.files(), &format!("new{n}.bin")),
            &renamed(&format!("old{n}.bin"))
        );
    }
}

#[test]
fn binary_rename_large_on_worker() {
    let old = noise(20, 2 * 1024 * 1024);
    let scratch = moved(
        "rename-large",
        &[("a.bin", old.clone())],
        &[("b.bin", tail_changed(&old, 0.1))],
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    assert_eq!(
        scored(&mut frame),
        0,
        "a 4 MiB pair was scored on the frame"
    );
    assert_eq!(kind_of(frame.files(), "a.bin"), &ChangeKind::Removed);
    assert_eq!(kind_of(frame.files(), "b.bin"), &ChangeKind::Added);
    // What the picture worker does: read both sides, score, hand it back.
    let pending = frame.unscored_pairs();
    assert_eq!(pending.len(), 1, "{pending:?}");
    let candidate = &pending[0];
    let old = candidate
        .sides
        .before
        .as_ref()
        .and_then(|s| s.read())
        .expect("old");
    let new = candidate
        .sides
        .after
        .as_ref()
        .and_then(|s| s.read())
        .expect("new");
    frame.learn_pair(candidate.key, pair_score(&old, &new));
    frame.advance().expect("advance");
    assert_eq!(kind_of(frame.files(), "b.bin"), &renamed("a.bin"));
    assert!(frame.unscored_pairs().is_empty());
}

#[test]
fn binary_rename_smallest_first() {
    // Two small pairs and one large one, more than a frame together: the
    // small ones are scored first.
    let small: Vec<Vec<u8>> = (0..2).map(|n| noise(30 + n, 20_000)).collect();
    // The large pair fits a frame alone, and not beside the small ones.
    let large = noise(40, 100_000);
    let scratch = moved(
        "rename-smallest",
        &[
            ("s0.bin", small[0].clone()),
            ("s1.bin", small[1].clone()),
            ("l.bin", large.clone()),
        ],
        &[
            ("t0.bin", tail_changed(&small[0], 0.1)),
            ("t1.bin", tail_changed(&small[1], 0.1)),
            ("m.bin", tail_changed(&large, 0.1)),
        ],
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    assert_eq!(kind_of(frame.files(), "t0.bin"), &renamed("s0.bin"));
    assert_eq!(kind_of(frame.files(), "t1.bin"), &renamed("s1.bin"));
}

/// What `git diff --cached -M --name-status` says about the index, as
/// (status, path) pairs, with a rename's score dropped.
fn git_staged(scratch: &Scratch) -> Vec<(String, String)> {
    name_status(&scratch.git(&["diff", "--cached", "-M", "--name-status", "-z"]))
}

/// `--name-status -z` output as sorted (status, path) pairs, a rename's
/// score dropped and its source folded into the status.
fn name_status(out: &str) -> Vec<(String, String)> {
    let mut fields = out.split('\0').filter(|field| !field.is_empty());
    let mut found = Vec::new();
    while let Some(status) = fields.next() {
        let letter = status[..1].to_owned();
        if letter == "R" {
            let from = fields.next().expect("a source");
            let to = fields.next().expect("a destination");
            found.push((format!("R {from}"), to.to_owned()));
        } else {
            found.push((letter, fields.next().expect("a path").to_owned()));
        }
    }
    found.sort();
    found
}

/// The staged run's changes.
fn staged(scratch: &Scratch) -> Vec<FileChange> {
    let worktree = scratch.worktree();
    worktree
        .changes_of(Origin::Staged, ChangeOptions::default())
        .expect("a walk")
        .collect::<Result<_, _>>()
        .expect("every change")
}

#[test]
fn text_rename_long_lines() {
    // Long lines each changed at the end: git's chunks end every 64 bytes, so
    // most of each line is kept, where gix's line diff keeps none.
    let line = |n: usize, tail: &str| format!("{}{n:04}{tail}\n", "x".repeat(200));
    let old: String = (0..100).map(|n| line(n, "old")).collect();
    let new: String = (0..100).map(|n| line(n, "new")).collect();
    let scratch = moved(
        "rename-text",
        &[("a.txt", old.into_bytes())],
        &[("b.txt", new.into_bytes())],
    );
    scratch.git(&["add", "-A"]);
    assert_eq!(
        git_staged(&scratch),
        [("R a.txt".to_owned(), "b.txt".to_owned())],
        "the fixture is wrong"
    );
    assert_eq!(kind_of(&staged(&scratch), "b.txt"), &renamed("a.txt"));
}

#[test]
fn text_rename_reordered() {
    // Eight of twelve lines kept in another order: git counts them wherever
    // they are; a line diff counts most as removed.
    let lines: Vec<String> = (0..12)
        .map(|n| format!("line {n} of the original\n"))
        .collect();
    let old: String = lines.concat();
    let mut kept: Vec<String> = lines[..8].to_vec();
    kept.reverse();
    let new: String = kept.concat() + &(0..4).map(|n| format!("fresh {n}\n")).collect::<String>();
    let scratch = moved(
        "rename-reordered",
        &[("a.txt", old.into_bytes())],
        &[("new.txt", new.into_bytes())],
    );
    scratch.git(&["add", "-A"]);
    assert_eq!(
        git_staged(&scratch),
        [("R a.txt".to_owned(), "new.txt".to_owned())],
        "the fixture is wrong"
    );
    assert_eq!(kind_of(&staged(&scratch), "new.txt"), &renamed("a.txt"));
}

#[test]
fn text_rename_diff_unset() {
    // A side whose attributes unset `diff` is binary to git, and git still
    // scores the pair.
    let lines: Vec<String> = (0..12).map(|n| format!("note {n}\n")).collect();
    let mut kept: Vec<String> = lines[..9].to_vec();
    kept.reverse();
    let scratch = moved(
        "rename-diff-unset",
        &[("d.md", lines.concat().into_bytes())],
        &[("new.txt", (kept.concat() + "added\n").into_bytes())],
    );
    scratch.write(".gitattributes", "*.md -diff\n");
    scratch.git(&["add", "-A"]);
    assert!(
        git_staged(&scratch).contains(&("R d.md".to_owned(), "new.txt".to_owned())),
        "the fixture is wrong: {:?}",
        git_staged(&scratch)
    );
    assert_eq!(kind_of(&staged(&scratch), "new.txt"), &renamed("d.md"));
}

#[test]
fn text_rename_basename_first() {
    // The same file name on both sides pairs first when it scores past git's
    // basename bar, though another addition scores higher.
    let lines: Vec<String> = (0..20)
        .map(|n| format!("entry {n} with some text\n"))
        .collect();
    let old = lines.concat();
    // Reversed, so gix's line diff leaves both to vigia.
    let reversed = |kept: usize| lines[..kept].iter().rev().cloned().collect::<String>();
    let near = reversed(17) + "x\ny\nz\n";
    let closer = reversed(19) + "w\n";
    let scratch = moved(
        "rename-basename",
        &[("d0/notes.txt", old.into_bytes())],
        &[
            ("d1/notes.txt", near.into_bytes()),
            ("d1/other.txt", closer.into_bytes()),
        ],
    );
    scratch.git(&["add", "-A"]);
    assert!(
        git_staged(&scratch).contains(&("R d0/notes.txt".to_owned(), "d1/notes.txt".to_owned())),
        "the fixture is wrong: {:?}",
        git_staged(&scratch)
    );
    assert_eq!(
        kind_of(&staged(&scratch), "d1/notes.txt"),
        &renamed("d0/notes.txt")
    );
}

#[test]
fn text_rename_basename_bar() {
    // The same file name below git's basename bar earns no preference, so the
    // better match elsewhere wins.
    let lines: Vec<String> = (0..20)
        .map(|n| format!("entry {n} with some text\n"))
        .collect();
    let reversed = |kept: usize| lines[..kept].iter().rev().cloned().collect::<String>();
    let same_name = reversed(12) + &(0..8).map(|n| format!("new {n}\n")).collect::<String>();
    let elsewhere = reversed(18) + "a\nb\n";
    let scratch = moved(
        "rename-basename-bar",
        &[("d0/notes.txt", lines.concat().into_bytes())],
        &[
            ("d1/notes.txt", same_name.into_bytes()),
            ("d1/other.txt", elsewhere.into_bytes()),
        ],
    );
    scratch.git(&["add", "-A"]);
    assert!(
        git_staged(&scratch).contains(&("R d0/notes.txt".to_owned(), "d1/other.txt".to_owned())),
        "the fixture is wrong: {:?}",
        git_staged(&scratch)
    );
    assert_eq!(
        kind_of(&staged(&scratch), "d1/other.txt"),
        &renamed("d0/notes.txt")
    );
}

#[test]
fn binary_rename_old_side_binary() {
    // Binary only before: one NUL at its start, which the new side drops.
    let mut old: Vec<u8> = noise(50, 20_000)
        .into_iter()
        .map(|byte| byte.max(1))
        .collect();
    old[0] = 0;
    let new = old[1..].to_vec();
    let scratch = moved("rename-old-binary", &[("a.dat", old)], &[("b.dat", new)]);
    let changes = changes_sorted(&scratch.worktree());
    assert_eq!(kind_of(&changes, "b.dat"), &renamed("a.dat"));
}

#[test]
fn rename_limit_product() {
    // Git's limit is removals times additions: two removals and 1,001
    // additions are inside it, so the move is paired, as git pairs it.
    let old = noise(60, 20_000);
    let mut files = vec![("a.bin", old.clone()), ("gone.txt", b"gone\n".to_vec())];
    files.sort();
    let names: Vec<String> = (0..1000).map(|n| format!("new/{n:04}.txt")).collect();
    let mut written: Vec<(&str, Vec<u8>)> = names
        .iter()
        .map(|name| (name.as_str(), format!("{name}\n").into_bytes()))
        .collect();
    written.push(("b.bin", tail_changed(&old, 0.1)));
    let scratch = moved("rename-limit", &files, &written);
    assert!(
        git_unstaged(&scratch).contains(&("R a.bin".to_owned(), "b.bin".to_owned())),
        "the fixture is wrong"
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..3 {
        frame.advance().expect("advance");
    }
    assert_eq!(kind_of(frame.files(), "b.bin"), &renamed("a.bin"));
}

#[test]
fn rename_limit_past() {
    // Past 1,000 times 1,000 nothing is weighed, as git weighs nothing: not
    // a side is sized, so the first frame says what every later one would.
    let files: Vec<(String, Vec<u8>)> = (0..1001)
        .map(|n| {
            (
                format!("old/o{n:04}.txt"),
                format!("old {n}\n").into_bytes(),
            )
        })
        .collect();
    let written: Vec<(String, Vec<u8>)> = (0..1001)
        .map(|n| {
            (
                format!("new/n{n:04}.txt"),
                format!("new {n}\n").into_bytes(),
            )
        })
        .collect();
    let scratch = moved_large("rename-limit-past", &refs(&files), &refs(&written));
    let git = git_unstaged(&scratch);
    assert!(
        !git.iter().any(|(status, _)| status.starts_with('R')),
        "the fixture is wrong: git paired {git:?}"
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    assert_eq!(
        scored(&mut frame),
        0,
        "a walk past the limit weighed a pair"
    );
    assert!(
        frame.unscored_pairs().is_empty(),
        "a walk past the limit listed a pair"
    );
    assert_eq!(
        frame.stats().side_reads,
        0,
        "a walk past the limit sized a side"
    );
}

#[test]
fn full_record_makes_room() {
    let old = noise(82, 200_000);
    let scratch = moved(
        "rename-room",
        &[("a.bin", old.clone())],
        &[("b.bin", tail_changed(&old, 0.1))],
    );
    let worktree = scratch.worktree();
    worktree.keep_pairs(4096);
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    // Past the frame's budget, the pair waits for the worker.
    let key = frame.unscored_pairs().first().expect("listed").key;
    for n in 0..4096u64 {
        frame.learn_pair((u64::MAX - n, n), 0);
    }
    // The record is full of scores filed this frame, so a.bin's has no room.
    frame.learn_pair(key, 60_000);
    frame.advance().expect("advance");
    assert_eq!(kind_of(frame.files(), "b.bin"), &ChangeKind::Added);
    assert_eq!(frame.pair_epoch(), 0, "a current score was evicted");
    assert_eq!(
        frame.settles_in(SystemTime::now()),
        Some(Duration::ZERO),
        "the pair waits for room and no frame comes to make it"
    );
    assert!(
        frame.pairs_unlisted(),
        "the worker's next answer would not walk again"
    );
    // A frame later the fillers are stale, and the pair is asked for again.
    frame.advance().expect("advance");
    assert_eq!(frame.pair_epoch(), 1);
    let listed: Vec<_> = frame.unscored_pairs().iter().map(|c| c.key).collect();
    assert_eq!(listed, [key]);
    frame.learn_pair(key, 60_000);
    frame.advance().expect("advance");
    assert_eq!(kind_of(frame.files(), "b.bin"), &renamed("a.bin"));
    // Full again, of scores a frame older than the walk, one makes room.
    for n in 0..4095u64 {
        frame.learn_pair((n, u64::MAX - n), 0);
    }
    frame.advance().expect("advance");
    assert_eq!(frame.pair_epoch(), 1);
    assert_eq!(
        frame.settles_in(SystemTime::now()),
        None,
        "no pair waits for room, and a frame was asked for"
    );
    frame.learn_pair((u64::MAX, u64::MAX), 0);
    assert_eq!(
        frame.pair_epoch(),
        2,
        "a score past a record of stale ones did not take one's place"
    );
}

#[test]
fn listed_taken_once() {
    let olds: Vec<(String, Vec<u8>)> = (0..2)
        .map(|n| (format!("old/{n}.bin"), noise(700 + n, 300_000)))
        .collect();
    let news: Vec<(String, Vec<u8>)> = (0..2)
        .map(|n| (format!("new/{n}.bin"), noise(800 + n, 300_000)))
        .collect();
    let scratch = moved("rename-taken-once", &refs(&olds), &refs(&news));
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let listed: Vec<_> = frame.unscored_pairs().iter().map(|c| c.key).collect();
    assert_eq!(listed.len(), 4, "the fixture is wrong");
    let taken = |frame: &vigia_core::Frame<'_>| -> Vec<_> {
        frame.take_unscored().iter().map(|c| c.key).collect()
    };
    frame.learn_pair(listed[0], 0);
    assert_eq!(
        taken(&frame),
        listed[1..],
        "a pair scored since was handed out"
    );
    assert!(
        taken(&frame).is_empty(),
        "one walk's pairs were handed out twice"
    );
    frame.advance().expect("advance");
    assert_eq!(
        taken(&frame),
        listed[1..],
        "a walk did not list what has no score"
    );
}

#[test]
fn binary_rename_charged_once() {
    // Each side is read whole once to score it: the frame pays for each side
    // once.
    let mut old: Vec<u8> = noise(70, 100_000)
        .into_iter()
        .map(|byte| byte.max(1))
        .collect();
    old[0] = 0;
    let new = old[1..].to_vec();
    let total = (old.len() + new.len()) as u64;
    let scratch = moved("rename-once", &[("a.bin", old)], &[("b.bin", new)]);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    assert_eq!(scored(&mut frame), total);
    assert_eq!(kind_of(frame.files(), "b.bin"), &renamed("a.bin"));
}

#[test]
fn binary_rename_small_before_text() {
    // Two large text pairs come first in the walk, and the small binary pair
    // is still paid for first.
    let text = |n: u8| -> Vec<u8> {
        (0..100_000u32)
            .map(|at| b'a' + ((at + u32::from(n)) % 26) as u8)
            .collect()
    };
    // The text removals' reads, 200 KB, would leave too little for it.
    let small = noise(80, 30_000);
    let scratch = moved(
        "rename-small-first",
        &[
            ("a1.txt", text(1)),
            ("a2.txt", text(2)),
            ("z.bin", small.clone()),
        ],
        &[
            ("b1.txt", text(3)),
            ("b2.txt", text(4)),
            ("y.bin", tail_changed(&small, 0.1)),
        ],
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    assert_eq!(kind_of(frame.files(), "y.bin"), &renamed("z.bin"));
}

#[test]
fn staged_count_own_budget() {
    // A burst the frame spends its budget on, unstaged, beside three staged
    // binary renames the staged count weighs on a budget of its own.
    let scratch = Scratch::new("rename-staged-count");
    let olds: Vec<Vec<u8>> = (0..40).map(|n| noise(600 + n, 2_000)).collect();
    for (n, old) in olds.iter().enumerate() {
        scratch.write(&format!("old/{n:02}.bin"), old);
    }
    let staged: Vec<Vec<u8>> = (0..3).map(|n| noise(700 + n, 3_000)).collect();
    for (n, old) in staged.iter().enumerate() {
        scratch.write(&format!("s/{n}.bin"), old);
    }
    scratch.commit_all("initial");
    for (n, old) in staged.iter().enumerate() {
        std::fs::remove_file(scratch.path_of(&format!("s/{n}.bin"))).expect("remove");
        scratch.write(&format!("t/{n}.bin"), tail_changed(old, 0.1));
    }
    scratch.git(&["add", "-A", "s", "t"]);
    for (n, old) in olds.iter().enumerate() {
        std::fs::remove_file(scratch.path_of(&format!("old/{n:02}.bin"))).expect("remove");
        scratch.write(&format!("new/{n:02}.bin"), tail_changed(old, 0.1));
    }
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..10 {
        frame.advance().expect("advance");
        if frame.settles_in(std::time::SystemTime::now()).is_none() {
            break;
        }
    }
    let listed = frame.unscored_pairs().len();
    let counted = worktree
        .count_of(vigia_core::Origin::Staged, None)
        .expect("count");
    assert_eq!(counted.shown, 3, "the staged renames counted unpaired");
    assert_eq!(
        frame.unscored_pairs().len(),
        listed,
        "the count changed the frame's list"
    );
}

#[test]
fn text_rename_crlf_diff_unset() {
    // Git keeps the CR of a CRLF on a side whose attributes unset `diff`, and
    // drops it on a text side, so the two sides' chunks differ.
    let lines: Vec<String> = (0..12).map(|n| format!("line {n}\r\n")).collect();
    let mut changed = lines.clone();
    changed[5] = "changed\r\n".to_owned();
    let scratch = moved(
        "rename-crlf-unset",
        &[("d.md", lines.concat().into_bytes())],
        &[("new.txt", changed.concat().into_bytes())],
    );
    scratch.write(".gitattributes", "*.md -diff\n");
    scratch.git(&["add", "-A"]);
    let git = git_staged(&scratch);
    let paired = git.contains(&("R d.md".to_owned(), "new.txt".to_owned()));
    let ours = kind_of(&staged(&scratch), "new.txt").clone();
    assert_eq!(
        ours == renamed("d.md"),
        paired,
        "git {} the pair ({git:?}) and this reported {ours:?}",
        if paired { "paired" } else { "did not pair" }
    );
}

/// What git says about the worktree against the index, renames included:
/// everything staged into a scratch index, diffed against the real one's tree.
fn git_unstaged(scratch: &Scratch) -> Vec<(String, String)> {
    let dir = scratch.path_of("");
    let tree = scratch.git(&["write-tree"]);
    let index = scratch.index_copy();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&dir)
            .env("GIT_INDEX_FILE", &index)
            .output()
            .expect("git runs");
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    git(&["add", "-A"]);
    let out = git(&[
        "diff-index",
        "--cached",
        "-M",
        "--name-status",
        "-z",
        tree.trim(),
    ]);
    name_status(&out)
}

#[test]
fn four_candidates_per_addition() {
    // Git weighs only an addition's four best removals. Every addition's best
    // four here are r1 to r4, so r5, a fair match for all of them, pairs with
    // none.
    let base = noise(90, 4_000);
    let head_changed = |share: f64| {
        let mut out = base.clone();
        let to = (out.len() as f64 * share) as usize;
        for byte in &mut out[..to] {
            *byte ^= 0x3c;
        }
        out
    };
    let removals: Vec<(String, Vec<u8>)> = (1..=4)
        .map(|i| {
            (
                format!("r{i}.bin"),
                tail_changed(&base, 0.005 * f64::from(i)),
            )
        })
        .chain([("r5.bin".to_owned(), tail_changed(&base, 0.4))])
        .collect();
    let additions: Vec<(String, Vec<u8>)> = (1..=5)
        .map(|j| (format!("a{j}.bin"), head_changed(0.004 * f64::from(j))))
        .collect();
    let scratch = moved("rename-four", &refs(&removals), &refs(&additions));
    let git = git_unstaged(&scratch);
    assert!(
        git.contains(&("D".to_owned(), "r5.bin".to_owned()))
            && git
                .iter()
                .filter(|(status, _)| status.starts_with('R'))
                .count()
                == 4,
        "the fixture is wrong: {git:?}"
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..4 {
        frame.advance().expect("advance");
    }
    assert!(
        !frame
            .files()
            .iter()
            .any(|change| change.kind == renamed("r5.bin")),
        "r5.bin paired where git leaves it, in {:?}",
        frame.files()
    );
}

#[test]
fn text_rename_autocrlf() {
    // With autocrlf, a worktree file's CRs are not what git scores: it reads
    // the file as it would store it. Near git's threshold they decide the pair.
    let lines: Vec<String> = (0..20).map(|n| format!("row {n:02} x\n")).collect();
    let kept: String = lines[..11].iter().rev().cloned().collect();
    let new: String = kept + &(0..9).map(|n| format!("added {n} y\n")).collect::<String>();
    let scratch = Scratch::new("rename-autocrlf");
    scratch.git(&["config", "core.autocrlf", "true"]);
    scratch.write("a.txt", lines.concat());
    scratch.commit_all("initial");
    std::fs::remove_file(scratch.path_of("a.txt")).expect("remove");
    scratch.write("b.txt", new.replace('\n', "\r\n"));
    let git = git_unstaged(&scratch);
    let paired = git.contains(&("R a.txt".to_owned(), "b.txt".to_owned()));
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..3 {
        frame.advance().expect("advance");
    }
    let ours = kind_of(frame.files(), "b.txt").clone();
    assert!(
        paired,
        "the fixture is wrong: git does not pair it: {git:?}"
    );
    assert_eq!(ours, renamed("a.txt"));
}

#[cfg(unix)]
#[test]
fn symlink_never_renamed() {
    // Git scores regular files only, so a symlink removed beside a file
    // holding much the same text as its target is no rename.
    let target: String = (0..20).map(|n| format!("segment{n:02}/")).collect();
    let scratch = Scratch::new("rename-symlink");
    std::os::unix::fs::symlink(&target, scratch.path_of("link")).expect("symlink");
    scratch.commit_all("initial");
    std::fs::remove_file(scratch.path_of("link")).expect("remove");
    scratch.write("plain.txt", format!("{target}x"));
    let git = git_unstaged(&scratch);
    assert!(
        git.contains(&("D".to_owned(), "link".to_owned())),
        "the fixture is wrong: {git:?}"
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..3 {
        frame.advance().expect("advance");
    }
    assert_eq!(kind_of(frame.files(), "plain.txt"), &ChangeKind::Added);
    scratch.git(&["add", "-A"]);
    assert_eq!(kind_of(&staged(&scratch), "plain.txt"), &ChangeKind::Added);
}

#[cfg(unix)]
#[test]
fn executable_rename() {
    // An executable is a regular file to git, so one moved and edited pairs,
    // in either run.
    use std::os::unix::fs::PermissionsExt;
    let old = noise(91, 4_000);
    let scratch = Scratch::new("rename-executable");
    let executable = |path: &str, bytes: &[u8]| {
        scratch.write(path, bytes);
        std::fs::set_permissions(
            scratch.path_of(path),
            std::fs::Permissions::from_mode(0o755),
        )
        .expect("chmod");
    };
    executable("old/tool.bin", &old);
    scratch.commit_all("initial");
    std::fs::remove_file(scratch.path_of("old/tool.bin")).expect("remove");
    executable("new/tool.bin", &tail_changed(&old, 0.1));
    let moved = ("R old/tool.bin".to_owned(), "new/tool.bin".to_owned());
    assert!(
        git_unstaged(&scratch).contains(&moved),
        "the fixture is wrong: {:?}",
        git_unstaged(&scratch)
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    assert_eq!(
        kind_of(frame.files(), "new/tool.bin"),
        &renamed("old/tool.bin")
    );
    scratch.git(&["add", "-A"]);
    assert_eq!(
        kind_of(&staged(&scratch), "new/tool.bin"),
        &renamed("old/tool.bin")
    );
}

#[test]
fn basename_before_cap() {
    // Git pairs a shared file name before it keeps an addition's four best
    // removals, so x.bin pairs by name though four others score higher.
    let new = noise(92, 4_000);
    let removals: Vec<(String, Vec<u8>)> = (1..=4)
        .map(|i| (format!("r{i}.bin"), tail_changed(&new, 0.01 * f64::from(i))))
        .chain([("d0/x.bin".to_owned(), tail_changed(&new, 0.15))])
        .collect();
    let scratch = moved(
        "rename-basename-cap",
        &refs(&removals),
        &[("d1/x.bin", new)],
    );
    let by_name = ("R d0/x.bin".to_owned(), "d1/x.bin".to_owned());
    assert!(
        git_unstaged(&scratch).contains(&by_name),
        "the fixture is wrong: {:?}",
        git_unstaged(&scratch)
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..3 {
        frame.advance().expect("advance");
    }
    assert_eq!(kind_of(frame.files(), "d1/x.bin"), &renamed("d0/x.bin"));
}

#[test]
fn basename_past_limit() {
    // Git pairs a shared file name before it applies its limit. Past it
    // still at 1,001 times 1,000, the shared name pairs and nothing else is
    // weighed.
    let shared = noise(93, 4_000);
    let files: Vec<(String, Vec<u8>)> = (0..1001)
        .map(|n| {
            (
                format!("old/o{n:04}.txt"),
                format!("old {n}\n").into_bytes(),
            )
        })
        .chain([("old/shared.bin".to_owned(), shared.clone())])
        .collect();
    let written: Vec<(String, Vec<u8>)> = (0..1000)
        .map(|n| {
            (
                format!("new/n{n:04}.txt"),
                format!("new {n}\n").into_bytes(),
            )
        })
        .chain([("new/shared.bin".to_owned(), tail_changed(&shared, 0.1))])
        .collect();
    let scratch = moved_large("rename-basename-limit", &refs(&files), &refs(&written));
    let by_name = ("R old/shared.bin".to_owned(), "new/shared.bin".to_owned());
    assert!(
        git_unstaged(&scratch).contains(&by_name),
        "the fixture is wrong"
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    assert_eq!(
        kind_of(frame.files(), "new/shared.bin"),
        &renamed("old/shared.bin")
    );
}

#[cfg(unix)]
#[test]
fn symlink_names_count() {
    // A symlink is never scored, but its file name still counts, so x.bin is
    // no shared name and the best score pairs instead.
    let new = noise(94, 4_000);
    let scratch = Scratch::new("rename-symlink-name");
    scratch.write("d0/x.bin", tail_changed(&new, 0.15));
    scratch.write("r.bin", tail_changed(&new, 0.02));
    std::fs::create_dir_all(scratch.path_of("l")).expect("mkdir");
    std::os::unix::fs::symlink("elsewhere", scratch.path_of("l/x.bin")).expect("symlink");
    scratch.commit_all("initial");
    for path in ["d0/x.bin", "r.bin", "l/x.bin"] {
        std::fs::remove_file(scratch.path_of(path)).expect("remove");
    }
    scratch.write("d1/x.bin", &new);
    let best = ("R r.bin".to_owned(), "d1/x.bin".to_owned());
    assert!(
        git_unstaged(&scratch).contains(&best),
        "the fixture is wrong: {:?}",
        git_unstaged(&scratch)
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..3 {
        frame.advance().expect("advance");
    }
    assert_eq!(kind_of(frame.files(), "d1/x.bin"), &renamed("r.bin"));
}

#[test]
fn limit_after_basename() {
    // Git counts its limit after the file-name pass, so one shared name
    // brings 1,001 by 1,000 within it and m.bin pairs with k.bin. The files
    // are small so git's own matrix is cheap, and the worker's list is
    // answered each frame, as the pane's worker answers it.
    let text = |tag: &str, n: usize| format!("{tag} {n}\n").repeat(60).into_bytes();
    let shared = noise(95, 4_000);
    // Lined, so the edit changes one chunk of five, and the cheapest pair.
    let m: Vec<u8> = noise(96, 100)
        .into_iter()
        .enumerate()
        .map(|(at, byte)| if at % 20 == 19 { b'\n' } else { byte })
        .collect();
    let files: Vec<(String, Vec<u8>)> = (0..999)
        .map(|n| (format!("old/o{n:04}.txt"), text("old", n)))
        .chain([
            ("old/shared.bin".to_owned(), shared.clone()),
            ("old/m.bin".to_owned(), m.clone()),
        ])
        .collect();
    let written: Vec<(String, Vec<u8>)> = (0..998)
        .map(|n| (format!("new/n{n:04}.txt"), text("new", n)))
        .chain([
            ("new/shared.bin".to_owned(), tail_changed(&shared, 0.1)),
            ("new/k.bin".to_owned(), tail_changed(&m, 0.1)),
        ])
        .collect();
    let scratch = moved_large("rename-limit-after", &refs(&files), &refs(&written));
    let found = ("R old/m.bin".to_owned(), "new/k.bin".to_owned());
    assert!(
        git_unstaged(&scratch).contains(&found),
        "the fixture is wrong: {:?}",
        git_unstaged(&scratch)
            .iter()
            .filter(|(status, _)| status.starts_with('R'))
            .collect::<Vec<_>>()
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..10 {
        frame.advance().expect("advance");
        if kind_of(frame.files(), "new/k.bin") == &renamed("old/m.bin") {
            return;
        }
        for candidate in frame.unscored_pairs() {
            frame.learn_pair(candidate.key, vigia_core::candidate_score(&candidate));
        }
    }
    panic!(
        "k.bin never paired: {:?}",
        kind_of(frame.files(), "new/k.bin")
    );
}

/// The next of a fixed run of numbers under `below`.
fn draw(state: &mut u64, below: usize) -> usize {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    (*state % below as u64) as usize
}

/// The renames of `removed` and `added` by spec §11.1's rule, every pair
/// scored and nothing kept, as (from, to), sorted.
fn ruled(removed: &Files, added: &Files) -> Vec<(String, String)> {
    let name = |path: &str| path.rsplit('/').next().expect("a name").to_owned();
    let holding = |side: &Files, of: &str| side.iter().filter(|(p, _)| name(p) == of).count();
    let mut left: (Vec<_>, Vec<_>) = (removed.iter().collect(), added.iter().collect());
    let mut pairs = Vec::new();
    for from in removed {
        let of = name(&from.0);
        if holding(removed, &of) != 1 || holding(added, &of) != 1 {
            continue;
        }
        let to = added.iter().find(|to| name(&to.0) == of).expect("counted");
        if pair_score(&from.1, &to.1) >= 45_000 {
            left.0.retain(|side| side.0 != from.0);
            left.1.retain(|side| side.0 != to.0);
            pairs.push((from.0.clone(), to.0.clone()));
        }
    }
    let mut ranked = Vec::new();
    for to in &left.1 {
        // An empty slot ranks under any score, a pair whose sizes git does not
        // score is not offered unless it shares the name.
        let mut slots: [(i64, &str); 4] = [(-1, ""); 4];
        for from in &left.0 {
            let same = name(&from.0) == name(&to.0);
            let (small, large) = (from.1.len().min(to.1.len()), from.1.len().max(to.1.len()));
            if small * 2 < large && !same {
                continue;
            }
            let rank = pair_score(&from.1, &to.1) as i64 * 2 + i64::from(same);
            let lowest = slots.iter().map(|slot| slot.0).min().expect("four");
            if lowest < rank {
                let at = slots.iter().position(|slot| slot.0 == lowest);
                slots[at.expect("the lowest")] = (rank, from.0.as_str());
            }
        }
        ranked.extend(slots.map(|(rank, from)| (rank, from, to.0.as_str())));
    }
    ranked.sort_by_key(|&(rank, ..)| std::cmp::Reverse(rank));
    let mut used = std::collections::HashSet::new();
    for (_, from, to) in ranked.into_iter().filter(|pair| pair.0 >= 60_000) {
        if !used.contains(from) && !used.contains(to) {
            used.extend([from, to]);
            pairs.push((from.to_owned(), to.to_owned()));
        }
    }
    pairs.sort();
    pairs
}

/// The renames of `changes`, as [`ruled`] gives them.
fn renames_of(changes: &[FileChange]) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = changes
        .iter()
        .filter_map(|change| match &change.kind {
            ChangeKind::Renamed { from } => Some((from.clone(), change.path.clone())),
            _ => None,
        })
        .collect();
    pairs.sort();
    pairs
}

/// Moves of files cut from few lines, so many are the same, many score the same
/// and many share a name, pair by the rule: in a settled frame, whatever the
/// frame scored itself and whatever it left to the worker, and in a library
/// walk. Where every size fits every other, they are git's pairs too.
#[test]
fn random_moves() {
    let mut paired = 0;
    for seed in 1..=16u64 {
        let state = &mut (seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        // Even seeds hold sizes git scores against each other.
        let even = seed % 2 == 0;
        let (lines, names) = (3 + draw(state, 8), 4 + draw(state, 60));
        let mut side = |folder: &str, last: &str| -> Files {
            let mut files: Files = (0..12 + draw(state, 28))
                .map(|n| {
                    let count = if even {
                        8 + draw(state, 6)
                    } else {
                        draw(state, 24)
                    };
                    let mut body: String = (0..count)
                        .map(|_| format!("line {:013}\n", draw(state, lines)))
                        .collect();
                    // No addition holds a removal's bytes, which pair first.
                    body.push_str(last);
                    let path = format!("{folder}{n:02}/f{}.txt", draw(state, names));
                    (path, body.into_bytes())
                })
                .collect();
            // A fifth of them hold another's bytes.
            for _ in 0..files.len() / 5 {
                let (from, to) = (draw(state, files.len()), draw(state, files.len()));
                files[to].1 = files[from].1.clone();
            }
            files
        };
        let (removed, added) = (side("a", "old\n"), side("b", "new\n"));
        let scratch = moved(
            &format!("rename-random-{seed}"),
            &refs(&removed),
            &refs(&added),
        );
        let want = ruled(&removed, &added);
        if even {
            let git: Vec<(String, String)> = git_unstaged(&scratch)
                .into_iter()
                .filter_map(|(status, to)| Some((status.strip_prefix("R ")?.to_owned(), to)))
                .collect();
            let mut git = git;
            git.sort();
            assert_eq!(git, want, "seed {seed}: the rule here is not git's");
        }
        let worktree = scratch.worktree();
        let listed: Vec<FileChange> = worktree
            .changes()
            .expect("walk")
            .map(|change| change.expect("change"))
            .collect();
        assert_eq!(renames_of(&listed), want, "seed {seed}: a library walk");
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        frame.hand_sides(true);
        let mut settled = false;
        for _ in 0..20 {
            frame.advance().expect("advance");
            let rest = frame.take_rest().expect("a rest");
            frame.learn_sides(rest.size_sides());
            let asked: Vec<_> = frame
                .unscored_pairs()
                .into_iter()
                .chain((0..rest.len()).map(|at| rest.candidate(at).expect("a pair")))
                .collect();
            let mut keys = std::collections::HashSet::new();
            for candidate in &asked {
                assert!(keys.insert(candidate.key), "seed {seed}: a pair sent twice");
                frame.learn_pair(candidate.key, vigia_core::candidate_score(candidate));
            }
            if asked.is_empty() && !rest.has_sides() {
                settled = true;
                break;
            }
        }
        assert!(settled, "seed {seed}: pairs are still asked for");
        assert_eq!(renames_of(frame.files()), want, "seed {seed}: a frame");
        paired += want.len();
    }
    assert!(paired > 100, "{paired} pairs: the fixtures are too unlike");
}

#[test]
fn tie_to_same_name() {
    // Two removals score the same against x.bin, under the file-name bar, and
    // the one of the same name pairs, though the other comes first.
    let old = noise(97, 4_000);
    let scratch = moved(
        "rename-tie",
        &[("a/y.bin", old.clone()), ("b/x.bin", old.clone())],
        &[("c/x.bin", tail_changed(&old, 0.35))],
    );
    let named = ("R b/x.bin".to_owned(), "c/x.bin".to_owned());
    assert!(
        git_unstaged(&scratch).contains(&named),
        "the fixture is wrong: {:?}",
        git_unstaged(&scratch)
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..3 {
        frame.advance().expect("advance");
    }
    assert_eq!(kind_of(frame.files(), "c/x.bin"), &renamed("b/x.bin"));
}

#[test]
fn record_keeps_current_pairs() {
    // A full record of scores for files long gone must not stop a fresh
    // rename from being scored. 4,096 fills it without the restart a 4,097th
    // learned score would trigger.
    let old = noise(81, 20_000);
    let scratch = moved(
        "rename-stale-record",
        &[("a.bin", old.clone())],
        &[("b.bin", tail_changed(&old, 0.1))],
    );
    let worktree = scratch.worktree();
    worktree.keep_pairs(4096);
    let mut frame = worktree.frame();
    for n in 0..4096u64 {
        frame.learn_pair((u64::MAX - n, n), 0);
    }
    // Filed at frame 0, they last the first frame, which asks for the next.
    frame.advance().expect("advance");
    assert_eq!(
        frame.settles_in(SystemTime::now()),
        Some(Duration::ZERO),
        "the pair waits for room and no frame comes to make it"
    );
    frame.advance().expect("advance");
    assert_eq!(kind_of(frame.files(), "b.bin"), &renamed("a.bin"));
    assert_eq!(
        frame.pair_epoch(),
        1,
        "the stale scores went without starting the record again, so the worker \
         would never ask again for a dropped pair"
    );
    // Full again beside that score, the record keeps it.
    let scored = frame.stats().pairs_scored;
    for n in 0..4095u64 {
        frame.learn_pair((n, u64::MAX - n), 0);
    }
    frame.advance().expect("advance");
    assert_eq!(kind_of(frame.files(), "b.bin"), &renamed("a.bin"));
    assert_eq!(
        frame.stats().pairs_scored,
        scored,
        "a full record dropped a score the last frame asked about"
    );
}

#[test]
fn record_over_cap() {
    // 65 by 65 binaries is 4,225 live pairs, more than the record holds. Once
    // it is full of them it must drop none, or the worker scores them again,
    // whether it answers before the next frame or after it.
    for late in [false, true] {
        let olds: Vec<(String, Vec<u8>)> = (0..65)
            .map(|n| (format!("old/{n:02}.bin"), noise(300 + n, 1_000)))
            .collect();
        let news: Vec<(String, Vec<u8>)> = (0..65)
            .map(|n| (format!("new/{n:02}.bin"), noise(400 + n, 1_000)))
            .collect();
        let scratch = moved(
            &format!("rename-over-cap-{late}"),
            &refs(&olds),
            &refs(&news),
        );
        let worktree = scratch.worktree();
        worktree.keep_pairs(4096);
        let mut frame = worktree.frame();
        let (mut quiet, mut asked, mut learned) = (0, Vec::new(), 0);
        for _ in 0..200 {
            frame.advance().expect("advance");
            let listed = frame.unscored_pairs();
            let answered = if late {
                std::mem::replace(&mut asked, listed)
            } else {
                listed
            };
            learned += answered.len() as u64;
            for candidate in answered {
                frame.learn_pair(candidate.key, 0);
            }
            if frame.unscored_pairs().is_empty() && asked.is_empty() {
                quiet += 1;
                if quiet == 5 {
                    break;
                }
                continue;
            }
            quiet = 0;
        }
        assert_eq!(
            quiet, 5,
            "late {late}: the frames never stopped listing pairs"
        );
        let scored = frame.stats().pairs_scored;
        assert!(
            learned + scored >= 4096,
            "late {late}: the record stopped at {} scores",
            learned + scored
        );
        for _ in 0..5 {
            frame.advance().expect("advance");
        }
        assert_eq!(
            frame.settles_in(SystemTime::now()),
            None,
            "late {late}: a record of live pairs asked for a frame"
        );
        assert_eq!(
            frame.pair_epoch(),
            0,
            "late {late}: a record of live pairs dropped some, so the worker scores them again"
        );
        assert_eq!(
            frame.stats().pairs_scored,
            scored,
            "late {late}: a full record scored again"
        );
    }
}

#[test]
fn listed_room_no_wake() {
    // Short of full, a record whose room is held by pairs listed for the
    // worker waits for its answers, not for a frame that could drop nothing.
    let olds: Vec<(String, Vec<u8>)> = (0..15)
        .map(|n| (format!("old/{n:02}.bin"), noise(500 + n, 300_000)))
        .collect();
    let news: Vec<(String, Vec<u8>)> = (0..15)
        .map(|n| (format!("new/{n:02}.bin"), noise(600 + n, 300_000)))
        .collect();
    let scratch = moved("rename-listed-room", &refs(&olds), &refs(&news));
    let worktree = scratch.worktree();
    worktree.keep_pairs(4096);
    let mut frame = worktree.frame();
    for n in 0..3900u64 {
        frame.learn_pair((u64::MAX - n, n), 0);
    }
    frame.advance().expect("advance");
    assert_eq!(frame.unscored_pairs().len(), 196, "the fixture is wrong");
    assert!(
        frame.pairs_unlisted(),
        "the worker's answers would not walk again"
    );
    assert_eq!(
        frame.settles_in(SystemTime::now()),
        None,
        "a frame that can make no room was asked for"
    );
}

#[test]
fn candidate_slots() {
    // Git offers each addition every removal in order and keeps four slots,
    // a better one taking the first worst slot. s1 to s4 tie for y.bin and
    // s5 takes s1's slot, so once x.bin has s5, y.bin pairs with s2.
    let lined = |seed: u64, len: usize| -> Vec<u8> {
        noise(seed, len)
            .into_iter()
            .enumerate()
            .map(|(at, byte)| if at % 40 == 39 { b'\n' } else { byte })
            .collect()
    };
    let (p, q, r, u, v) = (
        lined(101, 3_600),
        lined(102, 400),
        lined(103, 400),
        lined(104, 1_600),
        lined(105, 1_800),
    );
    let x = [&p[..], &q].concat();
    let s5 = [&p[..], &r].concat();
    let y = [&p[..2_400], &u].concat();
    let w = [&u[..], &p[..600], &v].concat();
    let removals: Vec<(String, Vec<u8>)> = (1..=4)
        .map(|n| (format!("s{n}.bin"), w.clone()))
        .chain([("s5.bin".to_owned(), s5)])
        .collect();
    let scratch = moved(
        "rename-slots",
        &refs(&removals),
        &[("x.bin", x), ("y.bin", y)],
    );
    let git = git_unstaged(&scratch);
    assert!(
        git.contains(&("R s5.bin".to_owned(), "x.bin".to_owned()))
            && git.contains(&("R s2.bin".to_owned(), "y.bin".to_owned())),
        "the fixture is wrong: {git:?}"
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..4 {
        frame.advance().expect("advance");
    }
    assert_eq!(kind_of(frame.files(), "x.bin"), &renamed("s5.bin"));
    assert_eq!(kind_of(frame.files(), "y.bin"), &renamed("s2.bin"));
}

#[test]
fn intent_to_add_rename() {
    // `git add -N` leaves a file an addition to `git diff`, which pairs it.
    let old = noise(106, 4_000);
    let scratch = moved(
        "rename-intent",
        &[("a.bin", old.clone())],
        &[("b.bin", tail_changed(&old, 0.1))],
    );
    scratch.git(&["add", "-N", "b.bin"]);
    let git = scratch.git(&["diff", "-M", "--name-status"]);
    assert!(git.starts_with("R"), "the fixture is wrong: {git}");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..3 {
        frame.advance().expect("advance");
    }
    assert_eq!(kind_of(frame.files(), "b.bin"), &renamed("a.bin"));
}

#[test]
fn candidate_slot_ties() {
    // A tie never takes a slot, and the pairs keep git's slot order: with
    // five equal removals y.bin pairs with s1, and when s1 scores a little
    // lower, s5 takes its slot and pairs ahead of s2.
    let lined = |seed: u64, len: usize| -> Vec<u8> {
        noise(seed, len)
            .into_iter()
            .enumerate()
            .map(|(at, byte)| if at % 40 == 39 { b'\n' } else { byte })
            .collect()
    };
    let (p, u, v) = (lined(111, 2_400), lined(112, 1_600), lined(113, 1_920));
    let y = [&p[..], &u].concat();
    let equal = [&u[..], &p[..600], &v[..1_800]].concat();
    let lower = [&u[..], &p[..480], &v].concat();
    // A removal of the same name too small to score holds the first slot at
    // 0, and s5 takes it.
    let tiny = noise(114, 100);
    for (case, first, paired) in [
        ("equal", ("s1.bin", equal.clone()), "s1.bin"),
        ("lower", ("s1.bin", lower), "s5.bin"),
        ("named", ("a/y.bin", tiny), "s5.bin"),
    ] {
        let removals: Vec<(String, Vec<u8>)> = [(first.0.to_owned(), first.1)]
            .into_iter()
            .chain((2..=5).map(|n| (format!("s{n}.bin"), equal.clone())))
            .collect();
        let scratch = moved(
            &format!("rename-slot-{case}"),
            &refs(&removals),
            &[("y.bin", y.clone())],
        );
        let want = (format!("R {paired}"), "y.bin".to_owned());
        let git = git_unstaged(&scratch);
        assert!(git.contains(&want), "{case}: the fixture is wrong: {git:?}");
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        for _ in 0..4 {
            frame.advance().expect("advance");
        }
        assert_eq!(kind_of(frame.files(), "y.bin"), &renamed(paired), "{case}");
    }
}

#[test]
fn candidate_slot_name() {
    // Four removals of other names fill y.bin's slots at one score, and a
    // fifth at the same score but y.bin's name ranks higher and takes the
    // first slot, so it pairs.
    let lined = |seed: u64, len: usize| -> Vec<u8> {
        noise(seed, len)
            .into_iter()
            .enumerate()
            .map(|(at, byte)| if at % 40 == 39 { b'\n' } else { byte })
            .collect()
    };
    let (p, u, v) = (lined(121, 2_400), lined(122, 1_600), lined(123, 1_800));
    let y = [&p[..], &u].concat();
    let equal = [&u[..], &p[..600], &v].concat();
    let removals: Vec<(String, Vec<u8>)> = (1..=4)
        .map(|n| (format!("s{n}.bin"), equal.clone()))
        .chain([("z/y.bin".to_owned(), equal.clone())])
        .collect();
    let scratch = moved("rename-slot-name", &refs(&removals), &[("y.bin", y)]);
    let git = git_unstaged(&scratch);
    assert!(
        git.contains(&("R z/y.bin".to_owned(), "y.bin".to_owned())),
        "the fixture is wrong: {git:?}"
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..4 {
        frame.advance().expect("advance");
    }
    assert_eq!(kind_of(frame.files(), "y.bin"), &renamed("z/y.bin"));
}

/// [`moved`] with `*.png` under git-lfs; `None` where it is not installed.
fn lfs_moved(
    name: &str,
    files: &[(&str, Vec<u8>)],
    written: &[(&str, Vec<u8>)],
) -> Option<Scratch> {
    let installed = std::process::Command::new("git")
        .args(["lfs", "version"])
        .output()
        .is_ok_and(|out| out.status.success());
    if !installed {
        assert!(std::env::var_os("CI").is_none(), "git-lfs is missing on CI");
        eprintln!("skipped: git-lfs is not installed");
        return None;
    }
    let scratch = Scratch::new(name);
    scratch.git(&["lfs", "install", "--local"]);
    scratch.write(
        ".gitattributes",
        "*.png filter=lfs diff=lfs merge=lfs -text\n",
    );
    for (path, bytes) in files {
        scratch.write(path, bytes);
    }
    scratch.commit_all("initial");
    for (path, _) in files {
        std::fs::remove_file(scratch.path_of(path)).expect("remove");
    }
    for (path, bytes) in written {
        scratch.write(path, bytes);
    }
    Some(scratch)
}

/// The kind of `path` after a few frames, unstaged, then staged, each
/// checked against `git`'s entry for it.
fn lfs_kinds(scratch: &Scratch, path: &str, git: (&str, &str)) -> (ChangeKind, ChangeKind) {
    let entry = (git.0.to_owned(), git.1.to_owned());
    assert!(
        git_unstaged(scratch).contains(&entry),
        "the fixture is wrong: {:?}",
        git_unstaged(scratch)
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..3 {
        frame.advance().expect("advance");
    }
    let unstaged = kind_of(frame.files(), path).clone();
    scratch.git(&["add", "-A"]);
    assert!(
        git_staged(scratch).contains(&entry),
        "the fixture is wrong staged: {:?}",
        git_staged(scratch)
    );
    (unstaged, kind_of(&staged(scratch), path).clone())
}

#[test]
fn lfs_rename_unchanged() {
    // Git scores the pointers it stores, so an LFS file moved unchanged is
    // a rename in both runs.
    let old = noise(130, 300_000);
    let Some(scratch) = lfs_moved(
        "rename-lfs-same",
        &[("a.png", old.clone())],
        &[("b.png", old)],
    ) else {
        return;
    };
    assert_eq!(
        lfs_kinds(&scratch, "b.png", ("R a.png", "b.png")),
        (renamed("a.png"), renamed("a.png"))
    );
}

#[test]
fn lfs_rename_edited() {
    // Two pointers to different objects score under git's bar, so an LFS file
    // moved and edited is no rename, under its own name or another.
    let old = noise(131, 300_000);
    for (case, from, to) in [
        ("other", "a.png", "b.png"),
        ("same", "d0/x.png", "d1/x.png"),
    ] {
        let Some(scratch) = lfs_moved(
            &format!("rename-lfs-edit-{case}"),
            &[(from, old.clone())],
            &[(to, tail_changed(&old, 0.01))],
        ) else {
            return;
        };
        assert_eq!(
            lfs_kinds(&scratch, to, ("A", to)),
            (ChangeKind::Added, ChangeKind::Added),
            "{case}"
        );
    }
}

#[test]
fn lfs_rename_past_budget() {
    // An LFS file past what a walk may compare goes to the worker, which pairs
    // it only when its bytes are the removed object, not when they are close.
    let old = noise(132, 17 * 1024 * 1024);
    for (case, new, git_pairs) in [
        ("same", old.clone(), true),
        ("edited", tail_changed(&old, 0.01), false),
    ] {
        let Some(scratch) = lfs_moved(
            &format!("rename-lfs-large-{case}"),
            &[("a.png", old.clone())],
            &[("b.png", new)],
        ) else {
            return;
        };
        let git = git_unstaged(&scratch);
        assert_eq!(
            git.contains(&("R a.png".to_owned(), "b.png".to_owned())),
            git_pairs,
            "{case}: the fixture is wrong: {git:?}"
        );
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        frame.advance().expect("advance");
        let pending = frame.unscored_pairs();
        assert_eq!(pending.len(), 1, "{case}: {pending:?}");
        assert!(
            pending[0].differ_score.is_some(),
            "{case}: listed as an ordinary pair"
        );
        frame.learn_pair(pending[0].key, vigia_core::candidate_score(&pending[0]));
        frame.advance().expect("advance");
        let want = if git_pairs {
            renamed("a.png")
        } else {
            ChangeKind::Added
        };
        assert_eq!(kind_of(frame.files(), "b.png"), &want, "{case}");
    }
}

#[test]
fn lfs_rename_grown() {
    // A file of another size than the stored pointer records is never the
    // object, so it costs no compare.
    let old = noise(133, 300_000);
    let mut grown = old.clone();
    grown.extend(noise(134, 1_000));
    let Some(scratch) = lfs_moved("rename-lfs-grown", &[("a.png", old)], &[("b.png", grown)])
    else {
        return;
    };
    let git = git_unstaged(&scratch);
    assert!(
        git.contains(&("A".to_owned(), "b.png".to_owned())),
        "the fixture is wrong: {git:?}"
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..3 {
        frame.advance().expect("advance");
    }
    assert_eq!(kind_of(frame.files(), "b.png"), &ChangeKind::Added);
    assert_eq!(
        worktree.lfs_compares(),
        0,
        "a compare ran for a size the pointer rules out"
    );
}

#[test]
fn lfs_rename_unfetched() {
    // An object not fetched cannot be compared, so the move shows as removed
    // and added until it is fetched, and then the move pairs.
    let old = noise(135, 300_000);
    let Some(scratch) = lfs_moved(
        "rename-lfs-unfetched",
        &[("a.png", old.clone())],
        &[("b.png", old)],
    ) else {
        return;
    };
    let objects = scratch.path_of(".git/lfs/objects");
    let away = scratch.path_of(".git/lfs/away");
    std::fs::rename(&objects, &away).expect("unfetch");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..3 {
        frame.advance().expect("advance");
    }
    assert_eq!(kind_of(frame.files(), "b.png"), &ChangeKind::Added);
    std::fs::rename(&away, &objects).expect("fetch");
    frame.advance().expect("advance");
    assert_eq!(kind_of(frame.files(), "b.png"), &renamed("a.png"));
}

#[test]
fn lfs_rename_pointer_worktree() {
    // A file that is its own pointer, as a clone that skipped the smudge
    // leaves it, is stored as it is: moved and added with `-N`, gix leaves it
    // unpaired, and git pairs it.
    let old = noise(136, 300_000);
    let Some(scratch) = lfs_moved("rename-lfs-pointer", &[("a.png", old)], &[]) else {
        return;
    };
    let pointer = scratch.git(&["show", "HEAD:a.png"]);
    assert!(pointer.starts_with("version https://git-lfs"), "{pointer}");
    scratch.write("b.png", pointer);
    scratch.git(&["add", "-N", "b.png"]);
    let git = scratch.git(&["diff", "-M", "--name-status"]);
    assert!(
        git.starts_with("R100\ta.png\tb.png"),
        "the fixture is wrong: {git}"
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..3 {
        frame.advance().expect("advance");
    }
    assert_eq!(kind_of(frame.files(), "b.png"), &renamed("a.png"));
}

#[test]
fn lfs_unfetched_quiet() {
    // Moves whose objects are not fetched are scored once and kept, so the
    // frames go quiet rather than score them again on every walk.
    let files: Vec<(String, Vec<u8>)> = (0..20)
        .map(|n| (format!("old/{n:02}.png"), noise(140 + n, 1_000)))
        .collect();
    let written: Vec<(String, Vec<u8>)> = files
        .iter()
        .map(|(path, bytes)| (path.replace("old/", "new/"), bytes.clone()))
        .collect();
    let Some(scratch) = lfs_moved("rename-lfs-unfetched-many", &refs(&files), &refs(&written))
    else {
        return;
    };
    std::fs::rename(
        scratch.path_of(".git/lfs/objects"),
        scratch.path_of(".git/lfs/away"),
    )
    .expect("unfetch");
    // Past the settle margin, so a wake is the rename pass's alone.
    let scratch = scratch.settled();
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for walks in 1.. {
        frame.advance().expect("advance");
        if frame.settles_in(std::time::SystemTime::now()).is_none() {
            break;
        }
        assert!(walks < 10, "still waking after {walks} walks");
    }
}

/// [`refactor_files`]'s move, unstaged.
fn refactor(name: &str, n: usize) -> Scratch {
    let (files, written) = refactor_files(n);
    moved(name, &refs(&files), &refs(&written))
}

#[test]
fn refactor_renames() {
    // A hundred similar files moved is ten thousand pairs to score, and every
    // move shows as a rename, as git shows it.
    let scratch = refactor("rename-refactor", 100);
    let git = git_unstaged(&scratch);
    let renames = git
        .iter()
        .filter(|(status, _)| status.starts_with('R'))
        .count();
    assert_eq!(renames, 100, "the fixture is wrong: {git:?}");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let mut scorer = vigia_core::Scorer::default();
    for _ in 0..80 {
        frame.advance().expect("advance");
        let listed = frame.unscored_pairs();
        if listed.is_empty() && frame.settles_in(std::time::SystemTime::now()).is_none() {
            break;
        }
        for candidate in listed {
            frame.learn_pair(candidate.key, scorer.score(&candidate));
        }
    }
    let shown = frame
        .files()
        .iter()
        .filter(|change| matches!(change.kind, ChangeKind::Renamed { .. }))
        .count();
    assert_eq!(shown, 100, "{shown} of 100 moves showed as renames");
}

/// The pairs a fresh frame of `scratch` lists for the worker.
fn listed(scratch: &Scratch) -> Vec<vigia_core::Candidate> {
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    frame.unscored_pairs()
}

/// The sides `pairs` name, by stamp.
fn sides_of(pairs: &[vigia_core::Candidate]) -> u64 {
    let mut stamps: Vec<u64> = pairs
        .iter()
        .flat_map(|pair| [pair.key.0, pair.key.1])
        .collect();
    stamps.sort_unstable();
    stamps.dedup();
    stamps.len() as u64
}

#[test]
fn scorer_reads_once() {
    let scratch = refactor("rename-scorer", 40);
    let pairs = listed(&scratch);
    let sides = sides_of(&pairs);
    assert!(
        pairs.len() as u64 > 2 * sides,
        "the fixture shares too few sides: {} pairs of {sides}",
        pairs.len()
    );
    let mut scorer = vigia_core::Scorer::default();
    for pair in &pairs {
        assert_eq!(
            scorer.score(pair),
            vigia_core::candidate_score(pair),
            "{:?} scored differently beside others",
            pair.sides
        );
    }
    assert_eq!(scorer.reads(), sides, "a side was read twice");
}

#[test]
fn scorer_sources_differ() {
    // Two repositories in turn, each read from its own.
    let pairs = [43, 44].map(|seed| {
        let old = noise(seed, 300 * 1024);
        let new = tail_changed(&old, 0.1);
        let scratch = moved(
            &format!("rename-scorer-{seed}"),
            &[("a.bin", old)],
            &[("b.bin", new)],
        );
        let pair = listed(&scratch).pop().expect("a pair for the worker");
        (scratch, pair)
    });
    let mut scorer = vigia_core::Scorer::default();
    for (_, pair) in pairs.iter().chain(&pairs) {
        assert!(scorer.score(pair) > 30_000, "{:?} was not read", pair.sides);
    }
    assert_eq!(scorer.reads(), 4, "a side was read twice");
}

#[test]
fn scorer_later_object() {
    // The repository was opened before the object was written and packed.
    let file = |seed| noise(seed, 300 * 1024);
    let scratch = moved(
        "rename-scorer-later",
        &[("a.bin", file(45))],
        &[("b.bin", tail_changed(&file(45), 0.1))],
    );
    let mut scorer = vigia_core::Scorer::default();
    let first = listed(&scratch).pop().expect("a pair for the worker");
    assert!(scorer.score(&first) > 30_000);
    scratch.write("c.bin", file(46));
    scratch.commit_all("later");
    scratch.git(&["gc", "-q"]);
    std::fs::remove_file(scratch.path_of("c.bin")).expect("remove");
    scratch.write("d.bin", tail_changed(&file(46), 0.1));
    let later = listed(&scratch).pop().expect("a pair for the worker");
    assert!(scorer.score(&later) > 30_000, "{:?}", later.sides);
}

#[test]
fn scorer_unread_retried() {
    // A file that cannot be read when a pair is scored counts as 0 for that
    // pair and is read for the next one.
    let old = noise(42, 300 * 1024);
    let new = tail_changed(&old, 0.1);
    let scratch = moved(
        "rename-scorer-retry",
        &[("a.bin", old)],
        &[("b.bin", new.clone())],
    );
    let pair = listed(&scratch).pop().expect("a pair for the worker");
    let mut scorer = vigia_core::Scorer::default();
    std::fs::remove_file(scratch.path_of("b.bin")).expect("remove");
    assert_eq!(scorer.score(&pair), 0, "a file that is gone scored");
    scratch.write("b.bin", &new);
    assert!(scorer.score(&pair) > 30_000, "the file was not read again");
}

/// Two removals and one addition where git and `gix` choose differently:
/// `a.txt` is `x.txt`'s lines reversed, which git keeps whole and a line diff
/// barely, and `b.txt` is them in order with fifteen of forty changed.
fn rule_split(name: &str) -> Scratch {
    let lines: Vec<String> = (0..40)
        .map(|n| format!("entry {n:02} of the list, with some words\n"))
        .collect();
    let x = lines.concat();
    let a: String = lines.iter().rev().cloned().collect();
    let b: String = lines
        .iter()
        .enumerate()
        .map(|(n, line)| {
            if n % 8 < 3 {
                format!("changed {n:02}, other words here\n")
            } else {
                line.clone()
            }
        })
        .collect();
    moved(
        name,
        &[("a.txt", a.into_bytes()), ("b.txt", b.into_bytes())],
        &[("x.txt", x.into_bytes())],
    )
}

/// What git says one commit did, renames included.
fn git_commit(scratch: &Scratch) -> Vec<(String, String)> {
    name_status(&scratch.git(&["diff", "-M", "--name-status", "-z", "HEAD~1", "HEAD"]))
}

/// The commit at `HEAD`, alone.
fn head_only(scratch: &Scratch) -> vigia_core::Standing {
    let head = scratch.git(&["rev-parse", "HEAD"]);
    vigia_core::Standing::Only {
        at: gix::ObjectId::from_hex(head.trim().as_bytes()).expect("an id"),
        named: String::new(),
    }
}

/// The changes of the commit at `HEAD`, as the pane reads one commit alone.
fn committed(scratch: &Scratch) -> Vec<FileChange> {
    let worktree = scratch.worktree();
    worktree
        .changes_at(&head_only(scratch), ChangeOptions::default())
        .expect("a walk")
        .collect::<Result<_, _>>()
        .expect("every change")
}

#[test]
fn rename_rule_split() {
    // gix's line score would pair x.txt with b.txt; git's chunk score pairs
    // it with a.txt, in every run.
    let scratch = rule_split("rename-rule-split");
    let want = ("R a.txt".to_owned(), "x.txt".to_owned());
    let git = git_unstaged(&scratch);
    assert!(git.contains(&want), "the fixture is wrong: {git:?}");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..3 {
        frame.advance().expect("advance");
    }
    assert_eq!(
        kind_of(frame.files(), "x.txt"),
        &renamed("a.txt"),
        "unstaged"
    );
    scratch.git(&["add", "-A"]);
    assert!(
        git_staged(&scratch).contains(&want),
        "the fixture is wrong staged"
    );
    assert_eq!(
        kind_of(&staged(&scratch), "x.txt"),
        &renamed("a.txt"),
        "staged"
    );
    scratch.git(&["commit", "-q", "-m", "move"]);
    assert!(
        git_commit(&scratch).contains(&want),
        "the fixture is wrong committed"
    );
    assert_eq!(
        kind_of(&committed(&scratch), "x.txt"),
        &renamed("a.txt"),
        "committed"
    );
}

#[test]
fn exact_rename_by_gix() {
    // An unchanged move is gix's, found by identity with nothing scored, in
    // every run.
    let text: String = (0..40)
        .map(|n| format!("line {n} of a moved file\n"))
        .collect();
    let scratch = moved(
        "rename-exact",
        &[("a.txt", text.clone().into_bytes())],
        &[("moved/a.txt", text.into_bytes())],
    );
    let want = ("R a.txt".to_owned(), "moved/a.txt".to_owned());
    assert!(
        git_unstaged(&scratch).contains(&want),
        "the fixture is wrong"
    );
    let unscored = |frame: &Frame, run: &str| {
        assert_eq!(
            kind_of(frame.files(), "moved/a.txt"),
            &renamed("a.txt"),
            "{run}"
        );
        assert_eq!(
            frame.stats().pairs_scored,
            0,
            "{run}: an unchanged move was scored"
        );
        assert!(
            frame.unscored_pairs().is_empty(),
            "{run}: an unchanged move was listed"
        );
    };
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    unscored(&frame, "unstaged");
    scratch.git(&["add", "-A"]);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.show_staged(true);
    frame.advance().expect("advance");
    unscored(&frame, "staged");
    scratch.git(&["commit", "-q", "-m", "move"]);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.stand(head_only(&scratch));
    frame.advance().expect("advance");
    unscored(&frame, "committed");
}

#[test]
fn listing_ends() {
    // More deletions than the size record keeps, beside one addition, within
    // git's limit: a walk with no budget weighs them all and returns.
    let files: Vec<(String, Vec<u8>)> = (0..5_000)
        .map(|n| {
            (
                format!("old/{n:04}.txt"),
                format!("file {n}\n").into_bytes(),
            )
        })
        .collect();
    let scratch = moved_large(
        "rename-listing-ends",
        &refs(&files),
        &[("new.txt", b"an unrelated file\n".to_vec())],
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance_whole().expect("advance");
    assert_eq!(frame.files().len(), 5_001);
}

/// The listing full of large files that share a name: the frame still scores a
/// small move itself, and hands the thread the other pairs without the LFS
/// ones, which only a frame weighs.
#[test]
fn listing_full_of_large() {
    let large = noise(140, 140_000);
    let body = |n: usize| [format!("{n}\n").as_bytes(), &large].concat();
    let mut files: Files = (0..257)
        .map(|n| (format!("old/{n:03}.bin"), body(n)))
        .collect();
    let mut written: Files = (0..257)
        .map(|n| {
            (
                format!("new/{n:03}.bin"),
                [&body(n)[..], b"edited"].concat(),
            )
        })
        .collect();
    // More of these than one frame affords.
    for n in 0..12 {
        files.push((format!("old/i{n}.png"), noise(200 + n, 3_000)));
        written.push((format!("new/j{n}.png"), noise(300 + n, 3_000)));
    }
    // The next smallest, and more than one frame affords, so the frame stops
    // before the LFS pairs.
    for n in 0..20 {
        let lines = |tag: &str| format!("{tag} {n:02} of the lot\n").repeat(4).into_bytes();
        files.push((format!("old/t{n}.txt"), lines("ta")));
        written.push((format!("new/u{n}.txt"), lines("ub")));
    }
    // Smaller than all of those, so the first the frame weighs.
    let small: String = (0..10).map(|n| format!("ln {n}\n")).collect();
    files.push(("small.txt".to_owned(), small.clone().into_bytes()));
    written.push(("tiny.txt".to_owned(), small.replace('4', "x").into_bytes()));
    files.push(("one.bin".to_owned(), body(900)));
    written.push(("other.bin".to_owned(), [&body(900)[..], b"edited"].concat()));
    let Some(scratch) = lfs_moved("rename-listing-full", &refs(&files), &refs(&written)) else {
        return;
    };
    let worktree = scratch.worktree();
    worktree.keep_pairs(5_000);
    let mut frame = worktree.frame();
    frame.hand_sides(true);
    frame.advance().expect("advance");
    let sizes = frame.take_rest().expect("a rest").size_sides();
    frame.learn_sides(sizes);
    frame.advance().expect("advance");
    assert_eq!(frame.unscored_pairs().len(), 256, "the fixture is wrong");
    assert_eq!(
        kind_of(frame.files(), "tiny.txt"),
        &renamed("small.txt"),
        "a small move waits behind the large ones"
    );
    let rest = frame.take_rest().expect("a rest");
    let listed = frame.unscored_pairs();
    assert_eq!(
        frame.stats().pairs_scored as usize + listed.len() + rest.len(),
        5_000,
        "the pairs handed on do not fill the record's room"
    );
    let mut keys: std::collections::HashSet<_> = listed.iter().map(|pair| pair.key).collect();
    for at in 0..rest.len() {
        let candidate = rest.candidate(at).expect("a pair short of the length");
        assert!(keys.insert(candidate.key), "a listed pair was handed on");
        let after = format!("{:?}", candidate.sides.after);
        assert!(
            !after.contains(".png"),
            "an LFS pair was handed on: {after}"
        );
    }
}

#[cfg(unix)]
#[test]
fn lfs_unreadable_quiet() {
    // An LFS-cleaned file the pane can stat but not read, beside a removal: a
    // frame that keeps owing a wake for it walks flat out on an idle tree.
    use std::os::unix::fs::PermissionsExt;
    let Some(scratch) = lfs_moved(
        "rename-lfs-unreadable",
        &[("a.png", noise(7, 4_000))],
        &[("b.png", b"not a pointer, and small".to_vec())],
    ) else {
        return;
    };
    let path = scratch.path_of("b.png");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    if std::fs::read(&path).is_ok() {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        eprintln!("skipped: this user reads a file with no permissions");
        return;
    }
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut walks = 0;
    for _ in 0..20 {
        let now = std::time::SystemTime::now();
        if frame.settles_in(now).is_none() {
            break;
        }
        frame
            .advance_if_settled(now + Duration::from_secs(3))
            .expect("advance");
        walks += 1;
    }
    let owed = frame.settles_in(std::time::SystemTime::now());
    let at = frame
        .files()
        .iter()
        .position(|change| change.path == "b.png")
        .expect("b.png is listed");
    let unreadable = frame
        .diff(at)
        .map(|(_, diff)| diff.unreadable.clone())
        .expect("a diff");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    assert!(
        owed.is_none(),
        "after {walks} walks the frame still owes a wake in {owed:?}: an idle pane walks flat out"
    );
    assert!(
        unreadable.is_some(),
        "the file the pane cannot read draws no reason"
    );
}

#[cfg(unix)]
#[test]
fn lfs_read_retried() {
    // A pointer read that failed once is asked again: the file pairs when it can
    // be read, though its stamp has not moved.
    use std::os::unix::fs::PermissionsExt;
    let Some(scratch) = lfs_moved("rename-lfs-retried", &[("a.png", noise(137, 4_000))], &[])
    else {
        return;
    };
    let pointer = scratch.git(&["show", "HEAD:a.png"]);
    scratch.write("b.png", pointer);
    scratch.git(&["add", "-N", "b.png"]);
    let path = scratch.path_of("b.png");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    if std::fs::read(&path).is_ok() {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        eprintln!("skipped: this user reads a file with no permissions");
        return;
    }
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    for _ in 0..3 {
        frame.advance().expect("advance");
    }
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    frame.advance().expect("advance");
    assert_eq!(
        kind_of(frame.files(), "b.png"),
        &renamed("a.png"),
        "a failed read was kept as the file's answer"
    );
}

#[test]
fn library_walks_pair() {
    // A caller with no frame walks again and again: each walk pairs an edited move,
    // however much the walks before it read.
    let text: String = (0..2400)
        .map(|n| format!("line {n:05} of a file a library walks\n"))
        .collect();
    let scratch = moved(
        "rename-library-walks",
        &[("a.txt", text.clone().into_bytes())],
        &[],
    );
    let worktree = scratch.worktree();
    for edit in 1..6 {
        scratch.write(
            "moved/a.txt",
            text.replacen(&format!("line {edit:05}"), "line edited", 1),
        );
        let changes: Vec<FileChange> = worktree
            .changes()
            .expect("walk")
            .map(|change| change.expect("change"))
            .collect();
        assert_eq!(
            kind_of(&changes, "moved/a.txt"),
            &renamed("a.txt"),
            "walk {edit} left the move unpaired"
        );
    }
}

#[test]
fn library_pairs_large_move() {
    // A caller of the library has no worker, so a move past a frame's 256 KiB
    // is scored in its own walk, as the notes listing's is.
    let (text, edited) = support::large_text();
    let scratch = moved(
        "rename-library-large",
        &[("a.txt", text.into_bytes())],
        &[("moved/a.txt", edited.into_bytes())],
    );
    let worktree = scratch.worktree();
    assert_eq!(
        kind_of(&changes_sorted(&worktree), "moved/a.txt"),
        &renamed("a.txt"),
        "`changes` reported the large move as a removal and an addition"
    );
    // A fresh worktree each, so no call reuses a score another made.
    assert_eq!(
        scratch
            .worktree()
            .count_of(Origin::Unstaged, None)
            .expect("count")
            .shown,
        1,
        "`count_of` counted the large move as a removal and an addition"
    );
    let at = gix::ObjectId::from_hex(scratch.git(&["rev-parse", "HEAD"]).trim().as_bytes())
        .expect("an id");
    let since: Vec<FileChange> = scratch
        .worktree()
        .changes_at(
            &Standing::Since {
                at,
                named: "HEAD".to_owned(),
            },
            ChangeOptions::default(),
        )
        .expect("walk")
        .map(|change| change.expect("change"))
        .collect();
    assert_eq!(
        kind_of(&since, "moved/a.txt"),
        &renamed("a.txt"),
        "`changes_at` reported the large move as a removal and an addition"
    );
    scratch.git(&["add", "-A"]);
    let staged: Vec<FileChange> = scratch
        .worktree()
        .changes_of(Origin::Staged, ChangeOptions::default())
        .expect("walk")
        .map(|change| change.expect("change"))
        .collect();
    assert_eq!(
        kind_of(&staged, "moved/a.txt"),
        &renamed("a.txt"),
        "`changes_of` reported the staged move as a removal and an addition"
    );
}

/// A repository with one file committed and gone, beside `count` settled
/// untracked files.
fn beside_deletion(name: &str, count: usize) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write("gone.txt", "gone\n");
    scratch.commit_all("initial");
    scratch.remove("gone.txt");
    for at in 0..count {
        scratch.write(
            &format!("new/d{}/f{at}.txt", at % 30),
            format!("file {at}\n"),
        );
    }
    scratch.wait_settled();
    scratch
}

#[test]
fn hashed_once() {
    // While a deletion stands, a tick reads an untracked file once a version,
    // however many there are.
    for count in [20u64, 60] {
        let scratch = beside_deletion("rename-hashed-once", count as usize);
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        frame.advance().expect("advance");
        assert_eq!(
            worktree.files_hashed(),
            count,
            "the first frame reads each file once"
        );
        for _ in 0..3 {
            frame.advance().expect("advance");
        }
        assert_eq!(
            worktree.files_hashed(),
            count,
            "{count} untracked files: a frame where nothing changed read some again"
        );
        scratch.write("new/d1/f1.txt", "written again\n");
        frame.advance().expect("advance");
        assert_eq!(
            worktree.files_hashed(),
            count + 1,
            "{count} untracked files: one write read other than that file"
        );
    }
}

#[test]
fn hashes_outlive_failed_walk() {
    // A walk that fails says nothing of the files: those that stayed are not
    // read again after it, and one written meanwhile is.
    let scratch = beside_deletion("rename-hash-failed-walk", 20);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let index = scratch.path_of(".git/index");
    let whole = std::fs::read(&index).expect("read the index");
    std::fs::write(&index, b"DIRC not an index").expect("break the index");
    assert!(frame.advance().is_err(), "the broken index is walked");
    assert_eq!(worktree.hashes_kept(), 20, "the failed walk dropped ids");
    scratch.write("new/d1/f1.txt", "gone\n");
    std::fs::write(&index, whole).expect("restore the index");
    frame.advance().expect("advance");
    assert_eq!(worktree.files_hashed(), 21, "not the written file alone");
    assert_eq!(
        kind_of(frame.files(), "new/d1/f1.txt"),
        &renamed("gone.txt"),
        "the id from before the failed walk was used"
    );
}

#[test]
fn hashes_bounded() {
    // The record holds the walk's own untracked files and no other, past the
    // 4,096 the size caches stop at.
    const FILES: usize = 10_000;
    let scratch = beside_deletion("rename-hashes-bounded", FILES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    assert_eq!(worktree.hashes_kept(), FILES, "not every file's id is kept");
    frame.advance().expect("advance");
    assert_eq!(
        worktree.files_hashed(),
        FILES as u64,
        "a record this size reads files again"
    );
    std::fs::remove_dir_all(scratch.path_of("new/d0")).expect("remove");
    frame.advance().expect("advance");
    assert_eq!(
        worktree.hashes_kept(),
        FILES - FILES.div_ceil(30),
        "files no longer listed are kept"
    );
    scratch.git(&["checkout", "--", "gone.txt"]);
    frame.advance().expect("advance");
    assert_eq!(
        worktree.hashes_kept(),
        0,
        "ids are kept with no deletion to pair"
    );
}

/// Two files of one size, so different that neither is a rename of the other.
fn unlike() -> (Vec<u8>, Vec<u8>) {
    (noise(41, 3_000), noise(42, 3_000))
}

#[test]
fn hash_unsettled() {
    // Two writes the clock cannot tell apart leave one fingerprint, so an id
    // read inside the settle margin is never kept. A stamp ahead of the clock
    // holds the file inside it for the whole test.
    let (old, other) = unlike();
    let ahead = SystemTime::now() + Duration::from_secs(3_600);
    let scratch = moved("rename-hash-unsettled", &[("a.bin", old.clone())], &[]);
    scratch.write_at("b.bin", &old, ahead);
    let worktree = scratch.worktree();
    assert_eq!(
        kind_of(&changes_sorted(&worktree), "b.bin"),
        &renamed("a.bin")
    );
    assert_eq!(worktree.hashes_kept(), 0, "an unsettled file's id was kept");
    scratch.write_at("b.bin", &other, ahead);
    assert_eq!(
        kind_of(&changes_sorted(&worktree), "b.bin"),
        &ChangeKind::Added,
        "a rewrite inside the settle margin kept the rename"
    );
    assert_eq!(worktree.files_hashed(), 2);
}

#[test]
fn hash_of_changed_file() {
    // Every way a file can change under its path without its size or its
    // modification time saying so.
    let (old, other) = unlike();
    let scratch = moved(
        "rename-hash-changed",
        &[("a.bin", old.clone())],
        &[("b.bin", old.clone())],
    );
    let stamp = std::fs::metadata(scratch.path_of("b.bin"))
        .and_then(|meta| meta.modified())
        .expect("stamp");
    let worktree = scratch.worktree();
    let kind = || kind_of(&changes_sorted(&worktree), "b.bin").clone();
    let kept = || {
        scratch.wait_settled();
        assert_eq!(kind(), renamed("a.bin"), "the unchanged move is a rename");
        assert_eq!(worktree.hashes_kept(), 1, "its id is not kept");
    };

    kept();
    scratch.write_at("b.bin", &other, stamp);
    assert_eq!(kind(), ChangeKind::Added, "rewritten, its time restored");

    // Another file moved onto it.
    scratch.write_at("b.bin", &old, stamp);
    scratch.write_at(".git/spare", &other, stamp);
    kept();
    std::fs::rename(scratch.path_of(".git/spare"), scratch.path_of("b.bin")).expect("replace");
    assert_eq!(kind(), ChangeKind::Added, "replaced by another file");

    // Gone for one walk, then back with other bytes.
    scratch.write_at("b.bin", &old, stamp);
    kept();
    scratch.remove("b.bin");
    assert_eq!(changes_sorted(&worktree).len(), 1);
    assert_eq!(worktree.hashes_kept(), 0, "a file gone keeps its id");
    scratch.write_at("b.bin", &other, stamp);
    assert_eq!(
        kind(),
        ChangeKind::Added,
        "gone, then back with other bytes"
    );
    scratch.write_at("b.bin", &old, stamp);
    assert_eq!(kind(), renamed("a.bin"), "back with the first bytes");
}

/// `a.txt` committed and gone, beside its bytes with CRLF endings in `crlf.txt`
/// and with one line edited in `near.txt`. The first is an exact move only when
/// git drops its CRs, and the second is the closer one while it keeps them.
fn crlf_or_near(name: &str) -> Scratch {
    let line = |n: usize| format!("line {n:02} of the text\n");
    let text: String = (0..40).map(line).collect();
    moved(
        name,
        &[("a.txt", text.clone().into_bytes())],
        &[
            ("crlf.txt", text.replace('\n', "\r\n").into_bytes()),
            (
                "near.txt",
                text.replace(&line(7), "another line\n").into_bytes(),
            ),
        ],
    )
}

/// Walk `frame` and assert that it and git both make `to` the rename of `a.txt`.
fn renamed_to(scratch: &Scratch, frame: &mut Frame, to: &str, when: &str) {
    frame.advance().expect("advance");
    assert!(
        git_unstaged(scratch).contains(&("R a.txt".to_owned(), to.to_owned())),
        "{when}: the fixture is wrong, {:?}",
        git_unstaged(scratch)
    );
    assert_eq!(kind_of(frame.files(), to), &renamed("a.txt"), "{when}");
}

#[cfg(unix)]
#[test]
fn link_and_file_same_bytes() {
    // A link is stored as its target's name, and a file holding just that name
    // has the same id. Git makes neither a rename of the other.
    let scratch = Scratch::new("rename-link-file");
    std::os::unix::fs::symlink("target.txt", scratch.path_of("link")).expect("link");
    scratch.commit_all("initial");
    scratch.remove("link");
    scratch.write("file", "target.txt");
    let worktree = scratch.worktree();
    let kinds = || -> Vec<ChangeKind> {
        changes_sorted(&worktree)
            .into_iter()
            .map(|change| change.kind)
            .collect()
    };
    assert_eq!(kinds(), [ChangeKind::Added, ChangeKind::Removed]);
    std::os::unix::fs::symlink("target.txt", scratch.path_of("moved")).expect("link");
    assert_eq!(kinds(), [ChangeKind::Added, renamed("link")]);
}

#[test]
fn hash_attributes_changed() {
    let scratch = crlf_or_near("rename-hash-attributes");
    scratch.wait_settled();
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    renamed_to(&scratch, &mut frame, "near.txt", "no attribute");
    scratch.write(".gitattributes", "*.txt text\n");
    renamed_to(&scratch, &mut frame, "crlf.txt", "text set");
    std::fs::remove_file(scratch.path_of(".gitattributes")).expect("remove");
    renamed_to(&scratch, &mut frame, "near.txt", "text unset again");
}

#[test]
fn hash_autocrlf_changed() {
    let scratch = crlf_or_near("rename-hash-autocrlf");
    scratch.git(&["config", "core.autocrlf", "false"]);
    scratch.wait_settled();
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    renamed_to(&scratch, &mut frame, "near.txt", "autocrlf off");
    scratch.git(&["config", "core.autocrlf", "true"]);
    renamed_to(&scratch, &mut frame, "crlf.txt", "autocrlf on");
}

#[test]
fn hash_branch_switched() {
    // The other branch commits an attribute, so after the switch no changed
    // file says that the untracked ones are stored another way.
    let scratch = crlf_or_near("rename-hash-switched");
    scratch.git(&["stash", "-q", "-u"]);
    scratch.git(&["checkout", "-q", "-b", "side"]);
    scratch.write(".gitattributes", "*.txt text\n");
    scratch.git(&["add", ".gitattributes"]);
    scratch.git(&["commit", "-q", "-m", "attribute"]);
    scratch.git(&["checkout", "-q", "-"]);
    scratch.git(&["stash", "pop", "-q"]);
    scratch.wait_settled();
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    renamed_to(&scratch, &mut frame, "near.txt", "before the switch");
    let read = worktree.files_hashed();
    scratch.git(&["checkout", "-q", "side"]);
    renamed_to(&scratch, &mut frame, "crlf.txt", "after the switch");
    scratch.git(&["checkout", "-q", "-"]);
    renamed_to(&scratch, &mut frame, "near.txt", "switched back");
    assert!(
        worktree.files_hashed() > read,
        "no file was read again under the other attribute"
    );
}

//! A rename the frame could not afford to score, scored on the worker and
//! paired on a later frame. Spec §11.1.

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use ratatui_image::picker::Picker;
use support::{Scratch, changes_sorted, noise, tail_changed};
use vigia::pictures::{Inks, Pictures};
use vigia_core::{ChangeKind, listing_walks};

#[test]
fn binary_rename_paired_by_worker() {
    let old = noise(1, 2 * 1024 * 1024);
    let new = tail_changed(&old, 0.1);
    let scratch = Scratch::new("rename-worker");
    scratch.write("a.bin", &old);
    scratch.commit_all("initial");
    std::fs::remove_file(scratch.path_of("a.bin")).expect("remove");
    scratch.write("b.bin", &new);

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let kind = |frame: &vigia_core::Frame<'_>, path: &str| {
        frame
            .files()
            .iter()
            .find(|change| change.path == path)
            .map(|change| change.kind.clone())
    };
    assert_eq!(
        kind(&frame, "b.bin"),
        Some(ChangeKind::Added),
        "paired on the frame"
    );

    let mut pictures = Pictures::new(
        Inks {
            canvas: (0, 0, 0),
            changed: (255, 0, 0),
        },
        Picker::halfblocks(),
        Box::new(|| {}),
    );
    pictures.score_pairs(&frame);
    let began = Instant::now();
    let found = loop {
        let found = pictures.found_pairs();
        if !found.is_empty() {
            break found;
        }
        assert!(
            began.elapsed() < Duration::from_secs(30),
            "the worker never answered"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(
        pictures.pair(&mut frame, found).expect("advance"),
        "nothing was paired"
    );
    assert_eq!(
        kind(&frame, "b.bin"),
        Some(ChangeKind::Renamed {
            from: "a.bin".to_owned()
        })
    );
    assert!(
        changes_sorted(&worktree)
            .iter()
            .all(|change| change.path != "a.bin"),
        "a.bin is listed beside its rename"
    );
}

#[test]
fn quiet_pairs_never_wake() {
    // Nothing to score: the rename thread blocks on its channel and wakes
    // the pane not once.
    let scratch = Scratch::new("rename-quiet");
    scratch.write("a.txt", "a\n");
    scratch.commit_all("initial");
    scratch.write("a.txt", "b\n");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let wakes = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let counted = std::sync::Arc::clone(&wakes);
    let mut pictures = Pictures::new(
        Inks {
            canvas: (0, 0, 0),
            changed: (255, 0, 0),
        },
        Picker::halfblocks(),
        Box::new(move || {
            counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }),
    );
    for _ in 0..20 {
        pictures.score_pairs(&frame);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(pictures.found_pairs().is_empty());
    assert_eq!(
        wakes.load(std::sync::atomic::Ordering::Relaxed),
        0,
        "a pane with no pair to score was woken"
    );
}

#[test]
fn pairs_sent_again() {
    let old = noise(3, 2 * 1024 * 1024);
    let scratch = Scratch::new("rename-resend");
    scratch.write("a.bin", &old);
    scratch.commit_all("initial");
    std::fs::remove_file(scratch.path_of("a.bin")).expect("remove");
    scratch.write("b.bin", tail_changed(&old, 0.6));
    let worktree = scratch.worktree();
    worktree.keep_pairs(4096);
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pictures = Pictures::new(
        Inks {
            canvas: (0, 0, 0),
            changed: (255, 0, 0),
        },
        Picker::halfblocks(),
        Box::new(|| {}),
    );
    pictures.score_pairs(&frame);
    assert_eq!(answers(&mut pictures).len(), 1);
    // A full record drops scores no walk asked for, and the pair, unscored
    // once more, is sent again.
    for n in 0..4096u64 {
        frame.learn_pair((n, n), 0);
    }
    frame.advance().expect("advance");
    frame.advance().expect("advance");
    pictures.score_pairs(&frame);
    assert_eq!(
        answers(&mut pictures).len(),
        1,
        "the pair was not sent again"
    );
}

/// Take every answer, filing none; how many times each pair was answered.
fn answers(pictures: &mut Pictures) -> HashMap<vigia_core::PairKey, usize> {
    let ceiling = support::ceiling(support::budget(Duration::from_secs(60)));
    let (began, mut answered) = (Instant::now(), HashMap::new());
    while pictures.pairs_waiting() > 0 {
        assert!(
            began.elapsed() < ceiling,
            "{} pairs still waiting after {ceiling:?}",
            pictures.pairs_waiting()
        );
        for (key, _) in pictures.found_pairs() {
            *answered.entry(key).or_default() += 1;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    answered
}

/// `side` binaries removed and as many unrelated added, each too large for a
/// frame to score.
fn unaffordable(name: &str, side: u64) -> Scratch {
    let scratch = Scratch::new(name);
    for n in 0..side {
        scratch.write(&format!("old/{n:02}.bin"), noise(1_000 + n, 300_000));
    }
    scratch.commit_all("initial");
    for n in 0..side {
        scratch.remove(&format!("old/{n:02}.bin"));
        scratch.write(&format!("new/{n:02}.bin"), noise(2_000 + n, 300_000));
    }
    scratch
}

#[test]
fn churn_sends_once() {
    const SIDE: u64 = 4;
    const KEPT: usize = 64;
    let scratch = unaffordable("rename-churn", SIDE);
    let worktree = scratch.worktree();
    worktree.keep_pairs(KEPT);
    let mut frame = worktree.frame();
    let mut pictures = pictures();
    frame.advance().expect("advance");
    pictures.score_pairs(&frame);
    let mut sent = pictures.pairs_waiting();
    assert_eq!(sent as u64, SIDE * SIDE, "the fixture is wrong");
    for round in 0..SIDE {
        let epoch = frame.pair_epoch();
        for n in 0..KEPT as u64 {
            frame.learn_pair((round, n), 0);
        }
        scratch.write(
            &format!("new/{round:02}.bin"),
            noise(3_000 + round, 300_000),
        );
        // The first walk still keeps the scores just filed, the second drops them.
        frame.advance().expect("advance");
        frame.advance().expect("advance");
        assert!(frame.pair_epoch() > epoch, "the record dropped no score");
        pictures.score_pairs(&frame);
        let waiting = pictures.pairs_waiting();
        assert_eq!(
            (waiting - sent) as u64,
            SIDE,
            "one file rewritten in round {round} sent more than its own pairs"
        );
        sent = waiting;
    }
}

#[test]
fn answered_not_resent() {
    const KEPT: u64 = 64;
    let scratch = unaffordable("rename-answered", 1);
    let worktree = scratch.worktree();
    worktree.keep_pairs(KEPT as usize);
    let mut frame = worktree.frame();
    for n in 0..KEPT - 1 {
        frame.learn_pair((n, n), 0);
    }
    frame.advance().expect("advance");
    let mut pictures = pictures();
    pictures.score_pairs(&frame);
    assert_eq!(pictures.pairs_waiting(), 1, "the fixture is wrong");
    let key = *answers(&mut pictures).keys().next().expect("an answer");
    frame.learn_pair(key, 0);
    let epoch = frame.pair_epoch();
    frame.learn_pair((u64::MAX, 0), 0);
    assert!(frame.pair_epoch() > epoch, "the record dropped no score");
    pictures.score_pairs(&frame);
    assert_eq!(
        pictures.pairs_waiting(),
        0,
        "a paint with no walk sent an answered pair again"
    );
}

#[test]
fn revisited_tree_pairs() {
    let old = noise(5, 400_000);
    let scratch = Scratch::new("rename-revisited");
    scratch.write("a.bin", &old);
    scratch.commit_all("initial");
    scratch.remove("a.bin");
    scratch.write("b.bin", tail_changed(&old, 0.1));
    let mut pictures = pictures();
    for visit in ["first", "second"] {
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        frame.hand_sides(true);
        frame.advance().expect("advance");
        settle(&mut frame, &mut pictures, Duration::from_secs(60));
        let kinds: Vec<_> = frame.files().iter().map(|change| &change.kind).collect();
        assert_eq!(
            kinds,
            [&ChangeKind::Renamed {
                from: "a.bin".to_owned()
            }],
            "the {visit} visit did not pair the move"
        );
    }
}

#[test]
fn rest_skips_sent() {
    // Smaller files, added while the listed pairs are out, take their places
    // in the next walk's list and push them into its batch.
    let scratch = unrelated("rename-rest-skips", 20);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    settle_sides(&mut frame);
    let listed: HashSet<_> = frame.unscored_pairs().iter().map(|c| c.key).collect();
    assert_eq!(listed.len(), 256, "the walk listed too few pairs");
    let mut pictures = pictures();
    pictures.score_pairs(&frame);
    for n in 0..10 {
        scratch.write(
            &format!("small/{n:02}.txt"),
            format!("{n:03} a smaller file\n").repeat(75),
        );
    }
    frame.advance().expect("advance");
    settle_sides(&mut frame);
    let again: HashSet<_> = frame.unscored_pairs().iter().map(|c| c.key).collect();
    assert!(
        !listed.is_subset(&again),
        "no listed pair moved to the batch"
    );
    pictures.score_pairs(&frame);
    let answered = answers(&mut pictures);
    let twice = listed.iter().filter(|key| answered[*key] > 1).count();
    assert_eq!(
        twice, 0,
        "pairs sent once by the list and once by the batch"
    );
}

/// The rename thread stopped once it has scored a walk's list and the first of
/// its batch, the frame's sides all sized.
fn stopped_in_batch<'w>(
    worktree: &'w vigia_core::Worktree,
) -> (vigia_core::Frame<'w>, Pictures, Receiver<()>, Sender<()>) {
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    settle_sides(&mut frame);
    let (mut pictures, woken, go) = stepped();
    // Stopped at one pair first, so the thread finds the whole list queued.
    let one = unaffordable("rename-one-pair", 1);
    let one_worktree = one.worktree();
    let mut one_frame = one_worktree.frame();
    one_frame.advance().expect("advance");
    pictures.score_pairs(&one_frame);
    stopped(&woken);
    assert_eq!(pictures.found_pairs().len(), 1);
    pictures.score_pairs(&frame);
    go.send(()).expect("the rename thread ended");
    stopped(&woken);
    (frame, pictures, woken, go)
}

#[test]
fn batch_scored_once() {
    let scratch = unrelated("rename-batch-once", 40);
    let worktree = scratch.worktree();
    let (mut frame, mut pictures, _woken, go) = stopped_in_batch(&worktree);
    frame.advance().expect("advance");
    pictures.score_pairs(&frame);
    drop(go);
    let twice = answers(&mut pictures).values().filter(|&&n| n > 1).count();
    assert_eq!(twice, 0, "pairs were scored again by the next walk's batch");
}

#[test]
fn filed_left_out() {
    let scratch = unrelated("rename-filed-left-out", 40);
    let worktree = scratch.worktree();
    let (mut frame, mut pictures, _woken, go) = stopped_in_batch(&worktree);
    frame.advance().expect("advance");
    let found = pictures.found_pairs();
    let filed: Vec<_> = found.iter().map(|&(key, _)| key).collect();
    assert!(filed.len() > 256, "no pair of the batch was answered");
    assert!(
        !pictures.pair(&mut frame, found).expect("pair"),
        "the answers walked again"
    );
    pictures.score_pairs(&frame);
    drop(go);
    let answered = answers(&mut pictures);
    let again = filed
        .iter()
        .filter(|key| answered.contains_key(key))
        .count();
    assert_eq!(again, 0, "pairs filed since the walk were scored again");
}

#[test]
fn skipped_batch_walks() {
    // The thread's last word is a batch it only skipped, with no score in it,
    // and the pairs that had no room still need their walk.
    let scratch = unrelated("rename-skipped-batch", 40);
    let worktree = scratch.worktree();
    worktree.keep_pairs(480);
    let (mut frame, mut pictures, woken, go) = stopped_in_batch(&worktree);
    assert!(frame.pairs_unlisted(), "every pair had room");
    frame.advance().expect("advance");
    pictures.score_pairs(&frame);
    let found = pictures.found_pairs();
    assert!(pictures.pairs_waiting() > 0, "the walk handed on no batch");
    assert!(!pictures.pair(&mut frame, found).expect("pair"));
    go.send(()).expect("the rename thread ended");
    stopped(&woken);
    assert_eq!(
        pictures.found_pairs().len(),
        0,
        "the batch was scored again"
    );
    assert_eq!(
        pictures.pairs_waiting(),
        0,
        "skipped pairs were not counted"
    );
    assert!(
        pictures.pair(&mut frame, Vec::new()).expect("pair"),
        "no walk followed the thread's last pairs"
    );
    assert!(
        !pictures.pair(&mut frame, Vec::new()).expect("pair"),
        "a walk followed with nothing back from the thread"
    );
}

/// Walk until every side is sized, with no worker to size them.
fn settle_sides(frame: &mut vigia_core::Frame<'_>) {
    while let Some(wait) = frame.settles_in(std::time::SystemTime::now()) {
        std::thread::sleep(wait);
        frame
            .advance_if_settled(std::time::SystemTime::now())
            .expect("advance");
    }
}

#[test]
fn unpaired_score_no_walk() {
    // A score under half pairs nothing, so nothing is walked again.
    let scratch = Scratch::new("rename-no-walk");
    scratch.write("a.txt", "a\n");
    scratch.commit_all("initial");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pictures = Pictures::new(
        Inks {
            canvas: (0, 0, 0),
            changed: (255, 0, 0),
        },
        Picker::halfblocks(),
        Box::new(|| {}),
    );
    let walks = frame.stats().walks;
    assert!(!pictures.pair(&mut frame, vec![((1, 2), 10)]).expect("pair"));
    assert_eq!(
        frame.stats().walks,
        walks,
        "a score that pairs nothing walked"
    );
    assert!(
        pictures
            .pair(&mut frame, vec![((3, 4), 59_000)])
            .expect("pair")
    );
    assert_eq!(
        frame.stats().walks,
        walks + 1,
        "a score that pairs did not walk"
    );
}

#[test]
fn many_small_pairs_finish_unprompted() {
    finish_unprompted("rename-many-unprompted", false);
}

#[test]
fn many_small_staged_finish_unprompted() {
    finish_unprompted("rename-many-staged", true);
}

/// Forty small binaries moved and changed, staged or not: more sides than one
/// frame can weigh, and no event after the first.
fn finish_unprompted(name: &str, staged: bool) {
    let scratch = Scratch::new(name);
    let olds: Vec<Vec<u8>> = (0..40).map(|n| noise(100 + n, 2_000)).collect();
    for (n, old) in olds.iter().enumerate() {
        scratch.write(&format!("old/{n:02}.bin"), old);
    }
    scratch.commit_all("initial");
    for (n, old) in olds.iter().enumerate() {
        std::fs::remove_file(scratch.path_of(&format!("old/{n:02}.bin"))).expect("remove");
        scratch.write(&format!("new/{n:02}.bin"), tail_changed(old, 0.1));
    }
    if staged {
        scratch.git(&["add", "-A"]);
    }
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.show_staged(staged);
    frame.advance().expect("advance");
    let mut pictures = Pictures::new(
        Inks {
            canvas: (0, 0, 0),
            changed: (255, 0, 0),
        },
        Picker::halfblocks(),
        Box::new(|| {}),
    );
    let renamed = |frame: &vigia_core::Frame<'_>| {
        frame
            .files()
            .iter()
            .filter(|change| matches!(change.kind, ChangeKind::Renamed { .. }))
            .count()
    };
    assert!(
        frame.settles_in(std::time::SystemTime::now()).is_some(),
        "one frame weighed every side"
    );
    // What the pane does with no event: its settle wake, then the worker's.
    let began = Instant::now();
    let mut read = (0, 0);
    while renamed(&frame) < 40 {
        let stats = frame.stats();
        assert!(
            stats.side_reads - read.0 <= 32 * (stats.walks - read.1),
            "a frame read {} sides, past 256 KiB at 8 KiB a read",
            stats.side_reads - read.0
        );
        read = (stats.side_reads, stats.walks);
        assert!(
            began.elapsed() < Duration::from_secs(30),
            "the pairs stopped at {} of 40 with no event",
            renamed(&frame)
        );
        let now = std::time::SystemTime::now();
        if let Some(wait) = frame.settles_in(now) {
            std::thread::sleep(wait);
            frame
                .advance_if_settled(std::time::SystemTime::now())
                .expect("advance");
        }
        pictures.score_pairs(&frame);
        std::thread::sleep(Duration::from_millis(5));
        let found = pictures.found_pairs();
        pictures.pair(&mut frame, found).expect("pair");
    }
    assert_eq!(
        frame.settles_in(std::time::SystemTime::now()),
        None,
        "a wake is armed with every pair decided"
    );
    assert!(!frame.pairs_unlisted(), "pairs are left to list");
}

#[test]
fn unlisted_pairs_listed_later() {
    // More unrelated pairs than a frame lists, each cheaper than the one real
    // rename, so the rename goes to the worker past the listing.
    let scratch = Scratch::new("rename-unlisted");
    for n in 0..17 {
        scratch.write(&format!("old/{n:02}.bin"), noise(200 + n, 260 * 1024));
    }
    let moved = noise(7, 300 * 1024);
    scratch.write("a.bin", &moved);
    scratch.commit_all("initial");
    for n in 0..17u64 {
        std::fs::remove_file(scratch.path_of(&format!("old/{n:02}.bin"))).expect("remove");
        scratch.write(&format!("new/{n:02}.bin"), noise(300 + n, 260 * 1024));
    }
    std::fs::remove_file(scratch.path_of("a.bin")).expect("remove");
    scratch.write("b.bin", tail_changed(&moved, 0.1));
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    assert_eq!(
        frame.unscored_pairs().len(),
        256,
        "the frame listed every pair"
    );
    let mut pictures = Pictures::new(
        Inks {
            canvas: (0, 0, 0),
            changed: (255, 0, 0),
        },
        Picker::halfblocks(),
        Box::new(|| {}),
    );
    let moved = |frame: &vigia_core::Frame<'_>| {
        frame.files().iter().any(|change| {
            change.path == "b.bin"
                && change.kind
                    == ChangeKind::Renamed {
                        from: "a.bin".to_owned(),
                    }
        })
    };
    let began = Instant::now();
    while !moved(&frame) {
        assert!(
            began.elapsed() < Duration::from_secs(30),
            "the rename was never listed"
        );
        let now = std::time::SystemTime::now();
        if let Some(wait) = frame.settles_in(now) {
            std::thread::sleep(wait);
            frame
                .advance_if_settled(std::time::SystemTime::now())
                .expect("advance");
        }
        pictures.score_pairs(&frame);
        std::thread::sleep(Duration::from_millis(5));
        let found = pictures.found_pairs();
        pictures.pair(&mut frame, found).expect("pair");
    }
}

#[test]
fn full_scores_stop_listing() {
    // More unrelated pairs than the scores hold: the pane stops listing them
    // rather than evict one answer with the next, and goes quiet.
    const SIDE: usize = 2_000;
    let scratch = Scratch::new("rename-full-scores");
    for n in 0..70u64 {
        scratch.write(&format!("old/{n:02}.bin"), noise(400 + n, SIDE));
    }
    scratch.commit_all("initial");
    for n in 0..70u64 {
        std::fs::remove_file(scratch.path_of(&format!("old/{n:02}.bin"))).expect("remove");
        scratch.write(&format!("new/{n:02}.bin"), noise(500 + n, SIDE));
    }
    let worktree = scratch.worktree();
    worktree.keep_pairs(4096);
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pictures = Pictures::new(
        Inks {
            canvas: (0, 0, 0),
            changed: (255, 0, 0),
        },
        Picker::halfblocks(),
        Box::new(|| {}),
    );
    // Counted, not timed: a slow runner only scores slowly, and a walk that
    // re-arms itself is the only thing that raises the count.
    let (side_walks_max, pair_walks_max) = listing_walks(frame.files().len(), 4096);
    let (began, mut quiet, mut walks) = (Instant::now(), 0, 0);
    let (mut side_walks, mut pair_walks) = (0, 0);
    while quiet < 100 {
        assert!(
            began.elapsed() < Duration::from_mins(1),
            "no quiet after a minute, {} walks",
            frame.stats().walks
        );
        let now = std::time::SystemTime::now();
        if let Some(wait) = frame.settles_in(now) {
            std::thread::sleep(wait);
            let before = frame.stats();
            frame
                .advance_if_settled(std::time::SystemTime::now())
                .expect("advance");
            let after = frame.stats();
            if after.walks > before.walks {
                assert!(
                    after.side_reads > before.side_reads,
                    "a walk to weigh sides read none"
                );
            }
            side_walks += after.walks - before.walks;
        }
        pictures.score_pairs(&frame);
        std::thread::sleep(Duration::from_millis(2));
        let found = pictures.found_pairs();
        assert!(
            !found.iter().any(|&(_, score)| vigia_core::pairs(score)),
            "noise paired, so the pair bound no longer holds"
        );
        let landed = !found.is_empty();
        pair_walks += u64::from(pictures.pair(&mut frame, found).expect("pair"));
        assert!(
            side_walks <= side_walks_max && pair_walks <= pair_walks_max,
            "{side_walks} walks to weigh sides (at most {side_walks_max}) and {pair_walks} to pair (at most {pair_walks_max})"
        );
        // Not quiet while a score is in flight, or a slow batch would end the loop early.
        quiet = if frame.stats().walks == walks && !landed && pictures.pairs_waiting() == 0 {
            quiet + 1
        } else {
            0
        };
        walks = frame.stats().walks;
    }
    assert_eq!(frame.pair_epoch(), 0, "the scores started again");
}

/// Removals and additions of unrelated text, more pairs than one walk lists
/// for the worker.
const UNRELATED: usize = 24;

#[test]
fn listing_walks_once() {
    // Every answer pairs nothing, so the event's walk is the only one.
    let walked = walks_after_event("rename-listing-walks", UNRELATED);
    assert!(
        walked.answered > 256,
        "the worker answered {} pairs, within one walk's listing",
        walked.answered
    );
    assert_eq!(walked.after_answers, 0, "answers walked again: {walked:?}");
    assert_eq!(walked.walks, 1, "one event walked: {walked:?}");
}

/// The same at git's rename limit, in release on the nightly: about 90s.
#[test]
#[ignore = "scheduled budget"]
fn listing_walks_large() {
    let walked = walks_after_event("rename-listing-walks-large", 1_000);
    eprintln!("one event at 1,000 by 1,000: {walked:?}");
    assert!(walked.walks <= 3, "one event walked: {walked:?}");
}

/// `removed` small files and `added` large ones: sizes git never pairs, so a
/// walk only sizes them.
fn unpairable(name: &str, removed: usize, added: usize) -> Scratch {
    let scratch = Scratch::new(name);
    let olds: Vec<(String, String)> = (0..removed)
        .map(|n| (format!("old/{n:04}.txt"), format!("{n} small\n")))
        .collect();
    scratch.commit_unwritten(
        olds.iter()
            .map(|(path, body)| (path.as_str(), body.as_bytes())),
    );
    for n in 0..added {
        scratch.write(
            &format!("new/{n:04}.txt"),
            format!("{n} large\n").repeat(600),
        );
    }
    scratch
}

#[test]
fn sizing_walks_flat() {
    // The sides a frame cannot afford to size go to the worker in one batch.
    let small = walks_after(&unpairable("rename-sizing-small", 100, 100), 200);
    let large = walks_after(&unpairable("rename-sizing-large", 400, 400), 800);
    assert!(large.walks <= 3, "one event walked: {large:?}");
    assert_eq!(large.settled, 0, "a settle walk sized sides: {large:?}");
    assert_eq!(
        small.walks, large.walks,
        "walks grew with sides: {small:?} then {large:?}"
    );
}

/// More removed files than the size caches hold.
const PAST_CACHE: usize = 4_200;

#[test]
fn sizing_past_cache() {
    // Sides past the caches' room wait for the next event, with no wake owed.
    let scratch = unpairable("rename-sizing-past-cache", PAST_CACHE, 1);
    let walked = walks_after(&scratch, PAST_CACHE + 1);
    assert!(walked.walks <= 3, "one event walked: {walked:?}");
}

#[test]
fn sizing_past_cache_staged() {
    // The same past the caches' room, over two runs: their sides share it.
    let scratch = unpairable("rename-sizing-past-cache-staged", PAST_CACHE, 2);
    scratch.git(&["add", "new/0000.txt"]);
    let mut staged = vec!["rm", "-q", "--cached", "--"];
    let names: Vec<String> = (0..PAST_CACHE / 2)
        .map(|n| format!("old/{n:04}.txt"))
        .collect();
    staged.extend(names.iter().map(String::as_str));
    scratch.git(&staged);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let mut pictures = pictures();
    frame.show_staged(true);
    frame.hand_sides(true);
    frame.advance().expect("advance");
    let walked = settle(&mut frame, &mut pictures, Duration::from_secs(60));
    assert!(walked.walks <= 3, "one event walked: {walked:?}");
}

#[test]
fn sizes_before_pairs() {
    // A walk's sides are sized before the pairs it listed are scored: the
    // walk that shows them waits on the sizes.
    let scratch = unrelated("rename-sizes-first", 100);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let mut pictures = pictures();
    frame.hand_sides(true);
    frame.advance().expect("advance");
    pictures.score_pairs(&frame);
    assert_eq!(pictures.sides_waiting(), 1, "the walk handed on no sides");
    assert!(pictures.pairs_waiting() > 0, "the walk handed on no pairs");
    let ceiling = support::ceiling(support::budget(Duration::from_secs(60)));
    let began = Instant::now();
    while pictures.sides_waiting() > 0 {
        assert!(began.elapsed() < ceiling, "no sizes after {ceiling:?}");
        let _ = pictures.found_pairs();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        pictures.scored_before_sizes(),
        0,
        "pairs were scored ahead of the sizes sent with them"
    );
}

#[test]
fn sides_handed_again() {
    // Sides a walk handed on and nobody sized are handed on again by the next
    // frame's walk.
    let scratch = unrelated("rename-sides-again", 100);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.hand_sides(true);
    frame.advance().expect("advance");
    let first = frame.take_rest().expect("the first walk left no rest");
    assert!(first.has_sides(), "the first walk handed on no sides");
    drop(first);
    frame.advance().expect("advance");
    let again = frame.take_rest().expect("the second walk left no rest");
    assert!(
        again.has_sides(),
        "a side handed in one frame read as handed in the next"
    );
}

#[test]
fn unreadable_side_quiet() {
    // Sides past a frame's sizing whose headers cannot be read, more than a
    // frame reads: the worker's answer for them wakes nothing, and no walk
    // follows.
    let scratch = unpairable("rename-sizing-unreadable", 80, 1);
    for n in 40..80 {
        scratch.point_at_a_missing_blob(&format!("old/{n:04}.txt"));
    }
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let wakes = Arc::new(AtomicUsize::new(0));
    let woken = Arc::clone(&wakes);
    let mut pictures = pictures_waking(move || {
        woken.fetch_add(1, Ordering::Relaxed);
    });
    frame.hand_sides(true);
    frame.advance().expect("advance");
    let walked = settle(&mut frame, &mut pictures, Duration::from_secs(60));
    assert!(walked.walks <= 3, "one event walked: {walked:?}");
    let (walks, woke) = (frame.stats().walks, wakes.load(Ordering::Relaxed));
    std::thread::sleep(Duration::from_millis(200));
    let found = pictures.found_pairs();
    assert!(
        !pictures.pair(&mut frame, found).expect("pair"),
        "a walk followed with no event"
    );
    assert_eq!(
        (frame.stats().walks, wakes.load(Ordering::Relaxed)),
        (walks, woke),
        "the pane was woken or walked for a side it cannot read"
    );
}

/// `side` unrelated text files removed, and as many added.
fn unrelated(name: &str, side: usize) -> Scratch {
    let scratch = Scratch::new(name);
    let body = |seed: usize| -> String {
        (0..120)
            .map(|line| format!("{seed:04} {line:03} {}\n", "x".repeat(seed % 7 + line % 5)))
            .collect()
    };
    for n in 0..side {
        scratch.write(&format!("old/{n:04}.txt"), body(n));
    }
    scratch.commit_all("initial");
    for n in 0..side {
        std::fs::remove_file(scratch.path_of(&format!("old/{n:04}.txt"))).expect("remove");
        scratch.write(&format!("new/{n:04}.txt"), body(side + n * 13));
    }
    scratch
}

fn pictures() -> Pictures {
    pictures_waking(|| {})
}

/// [`pictures`], calling `wake` in place of the pane's.
fn pictures_waking(wake: impl Fn() + Send + 'static) -> Pictures {
    Pictures::new(
        Inks {
            canvas: (0, 0, 0),
            changed: (255, 0, 0),
        },
        Picker::halfblocks(),
        Box::new(wake),
    )
}

/// Take scores until none is waiting, with no walk and no event; how many.
fn drain(pictures: &mut Pictures) -> usize {
    answers(pictures).values().sum()
}

/// [`pictures`], its rename thread stopped at each wake: the wake is received,
/// and the thread goes on when sent to, or for good once the sender is dropped.
fn stepped() -> (Pictures, Receiver<()>, Sender<()>) {
    let (wakes, woken) = channel();
    let (go, held) = channel();
    let pictures = pictures_waking(move || {
        let _ = wakes.send(());
        let _ = held.recv();
    });
    (pictures, woken, go)
}

/// Wait for the thread of [`stepped`] to stop at a wake.
fn stopped(woken: &Receiver<()>) {
    woken
        .recv_timeout(support::ceiling(Duration::from_secs(60)))
        .expect("the rename thread never woke the pane");
}

#[test]
fn pair_sides_read_once() {
    // Hundreds of pairs share 80 sides. Two runs: the pane walks after every
    // batch of scores, or only after the last. Both also walk when the sides
    // are sized. A walk leaves out files already paired, so walking early
    // scores fewer pairs.
    const SIDE: usize = 40;
    let scratch = Scratch::new("rename-sides-read");
    moved_edited(&scratch, "old", "new", SIDE, 1);
    let [early, late] = [true, false].map(|early| {
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        let (mut pictures, woken, go) = stepped();
        frame.hand_sides(true);
        frame.advance().expect("advance");
        pictures.score_pairs(&frame);
        let (mut answered, mut scores) = (0, Vec::new());
        while pictures.pairs_waiting() > 0 {
            stopped(&woken);
            let found = pictures.found_pairs();
            answered += found.len();
            let sized = found.is_empty();
            scores.extend(found);
            if early || sized {
                let found = std::mem::take(&mut scores);
                pictures.pair(&mut frame, found).expect("pair");
                pictures.score_pairs(&frame);
            }
            go.send(()).expect("the rename thread ended");
        }
        pictures.pair(&mut frame, scores).expect("pair");
        assert_eq!(frame.files().len(), SIDE, "a move was not paired");
        let read = pictures.sides_read();
        assert_eq!(
            read,
            2 * SIDE as u64,
            "sides read for {answered} pairs, walking early: {early}"
        );
        assert!(
            read * 4 < answered as u64,
            "{read} sides read for {answered} pairs"
        );
        answered
    });
    assert!(
        early < late,
        "walking early scored {early} pairs, and late {late}"
    );
}

#[test]
fn superseded_rest_dropped() {
    // While the worker scores a walk's rest, the pane moves to a tree with no
    // change: that walk hands on nothing, and nothing of the old rest is left
    // queued.
    let scratch = unrelated("rename-rest-superseded", 100);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let clean = Scratch::new("rename-rest-clean");
    clean.write("a.txt", "one\n");
    clean.commit_all("initial");
    let clean_worktree = clean.worktree();
    let mut clean_frame = clean_worktree.frame();
    clean_frame.advance().expect("advance");
    assert!(clean_frame.files().is_empty(), "the tree is not clean");
    let (mut pictures, woken, go) = stepped();
    pictures.score_pairs(&frame);
    let sent = pictures.pairs_waiting();
    assert!(sent > 1_000, "the walk handed on {sent} pairs");
    stopped(&woken);
    pictures.score_pairs(&clean_frame);
    drop(go);
    let answered = drain(&mut pictures);
    assert!(
        answered < sent,
        "every pair of the old rest was scored: {answered} of {sent}"
    );
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        pictures.found_pairs().is_empty(),
        "a score of the old rest landed after it was dropped"
    );
}

#[test]
fn held_pairs_sent_later() {
    // Three sources, one worker, more pairs together than the record holds:
    // the worker never holds more, and the rest go as answers make room.
    const KEPT: usize = 300;
    let scratches: Vec<Scratch> = (0..3)
        .map(|n| unrelated(&format!("rename-held-{n}"), 16))
        .collect();
    let worktrees: Vec<_> = scratches.iter().map(Scratch::worktree).collect();
    let mut pictures = pictures();
    let mut offered = 0;
    for worktree in &worktrees {
        worktree.keep_pairs(KEPT);
        let mut frame = worktree.frame();
        frame.advance().expect("advance");
        offered += frame.unscored_pairs().len();
        pictures.score_pairs(&frame);
        assert!(
            pictures.pairs_waiting() - pictures.pairs_held() <= KEPT,
            "the worker holds {} pairs, past the record's {KEPT}",
            pictures.pairs_waiting() - pictures.pairs_held()
        );
    }
    assert!(offered > KEPT, "the sources offered {offered} pairs");
    assert!(pictures.pairs_held() > 0, "nothing was held back");
    assert_eq!(drain(&mut pictures), offered, "a held pair was never sent");
}

#[test]
fn room_freed_by_answers() {
    // A small record holds the scores of files since replaced, so the next
    // event's walk stops listing for room. Its answers fill the record, and
    // only another walk makes room for the pairs it could not list.
    const KEPT: usize = 400;
    let scratch = unrelated("rename-room-answers", 16);
    let worktree = scratch.worktree();
    worktree.keep_pairs(KEPT);
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut pictures = pictures();
    settle(&mut frame, &mut pictures, Duration::from_secs(60));
    for n in 0..16 {
        std::fs::remove_file(scratch.path_of(&format!("new/{n:04}.txt"))).expect("remove");
    }
    for n in 0..20 {
        scratch.write(
            &format!("other/{n:04}.txt"),
            format!("{n} a file unlike the others\n").repeat(60 + n),
        );
    }
    frame.advance().expect("advance");
    assert!(frame.pairs_unlisted(), "the walk listed every pair");
    settle(&mut frame, &mut pictures, Duration::from_secs(60));
    assert!(
        !frame.pairs_unlisted(),
        "pairs were left unlisted with no event to list them"
    );
}

/// What the pane does with no event, until the worker is done and no wake is
/// armed: its settle wake, and the worker's answers.
fn settle(frame: &mut vigia_core::Frame<'_>, pictures: &mut Pictures, within: Duration) -> Walked {
    let ceiling = support::ceiling(support::budget(within));
    let began = Instant::now();
    let (mut answered, mut settled, mut after_answers) = (0, 0, 0);
    loop {
        assert!(
            began.elapsed() < ceiling,
            "the pane never settled: {settled} settle walks, {after_answers} walks after answers"
        );
        if let Some(wait) = frame.settles_in(std::time::SystemTime::now()) {
            std::thread::sleep(wait);
            frame
                .advance_if_settled(std::time::SystemTime::now())
                .expect("advance");
            settled += 1;
        }
        pictures.score_pairs(frame);
        let found = pictures.found_pairs();
        answered += found.len();
        if pictures.pair(frame, found).expect("pair") {
            after_answers += 1;
            continue;
        }
        if pictures.pairs_waiting() == 0
            && pictures.sides_waiting() == 0
            && frame.settles_in(std::time::SystemTime::now()).is_none()
        {
            return Walked {
                walks: frame.stats().walks,
                settled,
                after_answers,
                answered,
            };
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// What one event cost, once the worker has answered every pair it was sent.
#[derive(Debug)]
struct Walked {
    /// Every walk the frame made.
    walks: u64,
    /// Walks made by the settle wake.
    settled: u64,
    /// Walks made by `Pictures::pair`, on scores or sizes.
    after_answers: u64,
    /// Scores the worker sent back.
    answered: usize,
}

/// `side` unrelated text files removed and as many added, then what the pane
/// does with no further event: see [`walks_after`].
fn walks_after_event(name: &str, side: usize) -> Walked {
    walks_after(&unrelated(name, side), 2 * side)
}

/// What the pane does after the event that left `scratch` as it is, as
/// [`settle`] counts it. The `files` changed are listed unpaired.
fn walks_after(scratch: &Scratch, files: usize) -> Walked {
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let mut pictures = pictures();
    // As a pane already open when the event comes.
    frame.hand_sides(true);
    frame.advance().expect("advance");
    let walked = settle(&mut frame, &mut pictures, Duration::from_secs(600));
    assert_eq!(frame.files().len(), files, "the fixture paired something");
    walked
}

/// `side` text files moved and edited, as git pairs them.
fn moved_edited(scratch: &Scratch, from: &str, to: &str, side: usize, seed: usize) {
    let body = |n: usize, edit: bool| -> String {
        (0..80)
            .map(|line| {
                let word = if edit && line % 20 == 0 {
                    "edited"
                } else {
                    "kept"
                };
                format!("{seed:04} {n:04} {line:03} {word}\n")
            })
            .collect()
    };
    for n in 0..side {
        scratch.write(&format!("{from}/{n:04}.txt"), body(n, false));
    }
    scratch.commit_all(&format!("{from} written"));
    for n in 0..side {
        std::fs::remove_file(scratch.path_of(&format!("{from}/{n:04}.txt"))).expect("remove");
        scratch.write(&format!("{to}/{n:04}.txt"), body(n, true));
    }
}

/// One event as the shell paints it, with the places row open beside the pane
/// when `places` is given: the walk, `score_pairs`, then the row, which a
/// filesystem event alone makes stale. What the pane walked and shows paired.
fn shell_event(scratch: &Scratch, places: bool) -> (Walked, usize) {
    let worktree = scratch.worktree();
    let (at, named) = worktree.branch_point().expect("branch point");
    let mut frame = worktree.frame();
    let mut aside = places.then(|| {
        let mut made = worktree.frame();
        made.stand(vigia_core::Standing::Since { at, named });
        made
    });
    let mut pictures = pictures();
    frame.hand_sides(true);
    frame.advance().expect("advance");
    pictures.score_pairs(&frame);
    if let Some(aside) = &mut aside {
        aside.advance().expect("places row");
    }
    let walked = settle(&mut frame, &mut pictures, Duration::from_secs(120));
    let paired = frame
        .files()
        .iter()
        .filter(|change| matches!(change.kind, ChangeKind::Renamed { .. }))
        .count();
    (walked, paired)
}

#[test]
fn places_row_batch() {
    const SIDE: usize = 300;
    let scratch = Scratch::new("rename-places-row-batch");
    scratch.write("base.txt", "one\n");
    scratch.commit_all("base");
    scratch.git(&["branch", "-M", "main"]);
    scratch.git(&["checkout", "-q", "-b", "work"]);
    // On the branch, so only the places row sees them.
    moved_edited(&scratch, "branch-old", "branch-new", SIDE, 1);
    scratch.commit_all("moved on the branch");
    // In the working tree, which the pane and the row both see.
    moved_edited(&scratch, "old", "new", SIDE, 2);

    let (alone, paired) = shell_event(&scratch, false);
    assert_eq!(paired, SIDE, "the pane alone paired {paired} of {SIDE}");
    let (beside, paired) = shell_event(&scratch, true);
    assert_eq!(
        paired, SIDE,
        "with the places row open the pane paired {paired} of {SIDE}"
    );
    // How many batches the worker's answers arrive in is timing, so only the
    // walks that are not answers are compared.
    let own = |walked: &Walked| walked.walks - walked.after_answers;
    assert!(
        own(&beside) <= own(&alone),
        "the places row cost the pane {} walks of its own, against {} alone",
        own(&beside),
        own(&alone)
    );
}

/// Forty binaries moved, edited a tenth, and staged.
fn staged_moves(scratch: &Scratch) {
    let olds: Vec<Vec<u8>> = (0..40).map(|n| noise(100 + n, 2_000)).collect();
    for (n, old) in olds.iter().enumerate() {
        scratch.write(&format!("old/{n:02}.bin"), old);
    }
    scratch.commit_all("initial");
    for (n, old) in olds.iter().enumerate() {
        std::fs::remove_file(scratch.path_of(&format!("old/{n:02}.bin"))).expect("remove");
        scratch.write(&format!("new/{n:02}.bin"), tail_changed(old, 0.1));
    }
    scratch.git(&["add", "-A"]);
}

/// The staged count beside a pane that shows the same moves paired.
#[test]
fn staged_count_pairs() {
    let scratch = Scratch::new("rename-staged-count-pairs");
    staged_moves(&scratch);
    let worktree = scratch.worktree();
    // The pane on the staged run, settled with no further event.
    let mut frame = worktree.frame();
    frame.show_staged(true);
    let mut pictures = pictures();
    frame.hand_sides(true);
    frame.advance().expect("advance");
    settle(&mut frame, &mut pictures, Duration::from_secs(120));
    assert_eq!(frame.files().len(), 40, "the pane did not pair the moves");
    // What the empty pane's count says on the next event, on a frame's budget.
    let counted = worktree
        .count_framed(vigia_core::Origin::Staged, None)
        .expect("count");
    assert_eq!(counted.shown, 40, "the count disagrees with the pane");
}

/// The count alone, as an empty pane makes it, with nothing else pairing.
#[test]
fn staged_count_alone() {
    let scratch = Scratch::new("rename-staged-count-alone");
    staged_moves(&scratch);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let mut pictures = pictures();
    frame.hand_sides(true);
    frame.advance().expect("advance");
    settle(&mut frame, &mut pictures, Duration::from_secs(120));
    assert_eq!(frame.files().len(), 0, "the pane is not empty");
    // As the pane counts: again while the last count left sides, as no event
    // would bring another.
    let mut counts = 0;
    let counted = loop {
        let counted = worktree
            .count_framed(vigia_core::Origin::Staged, None)
            .expect("count");
        counts += 1;
        if !worktree.count_unweighed() || counts == 20 {
            break counted;
        }
    };
    assert_eq!(
        counted.shown, 40,
        "the count of 40 staged moves, after {counts} counts"
    );
    assert!(
        !worktree.count_unweighed(),
        "a count of weighed sides is still owed"
    );
    let again = worktree
        .count_framed(vigia_core::Origin::Staged, None)
        .expect("count");
    assert_eq!(again.shown, 40, "a count with nothing owed");
    assert!(
        !worktree.count_unweighed(),
        "a count with nothing left owes another"
    );
}

/// A staged move too large for the count's budget to weigh: the count stops
/// owing a walk once one more would weigh nothing.
#[test]
fn staged_count_unaffordable() {
    let scratch = Scratch::new("rename-staged-count-unaffordable");
    let old = noise(7, 300_000);
    scratch.write("old/big.bin", &old);
    scratch.commit_all("initial");
    std::fs::remove_file(scratch.path_of("old/big.bin")).expect("remove");
    scratch.write("new/big.bin", tail_changed(&old, 0.1));
    scratch.git(&["add", "-A"]);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let mut pictures = pictures();
    frame.hand_sides(true);
    frame.advance().expect("advance");
    settle(&mut frame, &mut pictures, Duration::from_secs(120));
    let mut counts = 0;
    while counts < 5 {
        worktree
            .count_framed(vigia_core::Origin::Staged, None)
            .expect("count");
        counts += 1;
        if !worktree.count_unweighed() {
            break;
        }
    }
    assert!(
        !worktree.count_unweighed(),
        "a count still owed another after {counts} counts that weighed nothing new"
    );
}

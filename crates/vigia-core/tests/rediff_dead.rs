//! A panic on the diff worker costs the worker and not the pane. On its own
//! because the armed panic belongs to the whole process.

mod support;

use std::sync::mpsc::channel;
use std::time::Duration;

use support::{Scratch, index_of, png};
use vigia_core::{Freshness, Rediff, Stage, panic_next};

#[test]
fn dead_worker_falls_back() {
    let scratch = Scratch::new("rediff-dead");
    scratch.write("large.txt", "a line\n".repeat(8_000));
    scratch.commit_all("base");
    let write = |text: &str| {
        scratch.write("large.txt", format!("{}{text}\n", "a line\n".repeat(8_000)));
    };
    write("first");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let (tx, wakes) = channel();
    frame.hand_to(Rediff::start(
        worktree.workdir().to_path_buf(),
        |_| Box::new(()),
        move || {
            let _ = tx.send(());
        },
    ));
    frame.advance().expect("advance");
    std::panic::set_hook(Box::new(|_| {
        assert!(
            vigia_core::catching(),
            "the pane's hook would have ended it"
        );
    }));
    panic_next(Stage::Rediff);
    let at = index_of(&frame, "large.txt");
    frame.diff(at).expect("diff");
    wakes
        .recv_timeout(Duration::from_secs(30))
        .expect("the pane is woken, or the file stays unread");
    drop(std::panic::take_hook());
    for text in ["first", "second"] {
        write(text);
        frame.advance().expect("advance");
        frame.open_window().expect("open");
        let (_, diff) = frame.diff(at).expect("diff");
        assert_eq!(diff.freshness, Freshness::Current);
        assert_eq!(diff.added, 1, "{text} was not read on the frame");
        frame.close_window();
    }
    dead_worker_reads_rows(&scratch, &mut frame);
    dead_worker_sizes_nothing();
    dead_worker_counts_nothing();
    dead_worker_compares_nothing();
}

fn dead_worker_reads_rows(scratch: &Scratch, frame: &mut vigia_core::Frame) {
    scratch.write("new.txt", "one\n");
    frame.advance().expect("advance");
    frame.count_for(Duration::ZERO);
    let at = index_of(frame, "new.txt");
    frame.open_window().expect("open");
    let (_, diff, added) = frame.row_diff_with(at, |diff| diff.added).expect("row");
    assert_eq!((diff.freshness, added), (Freshness::Current, 1));
    frame.close_window();
}

/// The files a dead worker had yet to count are counted by the paint it woke.
/// Called as the one below.
fn dead_worker_counts_nothing() {
    let scratch = Scratch::new("rediff-dead-counts");
    for n in 0..9 {
        scratch.write(&format!("{n}.txt"), "one\n");
    }
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let (tx, wakes) = channel();
    frame.hand_to(Rediff::start(
        worktree.workdir().to_path_buf(),
        |_| Box::new(()),
        move || {
            let _ = tx.send(());
        },
    ));
    frame.count_for(Duration::ZERO);
    frame.advance().expect("advance");
    std::panic::set_hook(Box::new(|_| {}));
    panic_next(Stage::Rediff);
    let mut total = || {
        frame.open_window().expect("open");
        let total = frame.churn().expect("churn");
        frame.close_window();
        total.map(|total| total.added)
    };
    assert_eq!(total(), None, "counted on the paint");
    wakes
        .recv_timeout(Duration::from_secs(30))
        .expect("the pane is woken, or it counts for good");
    drop(std::panic::take_hook());
    assert_eq!(total(), Some(9));
}

/// The images a dead worker left unsized are sized with their count. Called by
/// the test above, whose armed panic it shares.
fn dead_worker_sizes_nothing() {
    let scratch = Scratch::new("rediff-dead-images");
    for n in 0..3 {
        scratch.write(&format!("{n}.png"), png(40, 30, n));
    }
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let (tx, wakes) = channel();
    frame.hand_to(Rediff::start(
        worktree.workdir().to_path_buf(),
        |_| Box::new(()),
        move || {
            let _ = tx.send(());
        },
    ));
    frame.measure_rows(|text| vigia_core::Breadth {
        columns: text.len(),
        indent: 0,
    });
    frame.advance().expect("advance");
    std::panic::set_hook(Box::new(|_| {}));
    panic_next(Stage::Rediff);
    let mut sized = || {
        frame.open_window().expect("open");
        frame.height(|_, _| 1).expect("height");
        let sized = (0..3).filter(|at| frame.picture(*at).is_some()).count();
        frame.close_window();
        sized
    };
    assert_eq!(sized(), 0, "sized on the paint");
    wakes
        .recv_timeout(Duration::from_secs(30))
        .expect("the pane is woken, or the sizes stay unread");
    drop(std::panic::take_hook());
    assert_eq!(sized(), 3, "the paint it woke did not size them");
}

/// A large file a dead worker had yet to compare is compared by the next walk.
/// Called as the ones above.
fn dead_worker_compares_nothing() {
    let scratch = Scratch::new("rediff-dead-compared");
    let body = "a line of text\n".repeat(100_000);
    scratch.write("large.txt", &body);
    scratch.commit_all("base");
    scratch.wait_settled();
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let (tx, wakes) = channel();
    frame.hand_to(Rediff::start(
        worktree.workdir().to_path_buf(),
        |_| Box::new(()),
        move || {
            let _ = tx.send(());
        },
    ));
    // The first walk may be in doubt about the file, and the read below is the
    // one that ends the worker.
    let hold = |frame: &vigia_core::Frame, held| frame.worker().expect("a worker").hold(held);
    hold(&frame, true);
    frame.advance().expect("advance");
    scratch.write("large.txt", &body);
    frame.advance().expect("advance");
    assert_eq!(frame.files().len(), 1);
    std::panic::set_hook(Box::new(|_| {}));
    panic_next(Stage::Rediff);
    hold(&frame, false);
    wakes
        .recv_timeout(Duration::from_secs(30))
        .expect("the pane is woken, or the file stays listed");
    drop(std::panic::take_hook());
    frame.open_window().expect("open");
    frame.close_window();
    let now = std::time::SystemTime::now();
    assert_eq!(frame.settles_in(now), Some(Duration::ZERO));
    frame.advance_if_settled(now).expect("advance");
    assert_eq!(frame.files().len(), 0);
}

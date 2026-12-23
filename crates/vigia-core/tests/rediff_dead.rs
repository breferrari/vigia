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
    dead_worker_sizes_nothing();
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

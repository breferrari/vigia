//! A panic on the diff worker costs the worker and not the pane. On its own
//! because the armed panic belongs to the whole process.

mod support;

use std::sync::mpsc::channel;
use std::time::Duration;

use support::{Scratch, index_of};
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
}

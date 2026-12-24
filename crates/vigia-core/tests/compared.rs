//! A large file whose length the index holds is read by the worker to say
//! whether it changed, and the walk answers without it.

mod support;

use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, SystemTime};

use support::{Scratch, index_of};
use vigia_core::{Frame, Freshness, Rediff, Worktree};

const PATIENCE: Duration = Duration::from_secs(30);
/// Longer than the worker takes to read one of these files.
const QUIET: Duration = Duration::from_secs(1);
const FILE: &str = "large.txt";

/// A body past what the walk reads itself, of one length whatever `word` is.
fn body(word: &str, end: &str) -> String {
    assert_eq!(word.len(), 5);
    let mut text = format!("a line of text{end}").repeat(100_000);
    text.replace_range(0..5, word);
    text
}

fn committed(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    // Older than the index, or the first walk is in doubt about it.
    let old = SystemTime::now() - Duration::from_secs(60);
    scratch.write_at(FILE, body("first", "\n"), old);
    scratch.commit_all("base");
    scratch.wait_settled();
    scratch
}

/// A walked frame with a worker, and the worker's wakes.
fn frame(worktree: &Worktree) -> (Frame<'_>, Receiver<()>) {
    let (tx, wakes) = channel();
    let mut frame = worktree.frame();
    frame.hand_to(Rediff::start(
        worktree.workdir().to_path_buf(),
        |_| Box::new(()),
        move || {
            let _ = tx.send(());
        },
    ));
    frame.advance().expect("advance");
    (frame, wakes)
}

fn hold(frame: &Frame, held: bool) {
    frame.worker().expect("a worker").hold(held);
}

fn listed<'f>(frame: &'f Frame) -> Vec<&'f str> {
    frame.files().iter().map(|file| &*file.path).collect()
}

/// A paint that draws every file: how fresh each is.
fn paint(frame: &mut Frame) -> Vec<Freshness> {
    frame.open_window().expect("open");
    let drawn = (0..frame.files().len())
        .map(|at| frame.diff(at).expect("diff").1.freshness)
        .collect();
    frame.close_window();
    drawn
}

/// What the pane's loop does on a wake: a paint, then a walk if one is due.
fn woken(frame: &mut Frame, wakes: &Receiver<()>) {
    wakes.recv_timeout(PATIENCE).expect("no wake");
    paint(frame);
    if frame.settles_in(SystemTime::now()) == Some(Duration::ZERO) {
        frame
            .advance_if_settled(SystemTime::now())
            .expect("advance");
    }
}

/// Paint and walk as the pane does until nothing brings it back.
fn at_rest(frame: &mut Frame, wakes: &Receiver<()>) {
    loop {
        paint(frame);
        if let Some(left) = frame.settles_in(SystemTime::now()) {
            std::thread::sleep(left);
            frame
                .advance_if_settled(SystemTime::now())
                .expect("advance");
        } else if wakes.recv_timeout(QUIET).is_err() {
            // Takes a read that agreed, which wakes nothing.
            paint(frame);
            return;
        }
    }
}

#[test]
fn edit_waits_for_worker() {
    let scratch = committed("compared-edit");
    let worktree = scratch.worktree();
    let (mut frame, wakes) = frame(&worktree);
    assert_eq!(frame.files().len(), 0);
    hold(&frame, true);
    scratch.write(FILE, body("other", "\n"));
    frame.advance().expect("advance");
    assert_eq!(listed(&frame), [FILE]);
    assert_eq!(paint(&mut frame), [Freshness::Pending]);
    hold(&frame, false);
    while paint(&mut frame) != [Freshness::Current] {
        wakes.recv_timeout(PATIENCE).expect("the diff never landed");
    }
    let (_, diff) = frame.diff(0).expect("diff");
    assert_eq!((diff.added, diff.removed), (1, 1));
    at_rest(&mut frame, &wakes);
    assert_eq!(listed(&frame), [FILE]);

    // Read once more after the margin, or once where that was late, and never again.
    let read = frame.stats().compared;
    assert!((1..=2).contains(&read), "read {read} times");
    for _ in 0..5 {
        frame.advance().expect("advance");
        paint(&mut frame);
    }
    assert!(wakes.recv_timeout(QUIET).is_err(), "an idle pane was woken");
    paint(&mut frame);
    assert_eq!(frame.stats().compared, read, "a settled version read again");
}

#[test]
fn same_bytes_leave() {
    let scratch = committed("compared-same");
    let worktree = scratch.worktree();
    let (mut frame, wakes) = frame(&worktree);
    hold(&frame, true);
    scratch.write(FILE, body("first", "\n"));
    frame.advance().expect("advance");
    assert_eq!(
        listed(&frame),
        [FILE],
        "not read yet, so it may have changed"
    );
    let walks = frame.stats().walks;
    hold(&frame, false);
    while !frame.files().is_empty() {
        woken(&mut frame, &wakes);
    }
    assert_eq!(frame.stats().walks, walks + 1, "one walk takes it off");
    at_rest(&mut frame, &wakes);
    assert!(frame.files().is_empty());
}

/// A file staged as the index was written is in doubt, and did not change.
/// Its time is past the index's, so it stays in doubt however slow this is.
#[test]
fn staged_not_listed() {
    let scratch = committed("compared-staged");
    let ahead = SystemTime::now() + Duration::from_secs(600);
    scratch.write_at(FILE, body("other", "\n"), ahead);
    let worktree = scratch.worktree();
    let (mut frame, wakes) = frame(&worktree);
    at_rest(&mut frame, &wakes);
    assert_eq!(listed(&frame), [FILE]);
    hold(&frame, true);
    scratch.git(&["add", FILE]);
    frame.advance().expect("advance");
    assert!(frame.files().is_empty(), "listed before it was read");
    hold(&frame, false);
    assert!(wakes.recv_timeout(QUIET).is_err(), "a wake for nothing");

    // Found though the length and the time are the staged ones.
    scratch.write_at(FILE, body("third", "\n"), ahead);
    frame.advance().expect("advance");
    while frame.files().is_empty() {
        woken(&mut frame, &wakes);
    }
    assert_eq!(listed(&frame), [FILE]);
}

/// Staging an edit moves the blob it is compared with, and not the file.
#[test]
fn staging_reads_again() {
    let scratch = committed("compared-blob");
    let worktree = scratch.worktree();
    let (mut frame, wakes) = frame(&worktree);
    scratch.write(FILE, body("other", "\n"));
    frame.advance().expect("advance");
    at_rest(&mut frame, &wakes);
    assert_eq!(listed(&frame), [FILE]);
    scratch.git(&["add", FILE]);
    frame.advance().expect("advance");
    at_rest(&mut frame, &wakes);
    assert!(frame.files().is_empty());
}

/// Git's answer for a file it converts, and for one it stopped converting.
#[test]
fn conversion_followed() {
    let scratch = Scratch::crlf_worktree("compared-crlf", None);
    scratch.write(FILE, body("first", "\r\n"));
    scratch.commit_all("base");
    scratch.wait_settled();
    let worktree = scratch.worktree();
    let (mut frame, wakes) = frame(&worktree);
    scratch.write(FILE, body("first", "\r\n"));
    frame.advance().expect("advance");
    at_rest(&mut frame, &wakes);
    assert!(frame.files().is_empty(), "the ends of lines were compared");

    scratch.write(".gitattributes", "*.txt -text\n");
    frame.advance().expect("advance");
    at_rest(&mut frame, &wakes);
    let at = index_of(&frame, FILE);
    assert_eq!(frame.files()[at].path, FILE);
}

/// What a walk with no worker read is not read again by one with it.
#[test]
fn first_walk_kept() {
    let scratch = committed("compared-first");
    scratch.write(FILE, body("other", "\n"));
    scratch.wait_settled();
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    assert_eq!(listed(&frame), [FILE]);
    let (tx, wakes) = channel();
    frame.hand_to(Rediff::start(
        worktree.workdir().to_path_buf(),
        |_| Box::new(()),
        move || {
            let _ = tx.send(());
        },
    ));
    frame.advance().expect("advance");
    at_rest(&mut frame, &wakes);
    assert_eq!(listed(&frame), [FILE]);
    assert_eq!(frame.stats().compared, 0);
}

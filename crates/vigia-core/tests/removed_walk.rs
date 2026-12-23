//! A worktree removed while its status walk runs. gix classifies the folder as
//! a repository, lists it empty and panics. The walk ends as an error, the pane's
//! walk is taken again, and neither ends the process.
//! One test, because it sets the panic hook.

mod support;

use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use support::{Emptying, Scratch};
use vigia_core::{ChangeOptions, Worktree};

/// Panics a hook as the app's would leave to a catch, and those it would not.
static LEFT: AtomicU32 = AtomicU32::new(0);
static FATAL: AtomicU32 = AtomicU32::new(0);

/// How many panics each walk has to meet.
const MET: u32 = 5;

/// `walk` over and over while `tree` is emptied and filled, until it met enough
/// panics.
fn meets(tree: &Path, aside: &Path, mut walk: impl FnMut()) {
    let before = LEFT.load(Ordering::SeqCst);
    let emptying = Emptying::start(tree, aside.to_path_buf());
    let began = Instant::now();
    while LEFT.load(Ordering::SeqCst) < before + MET {
        assert!(
            began.elapsed() < support::ceiling(Duration::from_secs(60)),
            "no walk met the empty folder, so this proves nothing"
        );
        walk();
    }
    drop(emptying);
}

#[test]
fn removed_walk() {
    let scratch = Scratch::new("removed-walk");
    scratch.write("a.txt", "a\n");
    scratch.commit_all("baseline");
    let tree = scratch.bare_tree();
    let aside = scratch.path_of(".git/aside");
    let worktree = Worktree::discover(&tree).expect("the worktree");

    std::panic::set_hook(Box::new(|info| {
        let count = if vigia_core::left_to_catch(info) {
            &LEFT
        } else {
            eprintln!("{info}");
            &FATAL
        };
        count.fetch_add(1, Ordering::SeqCst);
    }));

    // The pane's walk, and the menu's.
    meets(&tree, &aside, || {
        worktree
            .changes()
            .expect("a walk taken again")
            .for_each(drop);
        assert_eq!(
            worktree.untracked_lost(),
            None,
            "an emptied worktree reads as one whose untracked files cannot be listed"
        );
    });

    // A streamed walk cannot be taken again, so its caller hears of it.
    let mut failed = 0;
    let streamed = || {
        let options = ChangeOptions {
            track_renames: false,
            ..ChangeOptions::default()
        };
        worktree
            .changes_with(options)
            .and_then(|changes| changes.collect::<Result<Vec<_>, _>>())
    };
    meets(&tree, &aside, || {
        if let Err(e) = streamed() {
            assert!(e.to_string().contains("emptied"), "{e}");
            failed += 1;
        }
    });
    assert!(failed > 0, "a walk that panicked reads as a clean worktree");
    streamed().expect("the walk after one that panicked");

    // A submodule's walk runs inside the repository's, under more threads.
    let inner = Scratch::new("removed-walk-inner");
    inner.git(&["commit", "-q", "--allow-empty", "-m", "empty"]);
    let source = inner.root().to_str().expect("a path").to_owned();
    let allow = ["-c", "protocol.file.allow=always"];
    scratch.git(&[&allow[..], &["submodule", "add", "-q", &source, "sub"]].concat());
    scratch.commit_all("submodule");
    let main = scratch.worktree();
    meets(&scratch.path_of("sub"), &aside, || {
        // gix also fails, without a panic, on a `.git` gone before it is opened.
        if let Err(e) = main.changes() {
            assert!(!e.to_string().contains("emptied"), "{e}");
        }
    });
    main.changes()
        .expect("the walk after a submodule was emptied");

    drop(std::panic::take_hook());
    assert_eq!(
        FATAL.load(Ordering::SeqCst),
        0,
        "a panic of the walk is not left to its catch, so it ends the process"
    );
}

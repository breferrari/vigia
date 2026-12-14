//! Throwaway probes for #953. Not for main.

mod support;

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use notify::Watcher as _;
use support::Scratch;
use vigia_core::Others;

const ROUNDS: usize = 100;

/// Whether `want` is reported within two seconds.
fn heard(rx: &mpsc::Receiver<notify::Result<notify::Event>>, want: &Path) -> bool {
    let deadline = Instant::now() + Duration::from_secs(2);
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(Ok(event)) if event.paths.iter().any(|path| path == want) => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    false
}

/// Unwatch then watch `folder` in one batch, going on past a failed op as
/// `change_paths` does. 1 when the unwatch failed.
fn rewatch(watcher: &mut notify::RecommendedWatcher, folder: &Path) -> usize {
    let mut ops = vec![
        notify::PathOp::unwatch(folder),
        notify::PathOp::watch_non_recursive(folder),
    ];
    let mut failed = 0;
    while !ops.is_empty() {
        let Err(error) = watcher.update_paths(ops) else {
            break;
        };
        match error.origin {
            Some(notify::PathOp::Unwatch(_)) => failed = 1,
            Some(_) => {}
            None => break,
        }
        ops = error.remaining;
    }
    failed
}

/// A watched folder deleted and made again, then unwatched and watched again in
/// one batch, as the arming thread does: is a child made after that heard?
#[test]
fn probe_notify() {
    let base = std::env::temp_dir().join(format!("probe953-{}", std::process::id()));
    let mut lost = 0;
    let mut lost_waited = 0;
    let mut unwatch_failed = 0;
    for round in 0..ROUNDS {
        let common = base.join(format!("r{round}"));
        let folder = common.join("worktrees");
        std::fs::create_dir_all(&folder).expect("mkdir");
        let (tx, rx) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(tx).expect("watcher");
        watcher
            .update_paths(vec![
                notify::PathOp::watch_non_recursive(&common),
                notify::PathOp::watch_non_recursive(&folder),
            ])
            .expect("watch");
        // Remade with no time for the watcher's thread to see the delete.
        std::fs::remove_dir(&folder).expect("rmdir");
        std::fs::create_dir(&folder).expect("mkdir again");
        unwatch_failed += rewatch(&mut watcher, &folder);
        while rx.try_recv().is_ok() {}
        let child = folder.join("three");
        std::fs::create_dir(&child).expect("child");
        if !heard(&rx, &child) {
            lost += 1;
        }
        // The same, with the watcher's thread given time to see the delete
        // before the rewatch.
        std::fs::remove_dir(&child).expect("rm child");
        std::fs::remove_dir(&folder).expect("rmdir");
        std::fs::create_dir(&folder).expect("mkdir again");
        std::thread::sleep(Duration::from_millis(100));
        unwatch_failed += rewatch(&mut watcher, &folder);
        while rx.try_recv().is_ok() {}
        let child = folder.join("four");
        std::fs::create_dir(&child).expect("child");
        if !heard(&rx, &child) {
            lost_waited += 1;
        }
    }
    let _ = std::fs::remove_dir_all(&base);
    eprintln!(
        "probe_notify: lost {lost} of {ROUNDS} at once, {lost_waited} of {ROUNDS} after 100 ms; unwatch failed {unwatch_failed} of {}",
        ROUNDS * 2
    );
    assert_eq!(
        (lost, lost_waited),
        (0, 0),
        "a child of the remade folder was not heard"
    );
}

/// `.git/worktrees` swapped for a new folder holding the same entry, faster than
/// the arming thread wakes: is a worktree added after that listed?
#[test]
fn probe_others() {
    let mut lost = 0;
    let rounds = 20;
    for round in 0..rounds {
        let scratch = Scratch::new(&format!("probe953-{round}"));
        scratch.write("a.txt", "x\n");
        scratch.commit_all("first");
        scratch.git(&["worktree", "add", "-q", "-b", "one", "one"]);
        let scratch = scratch.settled();
        let worktree = scratch.worktree();
        let others = Others::start(
            worktree.workdir(),
            worktree.common_dir(),
            None,
            |_| false,
            || {},
        );
        let until = |count: usize, secs: u64| {
            let deadline = Instant::now() + Duration::from_secs(secs);
            while others.list().len() != count {
                if Instant::now() > deadline {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            true
        };
        assert!(until(1, 10), "never listed the first worktree");
        std::thread::sleep(Duration::from_millis(800));
        let folder: PathBuf = worktree.common_dir().join("worktrees");
        let aside = worktree.common_dir().join("worktrees.aside");
        std::fs::rename(&folder, &aside).expect("aside");
        std::fs::create_dir(&folder).expect("remake");
        std::fs::rename(aside.join("one"), folder.join("one")).expect("move back");
        std::fs::remove_dir(&aside).expect("rm aside");
        std::thread::sleep(Duration::from_millis(800));
        scratch.git(&["worktree", "add", "-q", "-b", "two", "two"]);
        if !until(2, 10) {
            lost += 1;
            eprintln!("round {round}: heard {:?}", others.heard());
        }
    }
    eprintln!("probe_others: lost {lost} of {rounds}");
    assert_eq!(lost, 0, "a worktree added after the swap was never listed");
}

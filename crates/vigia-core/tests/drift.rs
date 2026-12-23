//! `Worktree::drift` against `git rev-list --left-right --count`.

mod support;

use support::{Scratch, apart, fetched};
use vigia_core::{Drift, Worktree};

/// A repository on `main` whose upstream is `origin/main`, both at one commit.
fn tracked(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    commit(&scratch, "first");
    scratch.git(&["branch", "-M", "main"]);
    scratch.track("main");
    scratch
}

fn commit(scratch: &Scratch, message: &str) {
    scratch.git(&["commit", "-q", "--allow-empty", "-m", message]);
}

/// What git counts, ahead then behind.
fn by_git(scratch: &Scratch) -> (u32, u32) {
    let said = scratch.git(&["rev-list", "--left-right", "--count", "@{upstream}...HEAD"]);
    let mut counts = said.split_whitespace().map(|n| n.parse().expect("a count"));
    let behind = counts.next().expect("behind");
    (counts.next().expect("ahead"), behind)
}

fn counts(drift: &Drift) -> (u32, u32) {
    (drift.ahead, drift.behind)
}

fn drift(worktree: &Worktree) -> (u32, u32) {
    counts(&worktree.drift(None).expect("an upstream to count against"))
}

#[test]
fn ahead_behind_diverged() {
    let scratch = tracked("drift-diverged");
    let worktree = scratch.worktree();
    let level = worktree.drift(None).expect("an upstream");
    assert!(level.is_level(), "a level branch is not level: {level:?}");
    assert_eq!(level.branch, "main");

    let behind = apart(&scratch, "HEAD", "theirs");
    fetched(&scratch, "main", &behind);
    assert_eq!(drift(&worktree), (0, 1), "one behind");

    commit(&scratch, "ours");
    commit(&scratch, "ours again");
    assert_eq!(drift(&worktree), (2, 1), "both sides moved");
    assert_eq!(drift(&worktree), by_git(&scratch), "git counts otherwise");

    fetched(&scratch, "main", "HEAD");
    assert_eq!(drift(&worktree), (0, 0), "a push levels it");
}

/// Commit dates out of order, where a walk that stops on dates alone counts
/// commits both sides have.
#[test]
fn skewed_dates() {
    let scratch = tracked("drift-skewed");
    // Each later commit is older than the one under it, on both sides.
    for (nth, year) in (2001..2020).rev().enumerate() {
        let date = format!("{year}-01-01T00:00:00 +0000");
        scratch.git_at(
            &date,
            &[
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                &format!("shared {nth}"),
            ],
        );
    }
    let shared = scratch.git(&["rev-parse", "HEAD"]).trim().to_owned();
    scratch.git(&["checkout", "-q", "-b", "theirs"]);
    for date in ["2030-01-01T00:00:00 +0000", "1999-01-01T00:00:00 +0000"] {
        scratch.git_at(date, &["commit", "-q", "--allow-empty", "-m", "theirs"]);
    }
    fetched(&scratch, "main", "theirs");
    scratch.git(&["checkout", "-q", "main"]);
    assert_eq!(scratch.git(&["rev-parse", "HEAD"]).trim(), shared);
    scratch.git_at(
        "1990-01-01T00:00:00 +0000",
        &["commit", "-q", "--allow-empty", "-m", "ours"],
    );

    assert_eq!(by_git(&scratch), (1, 2), "the fixture moved");
    assert_eq!(drift(&scratch.worktree()), (1, 2));
}

#[test]
fn no_upstream() {
    let scratch = tracked("drift-none");
    let worktree = scratch.worktree();
    let none = |why: &str| assert_eq!(worktree.drift(None), None, "{why} counted");

    scratch.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    none("an upstream deleted on the remote");

    scratch.git(&["checkout", "-q", "-b", "alone"]);
    none("a branch with no upstream");

    fetched(&scratch, "main", "HEAD");
    scratch.git(&["checkout", "-q", "--detach"]);
    none("a detached HEAD");

    scratch.git(&["checkout", "-q", "--orphan", "unborn"]);
    none("an unborn branch");
}

/// `git branch -u main` sets the remote to `.`, which names no remote.
#[test]
fn local_upstream() {
    let scratch = tracked("drift-local");
    scratch.git(&["checkout", "-q", "-b", "work", "--track", "main"]);
    commit(&scratch, "on work");

    let worktree = scratch.worktree();
    assert_eq!(drift(&worktree), (1, 0));
    assert_eq!(drift(&worktree), by_git(&scratch));

    // And `b` measures from it, though it is neither `main` nor on a remote.
    scratch.git(&["checkout", "-q", "-b", "top", "--track", "work"]);
    commit(&scratch, "on top");
    let (_, named) = scratch.worktree().branch_point().expect("a branch point");
    assert_eq!(named, "work", "the branch it tracks was passed over");
}

/// `git push -u` writes the config of a repository already open.
#[test]
fn upstream_set_while_open() {
    let scratch = tracked("drift-late");
    scratch.git(&["checkout", "-q", "-b", "late"]);
    commit(&scratch, "on late");
    let worktree = scratch.worktree();
    assert_eq!(worktree.drift(None), None, "it has an upstream already");

    fetched(&scratch, "late", "HEAD~1");
    scratch.git(&["branch", "-q", "--set-upstream-to=origin/late"]);
    assert_eq!(drift(&worktree), (1, 0), "the new upstream was not read");

    scratch.git(&["branch", "--unset-upstream"]);
    assert_eq!(worktree.drift(None), None, "the old upstream was kept");
}

#[test]
fn packed_upstream() {
    let scratch = tracked("drift-packed");
    commit(&scratch, "ours");
    let worktree = scratch.worktree();
    assert_eq!(drift(&worktree), (1, 0));
    scratch.git(&["pack-refs", "--all"]);
    assert_eq!(drift(&worktree), (1, 0), "a packed ref was not found");
}

#[test]
fn unrelated_histories() {
    let scratch = tracked("drift-unrelated");
    commit(&scratch, "second");
    let tree = scratch.git(&["rev-parse", "HEAD^{tree}"]);
    let root = scratch.git(&["commit-tree", tree.trim(), "-m", "another root"]);
    fetched(&scratch, "main", root.trim());
    assert_eq!(drift(&scratch.worktree()), (2, 1));
    assert_eq!(drift(&scratch.worktree()), by_git(&scratch));
}

/// Counts no walk could give come back only when no walk was made.
#[test]
fn same_commits_not_recounted() {
    let scratch = tracked("drift-kept");
    commit(&scratch, "ours");
    let worktree = scratch.worktree();
    let mut marked = worktree.drift(None).expect("an upstream");
    (marked.ahead, marked.behind) = (41, 42);
    let kept = worktree.drift(Some(&marked)).expect("an upstream");
    assert_eq!(counts(&kept), (41, 42), "neither commit moved");

    commit(&scratch, "ours again");
    let moved = worktree.drift(Some(&marked)).expect("an upstream");
    assert_eq!(counts(&moved), (2, 0), "HEAD moved");

    fetched(&scratch, "main", "HEAD");
    let pushed = worktree.drift(Some(&moved)).expect("an upstream");
    assert_eq!(counts(&pushed), (0, 0), "the upstream moved");
}

#[test]
fn any_worktree() {
    let scratch = tracked("drift-worktrees");
    scratch.git(&["worktree", "add", "-q", "-b", "side", "linked"]);
    fetched(&scratch, "side", "HEAD");
    scratch.git(&[
        "-C",
        "linked",
        "branch",
        "-q",
        "--set-upstream-to=origin/side",
    ]);
    scratch.git(&[
        "-C",
        "linked",
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "side",
    ]);
    let behind = apart(&scratch, "HEAD", "theirs");
    fetched(&scratch, "main", &behind);

    let linked = Worktree::discover(scratch.path_of("linked")).expect("discover");
    assert_eq!(drift(&scratch.worktree()), (0, 1), "the main worktree");
    let side = linked.drift(None).expect("an upstream");
    assert_eq!((side.branch.as_str(), counts(&side)), ("side", (1, 0)));
}

/// A shallow clone lacks the parents of its oldest commits.
#[test]
fn shallow_clone() {
    let scratch = tracked("drift-shallow");
    for nth in 0..4 {
        commit(&scratch, &format!("shared {nth}"));
    }
    let from = scratch.file_url();
    scratch.git(&["clone", "-q", "--depth", "1", &from, "shallow"]);
    scratch.configure("shallow");
    scratch.git(&[
        "-C",
        "shallow",
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "ours",
    ]);
    let worktree = Worktree::discover(scratch.path_of("shallow")).expect("discover");
    assert_eq!(drift(&worktree), (1, 0));

    commit(&scratch, "theirs");
    commit(&scratch, "theirs again");
    scratch.git(&["-C", "shallow", "fetch", "-q", "--depth", "1"]);
    let said = scratch.git(&[
        "-C",
        "shallow",
        "rev-list",
        "--left-right",
        "--count",
        "@{upstream}...HEAD",
    ]);
    let (ahead, behind) = drift(&worktree);
    assert_eq!(said.trim(), format!("{behind}\t{ahead}"));

    // The history grows back, and neither commit moves.
    let cut = worktree.drift(None).expect("an upstream");
    scratch.git(&["-C", "shallow", "fetch", "-q", "--unshallow"]);
    let whole = worktree.drift(Some(&cut)).expect("an upstream");
    assert_eq!((whole.head, whole.upstream), (cut.head, cut.upstream));
    assert_eq!(counts(&whole), (1, 2), "the cut history's count was kept");
}

/// With a commit missing, git refuses to count, and a number would be wrong.
#[test]
fn missing_commit() {
    let scratch = tracked("drift-missing");
    commit(&scratch, "shared");
    commit(&scratch, "shared again");
    fetched(&scratch, "main", "HEAD~1");
    commit(&scratch, "ours");
    let worktree = scratch.worktree();
    assert_eq!(drift(&worktree), (2, 0));

    let lost = scratch.git(&["rev-parse", "HEAD~1"]);
    let (folder, file) = lost.trim().split_at(2);
    let object = scratch.path_of(&format!(".git/objects/{folder}/{file}"));
    std::fs::rename(&object, scratch.path_of(".git/aside")).expect("take it away");
    let said = scratch.git_may_fail(&["rev-list", "--count", "@{upstream}...HEAD"]);
    assert_eq!(said, "", "git counted past it");
    assert_eq!(scratch.worktree().drift(None), None, "it was counted");
}

/// `git pull` can merge several branches; git calls the first the upstream.
#[test]
fn first_merge_value() {
    let scratch = tracked("drift-merges");
    let elsewhere = apart(&scratch, "HEAD", "theirs");
    fetched(&scratch, "dev", &elsewhere);
    scratch.git(&["config", "--add", "branch.main.merge", "refs/heads/dev"]);
    assert_eq!(by_git(&scratch), (0, 0), "git takes the first");
    assert_eq!(drift(&scratch.worktree()), (0, 0));

    scratch.git(&["checkout", "-q", "-b", "work", "--track", "main"]);
    scratch.git(&["branch", "dev", &elsewhere]);
    scratch.git(&["config", "--add", "branch.work.merge", "refs/heads/dev"]);
    assert_eq!(drift(&scratch.worktree()), (0, 0), "a local upstream");

    scratch.git(&["config", "--replace-all", "branch.work.merge", "main"]);
    scratch.git(&["config", "--add", "branch.work.merge", "refs/heads/dev"]);
    assert_eq!(by_git(&scratch), (0, 0), "git takes a short name");
    assert_eq!(drift(&scratch.worktree()), (0, 0), "a short name");
}

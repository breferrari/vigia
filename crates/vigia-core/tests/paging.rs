//! The position list: paged or whole, the same list `git log` gives.

mod support;

use std::cell::Cell;

use support::Scratch;
use vigia_core::Worktree;

/// The page sizes a pane asks for, from one row up past the whole history.
const PAGES: [usize; 6] = [1, 2, 3, 4, 7, 1000];

/// A repository whose commits are dated one minute apart, or all at once when
/// `same_time` holds.
struct Dated {
    scratch: Scratch,
    minute: Cell<i64>,
    same_time: bool,
}

impl Dated {
    fn new(name: &str, same_time: bool) -> Self {
        let scratch = Scratch::new(name);
        scratch.git(&["checkout", "-q", "-b", "main"]);
        Self {
            scratch,
            minute: Cell::new(0),
            same_time,
        }
    }

    /// `git` with the next date, for anything that writes a commit.
    fn git(&self, args: &[&str]) {
        if !self.same_time {
            self.minute.set(self.minute.get() + 1);
        }
        let date = format!("{} +0000", 1_700_000_000 + 60 * self.minute.get());
        self.scratch.git_at(&date, args);
    }

    fn commit(&self, name: &str) {
        self.scratch
            .write(&format!("{name}.txt"), format!("{name}\n"));
        self.scratch.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", name]);
    }

    fn branch(&self, name: &str, from: &str) {
        self.scratch.git(&["checkout", "-q", "-b", name, from]);
    }

    fn on(&self, name: &str) {
        self.scratch.git(&["checkout", "-q", name]);
    }

    fn merge(&self, name: &str, branches: &[&str]) {
        let mut args = vec!["merge", "-q", "--no-ff", "-m", name];
        args.extend_from_slice(branches);
        self.git(&args);
    }
}

/// `git log`'s subjects, newest first.
fn logged(scratch: &Scratch) -> Vec<String> {
    scratch
        .git(&["log", "--format=%s"])
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The subjects `commits_from` hands out, a page of `size` at a time.
fn paged(worktree: &Worktree, size: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut after = None;
    for _ in 0..1000 {
        let page = worktree.commits_from(after, size).expect("a page");
        out.extend(page.commits.iter().map(|commit| commit.subject.clone()));
        match page.commits.last() {
            Some(last) if page.more => after = Some(last.id),
            _ => return out,
        }
    }
    panic!("paging by {size} never ended");
}

/// Every page size reads `shape` as `git log` does, at distinct times and at
/// one time for every commit.
fn reads_as_logged(name: &str, shape: impl Fn(&Dated)) {
    for same_time in [false, true] {
        let dated = Dated::new(&format!("{name}-{same_time}"), same_time);
        shape(&dated);
        let logged = logged(&dated.scratch);
        let worktree = Worktree::discover(dated.scratch.root()).expect("discover");
        for size in PAGES {
            assert_eq!(
                paged(&worktree, size),
                logged,
                "{name}, same time {same_time}: pages of {size} are not `git log`"
            );
        }
    }
}

#[test]
fn history_merge() {
    reads_as_logged("history-merge", |d| {
        d.commit("A");
        d.branch("side", "main");
        d.commit("C1");
        d.commit("C2");
        d.on("main");
        d.commit("B1");
        d.commit("B2");
        d.commit("B3");
        d.merge("M", &["side"]);
        d.commit("D");
    });
}

#[test]
fn history_two_merges() {
    reads_as_logged("history-two-merges", |d| {
        d.commit("A");
        d.branch("one", "main");
        d.commit("X1");
        d.branch("two", "main");
        d.commit("Y1");
        d.commit("Y2");
        d.on("main");
        d.commit("B");
        d.merge("M1", &["one"]);
        d.merge("M2", &["two"]);
    });
}

#[test]
fn history_octopus() {
    reads_as_logged("history-octopus", |d| {
        d.commit("A");
        d.branch("p", "main");
        d.commit("P");
        d.branch("q", "main");
        d.commit("Q1");
        d.commit("Q2");
        d.branch("r", "main");
        d.commit("R");
        d.on("main");
        d.commit("B");
        d.merge("O", &["p", "q", "r"]);
    });
}

#[test]
fn history_criss_cross() {
    reads_as_logged("history-criss-cross", |d| {
        d.commit("A");
        d.branch("x", "main");
        d.commit("X1");
        d.branch("y", "main");
        d.commit("Y1");
        d.on("x");
        d.merge("X2", &["y"]);
        d.on("y");
        d.merge("Y2", &["x~1"]);
        d.on("x");
        d.commit("X3");
        d.on("y");
        d.commit("Y3");
        d.on("main");
        d.merge("M", &["x", "y"]);
    });
}

/// A first page asked for again, as the list does on every write, leaves a walk
/// deep in the history where it was: the next page still costs a page.
#[test]
fn history_refresh_keeps_walk() {
    let dated = Dated::new("history-refresh", false);
    for nth in 0..30 {
        dated.commit(&format!("step {nth}"));
    }
    let worktree = Worktree::discover(dated.scratch.root()).expect("discover");
    let mut page = worktree.commits_from(None, 5).expect("a page");
    for _ in 0..3 {
        let last = page.commits.last().expect("a commit").id;
        page = worktree.commits_from(Some(last), 5).expect("a page");
    }
    let last = page.commits.last().expect("a commit").id;
    worktree
        .commits_from(None, 5)
        .expect("the first page again");
    let next = worktree.commits_from(Some(last), 5).expect("the next page");
    assert_eq!(
        next.visited, 5,
        "the page after a refresh walked {} commits to hand back 5",
        next.visited
    );
    assert_eq!(
        next.commits.first().map(|c| c.subject.as_str()),
        Some("step 9")
    );
}

/// A commit on top, as an agent makes, leaves a walk deep in the history where it
/// was: the next page still costs a page.
#[test]
fn history_commit_keeps_walk() {
    let dated = Dated::new("history-on-top", false);
    for nth in 0..30 {
        dated.commit(&format!("step {nth}"));
    }
    let worktree = Worktree::discover(dated.scratch.root()).expect("discover");
    let mut page = worktree.commits_from(None, 5).expect("a page");
    for _ in 0..3 {
        let last = page.commits.last().expect("a commit").id;
        page = worktree.commits_from(Some(last), 5).expect("a page");
    }
    let last = page.commits.last().expect("a commit").id;
    dated.commit("on top");
    worktree
        .commits_from(None, 5)
        .expect("the first page from the new HEAD");
    let next = worktree.commits_from(Some(last), 5).expect("the next page");
    assert_eq!(
        next.visited, 5,
        "the page after a commit on top walked {} commits to hand back 5",
        next.visited
    );
    assert_eq!(
        next.commits.first().map(|c| c.subject.as_str()),
        Some("step 9")
    );
}

/// A resume from a commit HEAD's history does not hold stops walking HEAD's
/// history once it is older than that commit, and carries on from the commit.
#[test]
fn history_foreign_resume() {
    let dated = Dated::new("history-foreign", false);
    for nth in 0..30 {
        dated.commit(&format!("step {nth}"));
    }
    dated.branch("other", "main~29");
    dated.commit("elsewhere");
    let elsewhere = dated.scratch.git(&["rev-parse", "HEAD"]).trim().to_owned();
    dated.on("main");
    let worktree = Worktree::discover(dated.scratch.root()).expect("discover");
    let id = elsewhere.parse().expect("an id");
    let page = worktree.commits_from(Some(id), 5).expect("a page");
    assert!(
        page.visited <= 2,
        "a resume from a newer commit off HEAD's history walked {} commits",
        page.visited
    );
    assert_eq!(
        page.commits
            .iter()
            .map(|c| c.subject.as_str())
            .collect::<Vec<_>>(),
        ["step 0"]
    );
}

/// Four pages of five into the history, as a reader scrolling the list.
fn scrolled(worktree: &Worktree) {
    let mut page = worktree.commits_from(None, 5).expect("a page");
    for _ in 0..3 {
        let last = page.commits.last().expect("a commit").id;
        page = worktree.commits_from(Some(last), 5).expect("a page");
    }
}

/// A merge on top starts the walk again from HEAD, and the list read from there
/// is `git log`; a commit straight on top does not.
#[test]
fn history_merge_restarts() {
    let dated = Dated::new("history-merge-restarts", false);
    for nth in 0..30 {
        dated.commit(&format!("step {nth}"));
        if nth == 10 {
            dated.branch("side", "main");
            dated.commit("side work");
            dated.on("main");
        }
    }
    let worktree = Worktree::discover(dated.scratch.root()).expect("discover");
    scrolled(&worktree);
    dated.commit("on top");
    let head = worktree.head_page(5).expect("a page");
    assert!(
        !head.restarted,
        "a commit straight on top restarted the walk"
    );

    dated.merge("merged side", &["side"]);
    let head = worktree.head_page(5).expect("a page");
    assert!(
        head.restarted,
        "a merge on top kept a walk that skips `side work`"
    );
    let mut read: Vec<String> = head
        .page
        .commits
        .iter()
        .map(|c| c.subject.clone())
        .collect();
    let mut after = head.page.commits.last().map(|c| c.id);
    while let Some(from) = after {
        let page = worktree.commits_from(Some(from), 5).expect("a page");
        read.extend(page.commits.iter().map(|c| c.subject.clone()));
        after = page.commits.last().filter(|_| page.more).map(|c| c.id);
    }
    assert_eq!(
        read,
        logged(&dated.scratch),
        "the list after a merge on top is not `git log`"
    );
}

/// A dropped walk starts again from HEAD on the next page.
#[test]
fn history_drop_restarts() {
    let dated = Dated::new("history-drop", false);
    for nth in 0..30 {
        dated.commit(&format!("step {nth}"));
    }
    let worktree = Worktree::discover(dated.scratch.root()).expect("discover");
    scrolled(&worktree);
    assert!(
        !worktree.head_page(5).expect("a page").restarted,
        "an unmoved HEAD restarted the walk"
    );
    worktree.drop_history();
    let head = worktree.head_page(5).expect("a page");
    assert!(head.restarted, "a dropped walk was still resumed");
    assert_eq!(
        head.page.commits.first().map(|c| c.subject.as_str()),
        Some("step 29")
    );
}

/// Commits on top that a first page holds whole keep the walk; a page's worth
/// starts it again, since the page no longer reaches the rows held.
#[test]
fn history_page_on_top() {
    let dated = Dated::new("history-page-on-top", false);
    for nth in 0..30 {
        dated.commit(&format!("step {nth}"));
    }
    let worktree = Worktree::discover(dated.scratch.root()).expect("discover");
    scrolled(&worktree);
    for nth in 0..4 {
        dated.commit(&format!("four {nth}"));
    }
    assert!(
        !worktree.head_page(5).expect("a page").restarted,
        "four commits on top of a page of five restarted the walk"
    );
    for nth in 0..5 {
        dated.commit(&format!("five {nth}"));
    }
    assert!(
        worktree.head_page(5).expect("a page").restarted,
        "five commits on top of a page of five kept a walk the page cannot reach"
    );
}

/// A shallow clone lists the commits it holds, as `git log` does, and ends there.
#[test]
fn history_shallow_clone() {
    let dated = Dated::new("history-shallow", false);
    for nth in 0..10 {
        dated.commit(&format!("step {nth}"));
    }
    // A file URL, since git ignores `--depth` on a plain local path.
    let root = dated
        .scratch
        .root()
        .display()
        .to_string()
        .replace('\\', "/");
    let source = if root.starts_with('/') {
        format!("file://{root}")
    } else {
        format!("file:///{root}")
    };
    let clone = dated.scratch.root().join("shallow");
    dated.scratch.git(&[
        "clone",
        "-q",
        "--depth",
        "3",
        &source,
        clone.to_str().expect("a UTF-8 path"),
    ]);
    let worktree = Worktree::discover(&clone).expect("discover");
    for size in PAGES {
        assert_eq!(
            paged(&worktree, size),
            ["step 9", "step 8", "step 7"],
            "pages of {size} in a clone of depth 3"
        );
    }
}

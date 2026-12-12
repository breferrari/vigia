//! The view's scroll, position and follow arithmetic, over generated input.
//!
//! One repository per test, many cases over it: these are properties of the
//! view, not of git. `PROPTEST_CASES` raises the case count.

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use proptest::prelude::*;
use proptest::test_runner::{FileFailurePersistence, RngAlgorithm, RngSeed, TestCaseError};
use ratatui::layout::Rect;
use vigia::{Action, App, Body, Pointing, Row, View, body_layout};
use vigia_core::{Frame, Highlighter, History, LineKind, Standing, Worktree};

use support::Scratch;

/// Changed files, of these many lines each, so files differ in height.
const SIZES: [usize; 7] = [1, 40, 3, 120, 9, 2, 61];

/// A case slower than this, times the budget slack, fails.
const CASE_CEILING: Duration = Duration::from_secs(5);

/// Each file changes every tenth line from its sixth, and its last, so a
/// file's heading and its first change are rows apart.
fn fixture(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    let text = |n: usize, edited: bool| -> String {
        (0..n)
            .map(|at| {
                let changed = edited && (at % 10 == 5 || at + 1 == n);
                format!("{} line {at}\n", if changed { "after" } else { "same" })
            })
            .collect()
    };
    for (at, n) in SIZES.iter().enumerate() {
        scratch.write(&format!("f{at}.txt"), text(*n, false));
    }
    scratch.commit_all("base");
    for (at, n) in SIZES.iter().enumerate() {
        scratch.write(&format!("f{at}.txt"), text(*n, true));
    }
    scratch
}

/// Run one case on its own thread, so a case that hangs fails.
fn bounded(
    root: PathBuf,
    case: impl FnOnce(&Worktree) -> Result<(), TestCaseError> + Send + 'static,
) -> Result<(), TestCaseError> {
    let (done, finished) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let worktree = Worktree::discover(&root).expect("discover");
        let _ = done.send(case(&worktree));
    });
    let ceiling = support::budget(CASE_CEILING);
    match finished.recv_timeout(ceiling) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => panic!("a case took longer than {ceiling:?}"),
        Err(RecvTimeoutError::Disconnected) => std::panic::resume_unwind(
            worker
                .join()
                .expect_err("a case that sent nothing panicked"),
        ),
    }
}

fn config() -> ProptestConfig {
    ProptestConfig {
        cases: std::env::var("PROPTEST_CASES")
            .ok()
            .and_then(|raw| raw.parse().ok())
            .unwrap_or(64),
        rng_algorithm: RngAlgorithm::ChaCha,
        rng_seed: RngSeed::Fixed(0x7669_6577),
        max_shrink_time: 30_000,
        failure_persistence: std::env::var_os("PROPTEST_DISABLE_FAILURE_PERSISTENCE")
            .is_none()
            .then(|| {
                Box::new(FileFailurePersistence::Direct(
                    "tests/proptest-regressions/view.txt",
                )) as Box<dyn proptest::test_runner::FailurePersistence>
            }),
        ..ProptestConfig::default()
    }
}

fn layout(app: &App, height: u16, files: usize) -> Body {
    let chrome = app.chrome(
        "fixture",
        None,
        vigia::Stood {
            standing: &Standing::Current,
            now: 0,
        },
        Pointing::default(),
        Default::default(),
        "",
    );
    body_layout(Rect::new(0, 0, 80, height), &chrome, files, files)
}

fn move_action() -> impl Strategy<Value = Action> {
    prop_oneof![
        (-60isize..60).prop_map(Action::Scroll),
        (-3isize..3).prop_map(Action::Page),
        (-3isize..3).prop_map(Action::HalfPage),
        (-3isize..3).prop_map(Action::File),
        Just(Action::Top),
        Just(Action::Bottom),
    ]
}

struct Pane<'a> {
    frame: Frame<'a>,
    app: App,
    highlighter: Highlighter,
    history: History,
    height: u16,
}

impl<'a> Pane<'a> {
    fn new(worktree: &'a Worktree, height: u16) -> Self {
        let mut frame = worktree.frame();
        frame.advance().expect("advance");
        Self {
            frame,
            app: App::new(),
            highlighter: Highlighter::eager(),
            history: History::new(),
            height,
        }
    }

    fn body(&self) -> Body {
        let files = self.frame.files().len();
        layout(&self.app, self.height, files)
    }

    fn apply(&mut self, action: Action) {
        let rows = self.body().diff;
        self.app
            .apply(action, &mut self.frame, rows)
            .expect("apply");
    }

    fn view(&mut self) -> View {
        let body = self.body();
        self.app
            .view(&mut self.frame, &mut self.highlighter, &self.history, body)
            .expect("view")
    }
}

#[test]
fn scroll_round_trip() {
    let scratch = fixture("view-round-trip");
    let root = scratch.root().to_path_buf();
    proptest!(config(), |(
        before in proptest::collection::vec(move_action(), 0..6),
        by in (-80isize..80).prop_filter("a move", |by| *by != 0),
        height in 8u16..60,
    )| {
        bounded(root.clone(), move |worktree| {
            let mut pane = Pane::new(worktree, height);
            for action in before {
                pane.apply(action);
            }
            let start = pane.view().rows_above;
            pane.apply(Action::Scroll(by));
            let moved = pane.view().rows_above;
            // Only a scroll that moved its whole distance can be undone by the same.
            prop_assert!(
                (moved as isize - start as isize).abs() <= by.abs(),
                "scroll {} moved from {} to {}", by, start, moved
            );
            prop_assume!(moved as isize == start as isize + by);
            pane.apply(Action::Scroll(-by));
            prop_assert_eq!(pane.view().rows_above, start, "scroll {} and back did not return", by);
            Ok(())
        })?;
    });
}

#[test]
fn position_in_content() {
    let scratch = fixture("view-in-content");
    let root = scratch.root().to_path_buf();
    proptest!(config(), |(
        actions in proptest::collection::vec(move_action(), 1..12),
        height in 8u16..60,
    )| {
        bounded(root.clone(), move |worktree| {
            let mut pane = Pane::new(worktree, height);
            for action in &actions {
                pane.apply(*action);
                let height = pane.body().diff;
                let view = pane.view();
                prop_assert!(!view.rows.is_empty(), "nothing drawn after {:?}", actions);
                // A full screen while the diff is taller than it. No line here
                // wraps, so a row is a screen row.
                prop_assert!(
                    view.rows.len() >= height.min(view.total_rows),
                    "{} rows drawn on {} after {:?}", view.rows.len(), height, actions
                );
                // No blank rows under the last one while the diff could fill them.
                prop_assert!(
                    view.rows_above + height.min(view.total_rows) <= view.total_rows,
                    "{} rows above of {} on {} rows after {:?}",
                    view.rows_above, view.total_rows, height, actions
                );
            }
            Ok(())
        })?;
    });
}

#[test]
fn follow_on_screen() {
    let scratch = fixture("view-follow");
    let root = scratch.root().to_path_buf();
    proptest!(config(), |(
        before in proptest::collection::vec(move_action(), 0..6),
        target in 0..SIZES.len(),
        height in 8u16..60,
    )| {
        bounded(root.clone(), move |worktree| {
            let mut pane = Pane::new(worktree, height);
            for action in before {
                pane.apply(action);
            }
            if !pane.app.following() {
                pane.apply(Action::ToggleFollow);
            }
            let path = pane.frame.files()[target].path.clone();
            prop_assert!(pane.app.follow(&path, &pane.frame), "follow did not jump to {}", path);
            // Follow lands on the change where the pane holds the hunk's
            // header, its three context lines and the change; else on the
            // heading. Twice, since it has to stay there.
            let room = pane.body().diff >= 5;
            for _ in 0..2 {
                let view = pane.view();
                prop_assert_eq!(view.top.file, target, "following {} drew another file", path);
                let mut current = path.clone();
                let changed = view.rows.iter().any(|row| match row {
                    Row::File(entry) => {
                        current = entry.path.clone();
                        false
                    }
                    Row::Line { kind: LineKind::Added | LineKind::Removed, .. } => current == path,
                    _ => false,
                });
                prop_assert!(!room || changed, "following {} drew none of its changes", path);
            }
            Ok(())
        })?;
    });
}

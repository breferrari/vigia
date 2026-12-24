//! The marks for commits ahead of and behind the upstream: the thread that
//! counts them, and the header that draws them.

#[path = "../../vigia-core/tests/support/mod.rs"]
mod core_support;
mod support;

use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use core_support::{Scratch, wait_for};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use vigia::drift::{Drifts, Recount};
use vigia::{Beat, Chrome, Glyphs, Theme, View, regions, render};
use vigia_core::Drift;

/// A branch one commit ahead of `origin/main`.
fn tracked(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.git(&["commit", "-q", "--allow-empty", "-m", "first"]);
    scratch.git(&["branch", "-M", "main"]);
    scratch.track("main");
    scratch.git(&["commit", "-q", "--allow-empty", "-m", "ours"]);
    scratch
}

/// The same, counted: the scratch, the count, what asks for another, and how
/// often the pane was woken.
fn counted(name: &str) -> (Scratch, Drifts, Recount, Arc<AtomicU64>) {
    let scratch = tracked(name);
    let woken = Arc::new(AtomicU64::new(0));
    let wakes = Arc::clone(&woken);
    let (drifts, recount) = Drifts::start(scratch.root().to_path_buf(), move || {
        wakes.fetch_add(1, Ordering::Relaxed);
    });
    recount.ask();
    reaches(&drifts, Some((1, 0)));
    (scratch, drifts, recount, woken)
}

/// Wait for the count to read `want`, ahead then behind.
fn reaches(drifts: &Drifts, want: Option<(u32, u32)>) {
    wait_for(&format!("never read {want:?}"), || {
        drifts.current().map(|drift| (drift.ahead, drift.behind)) == want
    });
}

#[test]
fn unmoved_counts_draw_nothing() {
    let (scratch, drifts, recount, woken) = counted("marks-wakes");
    // The follow-up read, 100 ms after the first, wakes nothing either.
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(woken.load(Ordering::Relaxed), 1, "one count, one wake");

    // Another branch's fetch.
    scratch.git(&["update-ref", "refs/remotes/origin/other", "HEAD"]);
    recount.ask();
    // An amend: another commit, as many ahead.
    let was = drifts.current().expect("counted").head;
    scratch.git(&[
        "commit",
        "-q",
        "--amend",
        "--allow-empty",
        "-m",
        "ours, again",
    ]);
    recount.ask();
    wait_for("the amend was never counted", || {
        drifts.current().is_some_and(|drift| drift.head != was)
    });
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        woken.load(Ordering::Relaxed),
        1,
        "the pane drew what it drew already"
    );

    scratch.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    recount.ask();
    reaches(&drifts, Some((0, 0)));
    wait_for("a push woke nothing", || woken.load(Ordering::Relaxed) == 2);
}

/// A ref written just after its folder sends no event of its own on Linux, so
/// one ask reads twice. The wake runs on the counting thread between the two
/// reads, so a ref it writes is there for the second alone.
#[test]
fn read_again() {
    let scratch = tracked("marks-again");
    let root = scratch.root().to_path_buf();
    let written = AtomicBool::new(false);
    let (drifts, recount) = Drifts::start(root.clone(), move || {
        if !written.swap(true, Ordering::Relaxed) {
            let args = ["update-ref", "refs/remotes/origin/main", "HEAD"];
            let status = Command::new("git").args(args).current_dir(&root).status();
            assert!(status.expect("git").success());
        }
    });
    recount.ask();
    reaches(&drifts, Some((0, 0)));
}

/// Drawing takes the stored count: nothing in it reads the repository for one.
#[test]
fn drift_off_the_frame() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut folders = vec![src.join("render")];
    let mut files = vec![src.join("render.rs"), src.join("app.rs")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("a source folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                folders.push(path);
            } else {
                files.push(path);
            }
        }
    }
    assert!(files.len() > 10, "the scan found {} files", files.len());
    for file in files {
        let source = std::fs::read_to_string(&file).expect("a source file");
        for call in [".drift(", "upstream_id(", "Drifts::start("] {
            assert!(!source.contains(call), "{} calls {call}", file.display());
        }
    }
}

/// A pane whose watch could not be armed asks once and drops the asker.
#[test]
fn counted_without_a_watch() {
    let (scratch, ..) = counted("marks-unwatched");
    let (drifts, recount) = Drifts::start(scratch.root().to_path_buf(), || {});
    recount.ask();
    drop(recount);
    reaches(&drifts, Some((1, 0)));
}

fn header_on(theme: &Theme, width: u16, chrome: &Chrome) -> (String, TestBackend) {
    header_of(&view(), theme, width, chrome)
}

fn header_of(view: &View, theme: &Theme, width: u16, chrome: &Chrome) -> (String, TestBackend) {
    let mut terminal = Terminal::new(TestBackend::new(width, 8)).expect("terminal");
    terminal
        .draw(|frame| {
            let area = frame.area();
            render(
                frame.buffer_mut(),
                area,
                view,
                theme,
                Glyphs::Braille,
                chrome,
            );
        })
        .expect("draw");
    let backend = terminal.backend().clone();
    let row = support::rows_of(backend.buffer(), Rect::new(0, 0, width, 1)).remove(0);
    (row, backend)
}

fn header(width: u16, chrome: &Chrome) -> String {
    header_on(&Theme::default(), width, chrome).0
}

fn view() -> View {
    let mut view = View::default();
    view.files = 2;
    view
}

/// `app` on `branch`, beside another worktree, `ahead` and `behind`.
fn on(branch: &str, ahead: u32, behind: u32) -> Chrome {
    Chrome {
        worktree: "app".to_owned(),
        branch: Some(branch.to_owned()),
        drift: Some(Drift::counted(branch, ahead, behind)),
        position: "current".to_owned(),
        pulse: Some(Beat {
            cells: "⣀⣀⣀⣀".to_owned(),
            hot: false,
        }),
        ..Chrome::default()
    }
}

#[test]
fn marks_after_the_branch() {
    for (ahead, behind, marks) in [(2, 0, "⇡2"), (0, 1, "⇣1"), (2, 1, "⇡2⇣1")] {
        let row = header(100, &on("main", ahead, behind));
        assert!(row.contains(&format!("· main {marks} ·")), "{row:?}");
    }
    let mut level = on("main", 0, 0);
    let row = header(100, &level);
    assert!(
        row.contains("· main ·"),
        "a level branch drew marks: {row:?}"
    );
    level.drift = None;
    assert_eq!(row, header(100, &level), "level is not drawn as uncounted");
}

#[test]
fn marks_capped() {
    for (count, said) in [(99, "⇡99⇣99 "), (100, "⇡99+⇣99+ "), (u32::MAX, "⇡99+⇣99+ ")]
    {
        let row = header(100, &on("main", count, count));
        assert!(row.contains(said), "{count} drew {row:?}");
    }
}

/// The branch on screen moves before the count does.
#[test]
fn checkout_hides_old_marks() {
    let mut chrome = on("main", 2, 1);
    chrome.branch = Some("other".to_owned());
    let row = header(100, &chrome);
    assert!(!row.contains('⇡') && !row.contains('⇣'), "{row:?}");
    chrome.branch = None;
    assert!(!header(100, &chrome).contains('⇡'), "no branch, but marks");
}

#[test]
fn marks_take_their_colours() {
    let theme = Theme::default();
    for pulse in [true, false] {
        let mut chrome = on("main", 2, 1);
        if !pulse {
            chrome.pulse = None;
        }
        let (_, backend) = header_on(&theme, 100, &chrome);
        let cell = |glyph: &str| {
            let cells = (0..100).map(|x| backend.buffer()[(x, 0)].clone());
            let mut found = cells.skip_while(|cell| cell.symbol() != glyph);
            (
                found.next().expect("a mark").fg,
                found.next().expect("a count").fg,
            )
        };
        let (added, kind) = (theme.added.fg.unwrap(), theme.kind.fg.unwrap());
        assert_eq!(cell("⇡"), (added, added), "ahead, pulse {pulse}");
        assert_eq!(cell("⇣"), (kind, kind), "behind, pulse {pulse}");
    }
}

/// Which parts of the header a row holds, in the order they are given up.
fn held(row: &str, branch: &str, token: &str) -> [bool; 7] {
    [
        row.contains('⣀'),
        row.contains(token),
        row.contains("2 changed"),
        row.contains('⇡'),
        row.contains(branch),
        row.contains('▾') && row.contains("app ▾"),
        row.contains("app"),
    ]
}

/// Narrowing gives up the pulse, `current`, the counts, the marks, the branch,
/// the chevron and the name, in that order and never one of them early.
#[test]
fn marks_ladder() {
    for branch in ["main", "issue-1045-ahead-behind"] {
        let chrome = on(branch, 2, 1);
        let mut offered = chrome.clone();
        offered.tray.offered = true;
        let mut seen = [false; 8];
        for width in 1..=120 {
            let row = header(width, &chrome);
            let entry = header(width, &offered);
            if entry.contains("notes ▾") {
                let (had, kept) = (
                    held(&row, branch, "current"),
                    held(&entry, branch, "current"),
                );
                // The pulse and the counts give way to it, and nothing else.
                for part in [1, 3, 4, 6] {
                    assert!(
                        kept[part] || !had[part],
                        "at {width}: {row:?} became {entry:?}"
                    );
                }
            } else {
                assert_eq!(entry, row, "at {width}");
            }
            // With the pulse drawn the chevron follows its cells.
            let mut parts = held(&row, branch, "current");
            parts[5] |= parts[0];
            let lost = parts.iter().take_while(|part| !**part).count();
            // Below the word's own width the name can be cut or absent.
            if lost < 7 {
                assert!(
                    parts[lost..].iter().all(|part| *part),
                    "at {width} something outlived what should outlast it: {row:?}"
                );
            }
            seen[lost] = true;
        }
        for (rung, part) in ["pulse", "current", "counts", "marks"].iter().enumerate() {
            assert!(seen[rung], "{branch}: no width gives up {part} next");
        }
        assert!(seen[4], "{branch}: the marks never go before the branch");
    }
}

/// The entry is there while the total is still being counted, and the whole word
/// `counting` with it.
#[test]
fn entry_beside_counting() {
    let mut chrome = on("main", 0, 0);
    chrome.pulse = None;
    chrome.tray.offered = true;
    let mut view = view();
    view.counting = true;
    let row = |width| header_of(&view, &Theme::default(), width, &chrome).0;
    let words = |width| {
        let row = row(width);
        row.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    assert_eq!(words(40), "app · main notes ▾ counting");
    assert_eq!(
        words(80),
        "app · main · current ▾ · 2 changed notes ▾ counting"
    );
}

/// Standing elsewhere, the position outlives the branch and so the marks.
#[test]
fn marks_beside_a_position() {
    let mut chrome = on("main", 2, 1);
    chrome.position = "since v1".to_owned();
    chrome.pulse = None;
    let mut states = Vec::new();
    for width in (1..=120).rev() {
        let row = header(width, &chrome);
        let parts = (
            row.contains("2 changed"),
            row.contains('⇡'),
            row.contains("main"),
            row.contains("since v1"),
        );
        if states.last() != Some(&parts) {
            states.push(parts);
        }
    }
    assert_eq!(
        states,
        [
            (true, true, true, true),
            (false, true, true, true),
            (false, false, true, true),
            (false, false, false, true),
            (false, false, false, false),
        ]
    );
}

/// The notes' count takes no room from the marks or the position, and both click
/// targets sit on what they open.
#[test]
fn marks_beside_notes_count() {
    let mut chrome = on("main", 2, 1);
    chrome.tray.total = 3;
    let mut bare = chrome.clone();
    bare.drift = None;
    let view = view();
    let mut both = 0;
    for width in 1..=120 {
        let area = Rect::new(0, 0, width, 8);
        let (with, without) = (regions(area, &chrome, &view), regions(area, &bare, &view));
        let wide = |tray: Option<vigia::Token>| tray.map_or(0, |tray| tray.width);
        assert!(
            wide(with.tray) <= wide(without.tray),
            "the marks widened the notes' count at {width}"
        );
        let row: Vec<char> = header(width, &chrome).chars().collect();
        let under = |token: vigia::Token| -> String {
            let left = usize::from(token.left);
            row[left..left + usize::from(token.width)].iter().collect()
        };
        if let Some(name) = with.name {
            assert!(under(name).starts_with("app"), "the name at {width}");
        }
        if let Some(position) = with.position {
            assert_eq!(under(position), "current ▾", "the position at {width}");
        }
        if with.tray.is_some() {
            assert!(
                row.contains(&'⇡'),
                "the notes' count cost the marks at {width}"
            );
            let mut alone = chrome.clone();
            alone.tray.total = 0;
            let kept = regions(area, &alone, &view).position.is_some();
            assert!(
                with.position.is_some() || !kept,
                "the notes' count cost the position at {width}"
            );
        }
        both += usize::from(with.tray.is_some() && row.contains(&'⇡'));
    }
    assert!(both > 0, "no width draws the marks beside the notes' count");
}

#[test]
fn drift_frames() {
    for width in [120, 80, 60, 40] {
        let rows = [
            on("main", 2, 0),
            on("issue-1045-ahead-behind", 2, 1),
            on("main", 100, 100),
        ];
        let rows = rows.map(|chrome| format!("{:?}", header(width, &chrome)));
        insta::assert_snapshot!(format!("drift_{width}"), rows.join("\n"));
    }
}

/// A menu row takes only marks counted on the branch it names, and a worktree
/// that is gone has none.
#[test]
fn row_takes_counts() {
    use vigia::worktrees::{Own, menu_rows};
    use vigia_core::{Activity, Head, Other, Others, Reach};
    let scratch = Scratch::new("marks-row");
    scratch.git(&["commit", "-q", "--allow-empty", "-m", "first"]);
    scratch.git(&["worktree", "add", "-q", "-b", "side", "side"]);
    scratch.git(&["worktree", "add", "-q", "--detach", "loose"]);
    scratch.track("side");
    let ours = ["commit", "-q", "--allow-empty", "-m", "ours"];
    scratch.git(&[&["-C", "side"][..], &ours].concat());
    scratch.git(&["worktree", "add", "-q", "--detach", "lost"]);
    for message in ["one", "two"] {
        let commit = ["-C", "lost", "commit", "-q", "--allow-empty", "-m", message];
        scratch.git(&commit);
    }
    let last = scratch.git(&["-C", "lost", "rev-parse", "HEAD~1"]);
    scratch.lose(last.trim());
    let tree = scratch.worktree();
    let others = Others::start(tree.workdir(), tree.common_dir(), None, |_| false, || {});
    others.show(true);
    wait_for("the worktrees were never counted", || {
        let list = others.list();
        list.len() == 3 && list.iter().all(|it| others.drift_of(it.key()).is_some())
    });
    let own = Own {
        key: "own".into(),
        workdir: "own".into(),
        branch: None,
    };
    let row = |folder: &str, change: &dyn Fn(&mut Other)| {
        let mut list = others.list();
        list.retain(|it| it.workdir.ends_with(folder));
        change(&mut list[0]);
        let quiet = Activity {
            cells: [0; 8],
            last: None,
        };
        let active = [(list[0].clone(), quiet)];
        let mut row = menu_rows(&own, &active, |_| Vec::new()).remove(1);
        row.take_counts(&others, &list);
        (row.drift.map(|it| (it.ahead, it.behind)), row.uncounted)
    };
    let onto = |it: &mut Other| it.head = Head::Branch("next".to_owned());
    assert_eq!(row("side", &|_| {}), (Some((1, 0)), false));
    assert_eq!(row("side", &onto), (None, true), "another branch's marks");
    assert_eq!(row("loose", &|_| {}), (None, false));
    assert_eq!(
        row("loose", &onto),
        (None, true),
        "its new branch is counted"
    );
    assert_eq!(row("lost", &|_| {}), (None, true), "a count that failed");
    let gone = |it: &mut Other| it.reach = Reach::Missing;
    assert_eq!(
        row("side", &gone).0,
        None,
        "marks on a worktree that is gone"
    );
}

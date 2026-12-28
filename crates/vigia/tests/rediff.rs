//! What the pane draws while a worker diffs a large file.

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use support::{Scratch, note};
use vigia::{
    Action, App, Body, Glyphs, Pointing, Row, Theme, View, body_layout, rediff_in, render,
};
use vigia_core::{Frame, Highlighter, History, Origin, Standing, Worktree};

/// Lines of the large file, and the ones each edit changes: far enough apart
/// for a hunk each.
const LINES: usize = 4_000;
const EDITED: [usize; 3] = [100, 2_000, 3_900];

const PANE: Rect = Rect {
    x: 0,
    y: 0,
    width: 100,
    height: 24,
};

/// The large file with its lines at `edited` carrying `tag`, under `above`
/// lines of its own.
fn body(tag: &str, above: usize) -> String {
    (0..above)
        .map(|n| format!("above {n} {tag}\n"))
        .chain((0..LINES).map(|n| {
            if EDITED.contains(&n) {
                format!("line {n} {tag}\n")
            } else {
                format!("line {n}\n")
            }
        }))
        .collect()
}

/// `a.txt` small, `large.txt` past the threshold, `z.txt` small, all changed.
fn fixture(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write("a.txt", "one\n");
    scratch.write("large.txt", body("base", 0));
    scratch.write("z.txt", "one\n");
    scratch.commit_all("base");
    scratch.write("a.txt", "two\n");
    scratch.write("large.txt", body("first", 0));
    scratch.write("z.txt", "two\n");
    scratch
}

struct Pane<'w> {
    app: App,
    frame: Frame<'w>,
    wakes: Receiver<()>,
    highlighter: Highlighter,
    history: History,
    buf: Buffer,
}

impl<'w> Pane<'w> {
    fn new(worktree: &'w Worktree) -> Self {
        let (tx, wakes) = channel();
        let mut frame = worktree.frame();
        frame.hand_to(rediff_in(worktree.workdir().to_path_buf(), move || {
            let _ = tx.send(());
        }));
        // Its own counts, on however slow a machine.
        frame.count_for(Duration::from_secs(60));
        frame.advance().expect("advance");
        Self {
            app: App::past_first_paint(),
            frame,
            wakes,
            highlighter: Highlighter::eager(),
            history: History::new(),
            buf: Buffer::empty(PANE),
        }
    }

    fn hold(&self, held: bool) {
        self.frame.worker().expect("a worker").hold(held);
    }

    /// Let the worker answer, and have the next `late` takes miss it.
    fn answer(&self, late: usize) {
        self.hold(false);
        self.wakes
            .recv_timeout(Duration::from_secs(30))
            .expect("an answer");
        self.frame.worker().expect("a worker").land_late(late);
    }

    fn layout(&self) -> (vigia::Chrome, Body) {
        let files = self.frame.files().len();
        let chrome = self.app.chrome(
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
        let body = body_layout(PANE, &chrome, files, files);
        (chrome, body)
    }

    fn act(&mut self, action: Action) {
        let height = self.layout().1.diff;
        self.app
            .apply(action, &mut self.frame, height)
            .expect("apply");
    }

    fn paint(&mut self) -> View {
        let (chrome, body) = self.layout();
        let view = self
            .app
            .view(&mut self.frame, &mut self.highlighter, &self.history, body)
            .expect("view");
        self.buf.reset();
        render(
            &mut self.buf,
            PANE,
            &view,
            &Theme::default(),
            Glyphs::default(),
            &chrome,
        );
        view
    }

    /// Paint once per wake until nothing on screen is stale.
    fn land(&mut self) -> View {
        for _ in 0..50 {
            let view = self.paint();
            if view.stale.is_empty() {
                return view;
            }
            self.wakes
                .recv_timeout(Duration::from_secs(30))
                .expect("a stale file with no wake coming");
        }
        panic!("nothing landed");
    }

    /// The rows holding `text`, with whether it is drawn dim there. The strips
    /// beside it dim their own empty cells.
    fn rows_with(&self, text: &str) -> Vec<(String, bool)> {
        (0..PANE.height)
            .filter_map(|y| {
                let row: Vec<_> = (0..PANE.width).map(|x| &self.buf[(x, y)]).collect();
                let drawn: String = row.iter().map(|cell| cell.symbol()).collect();
                let at = drawn[..drawn.find(text)?].chars().count();
                let dim = row[at].modifier.contains(Modifier::DIM);
                Some((drawn.trim_end().to_owned(), dim))
            })
            .collect()
    }
}

/// The first line of text on screen.
fn top_line(view: &View) -> String {
    view.rows
        .iter()
        .find_map(|row| match row {
            Row::Line { text, .. } => Some(text.clone()),
            _ => None,
        })
        .expect("a line on screen")
}

#[test]
fn first_diff_pending() {
    let scratch = fixture("pane-pending");
    let worktree = scratch.worktree();
    let mut pane = Pane::new(&worktree);
    pane.hold(true);
    let view = pane.paint();
    assert_eq!(view.stale, [("large.txt".to_owned(), Origin::Unstaged)]);
    assert_eq!(
        view.churn, None,
        "the header totalled a file nobody counted"
    );
    assert!(
        view.rows.iter().any(
            |row| matches!(row, Row::File(entry) if entry.path == "large.txt" && entry.churn.is_none())
        ),
        "the file was given counts before it was read"
    );
    let rows = pane.rows_with("large.txt");
    assert_eq!(
        rows.len(),
        2,
        "one in the list and one in the diff: {rows:?}"
    );
    for (row, _) in &rows {
        assert!(row.contains('…'), "nothing marks {row:?}");
        assert!(!row.contains("+0"), "{row:?} counts a file not read yet");
    }
    assert!(pane.rows_with("line 100").is_empty());
    // The files around it are drawn as ever.
    for path in ["a.txt", "z.txt"] {
        for (row, _) in pane.rows_with(path) {
            assert!(!row.contains('…'), "{row:?} is marked");
        }
    }
    pane.hold(false);
    let view = pane.land();
    assert_eq!(view.churn.expect("a total").added, 5);
    assert_eq!(pane.rows_with("line 100 first").len(), 1);
    assert!(
        pane.rows_with("large.txt")
            .iter()
            .all(|(row, _)| !row.contains('…'))
    );
}

#[test]
fn stale_rows_dimmed() {
    let scratch = fixture("pane-stale");
    let worktree = scratch.worktree();
    let mut pane = Pane::new(&worktree);
    let before = pane.land().churn;
    pane.hold(true);
    scratch.write("large.txt", body("second", 0));
    pane.frame.advance().expect("advance");
    let view = pane.paint();
    assert_eq!(view.churn, before, "the header blanked for a stale file");
    for text in ["line 100 first", "@@ -98"] {
        let rows = pane.rows_with(text);
        assert_eq!(rows.len(), 1, "the last diff left the screen");
        assert!(rows[0].1, "{text:?} is stale and drawn as current");
    }
    for (row, _) in pane.rows_with("large.txt") {
        assert!(row.contains('…'), "nothing marks {row:?}");
    }
    let other = pane.rows_with("two");
    assert!(!other[0].1, "another file is dimmed: {other:?}");

    pane.hold(false);
    pane.land();
    let rows = pane.rows_with("line 100 second");
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].1, "the new diff is still dimmed");
    assert!(pane.rows_with("line 100 first").is_empty());
}

/// Scrolled past its heading, the file's own rows are the only sign there is.
#[test]
fn stale_sign_off_heading() {
    let scratch = fixture("pane-heading");
    let worktree = scratch.worktree();
    let mut pane = Pane::new(&worktree);
    pane.land();
    pane.act(Action::File(1));
    pane.act(Action::Scroll(3));
    pane.paint();
    pane.hold(true);
    scratch.write("large.txt", body("second", 0));
    pane.frame.advance().expect("advance");
    let view = pane.paint();
    assert!(!matches!(view.rows[0], Row::File(_)));
    let lines: Vec<_> = pane.rows_with("line ");
    assert!(lines.len() > 5, "too few lines on screen: {lines:?}");
    assert!(lines.iter().all(|(_, dim)| *dim), "{lines:?}");
}

#[test]
fn landing_keeps_the_scroll() {
    let scratch = fixture("pane-scroll");
    let worktree = scratch.worktree();
    let mut pane = Pane::new(&worktree);
    pane.land();
    pane.act(Action::File(1));
    pane.act(Action::Scroll(12));
    let view = pane.paint();
    let (top, line) = (view.top, top_line(&view));
    pane.hold(true);
    scratch.write("large.txt", body("second", 0));
    // A taller diff above, which was not moved past.
    scratch.write("a.txt", "two\n".repeat(30));
    pane.frame.advance().expect("advance");
    let view = pane.paint();
    assert_eq!((view.top, top_line(&view)), (top, line.clone()));
    pane.hold(false);
    let view = pane.land();
    assert_eq!(view.top, top, "the landing moved the reader");
}

/// A file that lost its diff has one row to draw, which is not the reader
/// moving to it.
#[test]
fn pending_keeps_the_scroll() {
    let scratch = fixture("pane-kept");
    let worktree = scratch.worktree();
    let mut pane = Pane::new(&worktree);
    pane.land();
    pane.act(Action::File(1));
    pane.act(Action::Scroll(12));
    let view = pane.paint();
    let (top, line) = (view.top, top_line(&view));
    pane.hold(true);
    pane.frame.stand(Standing::Since {
        at: scratch
            .git(&["rev-parse", "HEAD"])
            .trim()
            .parse()
            .expect("an id"),
        named: "main".to_owned(),
    });
    pane.frame.advance().expect("advance");
    for _ in 0..3 {
        let view = pane.paint();
        assert_eq!(view.top, top);
        assert!(matches!(&view.rows[0], Row::File(entry) if entry.path == "large.txt"));
    }
    pane.hold(false);
    let view = pane.land();
    assert_eq!((view.top, top_line(&view)), (top, line));
}

#[test]
fn follow_waits() {
    let scratch = fixture("pane-follow");
    // One long hunk at the end, so the change is a screen below the heading.
    let worktree = scratch.worktree();
    let mut pane = Pane::new(&worktree);
    pane.hold(true);
    let long = |tag: &str| {
        let mut text = body("first", 0);
        for n in 0..40 {
            text.push_str(&format!("new {n} {tag}\n"));
        }
        text
    };
    scratch.write("large.txt", long("x"));
    pane.frame.advance().expect("advance");
    assert!(pane.app.follow("large.txt", &pane.frame));
    let view = pane.paint();
    assert_eq!((view.top.file, view.top.row), (1, 0));
    assert!(!view.landed, "landed in a file with no lines yet");
    pane.hold(false);
    let view = pane.land();
    assert!(view.landed);
    assert!(
        top_line(&view).starts_with("line 3997"),
        "{}",
        top_line(&view)
    );
}

/// Stepping up into a file never read ends on its last rows, however many steps
/// were taken before it landed.
#[test]
fn climb_waits_for_the_foot() {
    let scratch = fixture("pane-climb");
    scratch.write("z.txt", "two\n".repeat(60));
    // Its last lines wrap, so a step is not a row of the diff.
    scratch.write(
        "large.txt",
        format!(
            "{}{}",
            body("first", 0),
            "a long new line ".repeat(40) + "\n"
        ),
    );
    // Or a slow paint hands the small files over too, to read them again.
    scratch.wait_settled();
    let worktree = scratch.worktree();
    let climb = |pane: &mut Pane, late: bool, toggle: bool| {
        if toggle {
            pane.act(Action::ToggleWrap);
        }
        if late {
            pane.hold(true);
        } else {
            pane.land();
        }
        pane.act(Action::File(2));
        pane.paint();
        pane.act(Action::Scroll(-1));
        pane.paint();
        pane.act(Action::Scroll(-2));
        let view = pane.paint();
        if late {
            assert_eq!(view.stale.len(), 1, "the file is read already");
        }
        pane.hold(false);
        pane.land().top
    };
    for toggle in [false, true] {
        let read = climb(&mut Pane::new(&worktree), false, toggle);
        assert_eq!(read.file, 1);
        assert!(read.row > 10, "the climb ends near the top: {read:?}");
        let late = climb(&mut Pane::new(&worktree), true, toggle);
        assert_eq!(late, read, "wrap toggled: {toggle}");
    }
}

/// A climb still ends in the file it reached when the one below it leaves the
/// list, or the reader pins it, before it lands.
#[test]
fn climb_keeps_its_file() {
    for pinned in [false, true] {
        let scratch = fixture(&format!("pane-climb-file-{pinned}"));
        scratch.write("z.txt", "two\n".repeat(60));
        let worktree = scratch.worktree();
        let mut pane = Pane::new(&worktree);
        pane.hold(true);
        pane.act(Action::File(2));
        pane.paint();
        pane.act(Action::Scroll(-3));
        pane.paint();
        if pinned {
            pane.act(Action::ToggleSingle);
        } else {
            scratch.write("z.txt", "one\n");
            pane.frame.advance().expect("advance");
        }
        pane.paint();
        pane.hold(false);
        let top = pane.land().top;
        let path = &pane.frame.files()[top.file].path;
        assert_eq!(path, "large.txt", "pinned: {pinned}");
        assert!(top.row > 5, "pinned: {pinned}, {top:?}");
    }
}

#[test]
fn note_found_once_landed() {
    let scratch = fixture("pane-note");
    let worktree = scratch.worktree();
    let mut pane = Pane::new(&worktree);
    pane.hold(true);
    pane.paint();
    let mut sought = note("n1", 3_901, "line 3900 first", "look");
    sought.path = "large.txt".to_owned();
    assert!(
        pane.app
            .show_note(&sought, &mut pane.frame)
            .expect("the file is in the diff")
    );
    pane.app.set_notes(vec![sought]);
    pane.paint();
    assert!(
        pane.rows_with("gone").is_empty(),
        "{:?}",
        pane.rows_with("gone")
    );
    assert_eq!(pane.rows_with("look").len(), 1, "the note is not on screen");
    pane.answer(1);
    pane.paint();
    assert_eq!(pane.rows_with("look").len(), 1, "the note left the screen");
    pane.land();
    assert_eq!(pane.rows_with("line 3900 first").len(), 1);
}

/// A paint an answer lands in the middle of draws what it would have drawn
/// without the answer, or with it from the start, whatever move came before.
#[test]
fn answer_mid_paint() {
    let scratch = fixture("pane-mid");
    scratch.write("z.txt", "two\n".repeat(60));
    // Its last lines wrap, so a step is not a row of the diff.
    scratch.write(
        "large.txt",
        format!(
            "{}{}",
            body("first", 0),
            "a long new line ".repeat(40) + "\n"
        ),
    );
    // Or a slow paint hands the small files over too, to read them again.
    scratch.wait_settled();
    let worktree = scratch.worktree();
    use Action::{Bottom, DiffTo, File, HalfPage, Page, Redraw, Scroll};
    let moves: &[&[Action]] = &[
        &[Redraw],
        &[File(1)],
        &[File(1), Scroll(5)],
        &[File(1), Page(1)],
        &[File(1), Action::ToggleSingle],
        &[File(1), Action::ToggleSingle, Scroll(5)],
        &[File(1), Action::ToggleSingle, Bottom],
        &[File(1), Action::ToggleWrap],
        &[File(2), Scroll(-1)],
        &[File(2), Scroll(-1), Scroll(-2)],
        &[File(2), HalfPage(-1)],
        &[File(2), Page(-1)],
        &[File(2), Page(-1), Page(-1)],
        &[File(2), File(-1)],
        &[File(2), Scroll(-1), Scroll(3)],
        &[File(2), Scroll(-1), Action::ToggleSingle],
        &[File(2), Scroll(-1), Action::ToggleWrap],
        &[Bottom],
        &[Bottom, Page(-1), Page(-1), Page(-1), Page(-1)],
        &[Bottom, Action::Top],
        &[DiffTo(0)],
        &[DiffTo(vigia::TRACK_SCALE / 2)],
        &[DiffTo(vigia::TRACK_SCALE)],
        &[Action::ToggleFollow, Redraw],
    ];
    let mut wrong = Vec::new();
    for (moves, wrap) in moves.iter().flat_map(|it| [(it, false), (it, true)]) {
        // `late` is how many takes of the last paint the answer misses, and
        // `None` never lets it land.
        let drawn = |late: Option<usize>| {
            let mut pane = Pane::new(&worktree);
            if wrap {
                pane.act(Action::ToggleWrap);
            }
            pane.hold(true);
            pane.paint();
            for action in *moves {
                pane.act(*action);
                if *action == Action::ToggleFollow {
                    pane.app.follow("large.txt", &pane.frame);
                }
                pane.paint();
            }
            if let Some(late) = late {
                pane.answer(late);
            }
            let view = pane.paint();
            let first = (view.top, pane.buf.clone());
            pane.frame.worker().expect("a worker").land_late(0);
            let last = late.map(|_| (pane.paint().top, pane.buf.clone()));
            (first, last)
        };
        let (waiting, _) = drawn(None);
        for late in 0..2 {
            let (first, last) = drawn(Some(late));
            if late == 0 {
                assert_eq!(
                    Some(&first),
                    last.as_ref(),
                    "{moves:?} was not read in time"
                );
            }
            if first != waiting && Some(&first) != last.as_ref() {
                wrong.push(format!(
                    "{moves:?} wrap {wrap} late {late}: {:?}, waiting {:?}, read {:?}",
                    first.0,
                    waiting.0,
                    last.map(|it| it.0)
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What happens to the list while a climb waits for the file above.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Meanwhile {
    Nothing,
    Arrives,
    Leaves,
}

/// A climb from inside wrapped lines ends where it would have, though a file
/// arrives between the two before the one above is read, or its own file goes,
/// and though the reader steps on meanwhile.
#[test]
fn climb_past_an_arrival() {
    let climb = |between: bool, list: Meanwhile, steps: &[isize], down: isize| {
        let scratch = fixture(&format!(
            "pane-climb-{between}-{list:?}-{down}-{}",
            steps.len()
        ));
        let long = "a long new line ".repeat(60) + "\n";
        scratch.write("z.txt", long.repeat(4) + &"two\n".repeat(60));
        scratch.write("zz.txt", "new\n".repeat(60));
        if between {
            scratch.write("s.txt", "new\n".repeat(10));
        }
        let worktree = scratch.worktree();
        let mut pane = Pane::new(&worktree);
        pane.act(Action::ToggleWrap);
        pane.hold(true);
        pane.act(Action::File(2 + isize::from(between)));
        pane.paint();
        pane.act(Action::Scroll(down));
        let from = pane.paint().top;
        assert!(from.under > 3, "not inside a line: {from:?}");
        for (at, &step) in steps.iter().enumerate() {
            pane.act(Action::Scroll(step));
            pane.paint();
            if list != Meanwhile::Nothing && at == 0 {
                match list {
                    Meanwhile::Arrives => scratch.write("m.txt", "new\n"),
                    _ => scratch.write("z.txt", "one\n"),
                }
                pane.frame.advance().expect("advance");
                pane.paint();
            }
        }
        pane.hold(false);
        let top = pane.land().top;
        assert_eq!(pane.frame.files()[top.file].path, "large.txt");
        (top.row, top.under)
    };
    for (between, down) in [(false, 9), (false, 40), (true, 9), (true, 40)] {
        let all = -(down + if between { 20 } else { 7 });
        let stays = climb(between, Meanwhile::Nothing, &[all], down);
        for list in [Meanwhile::Arrives, Meanwhile::Leaves] {
            assert_eq!(
                climb(between, list, &[all], down),
                stays,
                "{list:?}, row {down}"
            );
            assert_eq!(
                climb(between, list, &[all + 2, -2], down),
                stays,
                "{list:?}, row {down}, stepping on"
            );
        }
    }
}

/// A step up into an unread file, on a list that lost the file the reader stood
/// in since the last paint.
#[test]
fn climb_on_a_shorter_list() {
    for (gone, last) in [("one\n", "large.txt"), ("two\n", "z.txt")] {
        let scratch = fixture(&format!("pane-climb-shorter-{last}"));
        for n in 0..4 {
            scratch.write(&format!("z{n}.txt"), "new\n".repeat(60));
        }
        let worktree = scratch.worktree();
        let mut pane = Pane::new(&worktree);
        pane.hold(true);
        pane.act(Action::File(6));
        assert_eq!(pane.paint().top.file, 6);
        for n in 0..4 {
            scratch.remove(&format!("z{n}.txt"));
        }
        scratch.write("z.txt", gone);
        pane.frame.advance().expect("advance");
        let files = pane.frame.files();
        assert_eq!(files.last().expect("a file").path, last);
        pane.act(Action::Scroll(-12));
        pane.paint();
        pane.hold(false);
        assert!(pane.land().top.file < 2, "{last}");
    }
}

/// Steps down out of a short file into one the worker still has end as many
/// rows down as they are.
#[test]
fn steps_into_an_unread_file() {
    let scratch = fixture("pane-steps-unread");
    scratch.write("a.txt", "new\n".repeat(40));
    scratch.write("z.txt", "new\n".repeat(200));
    let worktree = scratch.worktree();
    let ends = |held: bool| {
        let mut pane = Pane::new(&worktree);
        if !held {
            pane.land();
        }
        pane.hold(held);
        pane.act(Action::Top);
        pane.paint();
        for step in [50, 4] {
            pane.act(Action::Scroll(step));
            pane.paint();
        }
        pane.hold(false);
        pane.land().top
    };
    assert_eq!(ends(true), ends(false));
}

/// A step up that stays in a file of wrapped lines asks nothing of the unread
/// file above it.
#[test]
fn climb_inside_a_file() {
    let scratch = fixture("pane-climb-inside");
    let long = "a long new line ".repeat(60) + "\n";
    scratch.write("z.txt", long.repeat(4) + &"two\n".repeat(60));
    let worktree = scratch.worktree();
    let mut pane = Pane::new(&worktree);
    pane.act(Action::ToggleWrap);
    pane.hold(true);
    pane.act(Action::File(2));
    pane.paint();
    pane.act(Action::Scroll(40));
    pane.paint();
    pane.act(Action::Scroll(-30));
    let up = pane.paint().top;
    assert_eq!(up.file, 2, "the pane left the file: {up:?}");
    pane.act(Action::Top);
    pane.act(Action::File(2));
    pane.paint();
    pane.act(Action::Scroll(10));
    assert_eq!(pane.paint().top, up);
}

/// A row of the list takes its counts and its heat when its diff lands, and no
/// other cell of the screen changes but the header and the scrollbar.
#[test]
fn list_landing_moves_nothing() {
    const NEW: usize = 15;
    for overview in [false, true] {
        let scratch = fixture(&format!("pane-list-{overview}"));
        let worktree = scratch.worktree();
        let mut pane = Pane::new(&worktree);
        if overview {
            pane.act(Action::ToggleOverview);
        }
        pane.land();
        pane.frame.count_for(Duration::ZERO);
        for at in 0..NEW {
            scratch.write(&format!("m{at:02}.txt"), "new\n".repeat(at + 1));
        }
        pane.frame.advance().expect("advance");
        pane.hold(true);
        let before = pane.paint();
        let waiting = before.stale.len();
        assert!(waiting > 0, "every row was read on the paint");
        let drawn = pane.buf.clone();
        pane.hold(false);
        let after = pane.land();
        assert_eq!((after.top, after.list_top), (before.top, before.list_top));
        let mut landed = 0;
        for y in 1..PANE.height {
            let row: String = (0..PANE.width).map(|x| drawn[(x, y)].symbol()).collect();
            let path = row.find('m').filter(|_| row.contains('…'));
            landed += usize::from(path.is_some());
            let still = path.map_or(PANE.width - 1, |at| {
                (row[..at].chars().count() + "m00.txt".len()) as u16
            });
            for x in 0..still {
                let (was, now) = (drawn[(x, y)].symbol(), pane.buf[(x, y)].symbol());
                assert_eq!(was, now, "overview {overview}: {x},{y} of {row:?}");
            }
        }
        assert_eq!(landed, waiting, "a waiting row with no mark");
    }
}

//! The pane while its changed files are still being counted. Spec §11.1.

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use vigia::{
    Action, App, Glyphs, Pointing, Position, Theme, View, body_layout, rediff_in, regions, render,
};
use vigia_core::{Frame, Highlighter, History, Standing};

use support::Scratch;

/// Longer than any count here takes, so a missing wake fails and not hangs.
const PATIENCE: Duration = Duration::from_secs(30);

const FILES: usize = 40;

/// Files of a few lines, and a last one with edits past line 1,000, so the
/// largest line number is on no screen near the top.
fn changed(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    let path = |at: usize| format!("src/f{at:02}.txt");
    let text = |at: usize, tag: &str| {
        let lines = if at + 1 == FILES { 1_200 } else { 30 };
        (0..lines)
            .map(|line| match line {
                12 | 1_150 => format!("{tag} {}\n", "words that wrap ".repeat(9)),
                _ => format!("line {line} of file {at}\n"),
            })
            .collect::<String>()
    };
    (0..FILES).for_each(|at| scratch.write(&path(at), text(at, "old")));
    scratch.commit_all("base");
    (0..FILES).for_each(|at| scratch.write(&path(at), text(at, "new")));
    scratch.wait_settled();
    scratch
}

struct Pane {
    app: App,
    highlighter: Highlighter,
    area: Rect,
}

/// One painted screen, its rows as text.
struct Shot {
    view: View,
    rows: Vec<String>,
    bar: Option<u16>,
    laid: vigia::Regions,
}

impl Shot {
    /// Every row but the header, without the scrollbar's column.
    fn body(&self) -> Vec<String> {
        let cut = |row: &String| {
            let mut cells: Vec<char> = row.chars().collect();
            cells.pop();
            cells.into_iter().collect()
        };
        self.rows[1..].iter().map(cut).collect()
    }
}

impl Pane {
    fn new(width: u16) -> Self {
        Self {
            app: App::past_first_paint(),
            highlighter: Highlighter::eager(),
            area: Rect::new(0, 0, width, 30),
        }
    }

    fn chrome(&self) -> vigia::Chrome {
        self.app.chrome(
            "fixture",
            None,
            vigia::Stood {
                standing: &Standing::Current,
                now: 0,
            },
            Pointing::default(),
            Default::default(),
            "",
        )
    }

    fn body(&self, frame: &Frame) -> vigia::Body {
        let files = frame.files();
        body_layout(
            self.area,
            &self.chrome(),
            files.len(),
            vigia::list_rows_wanted(files),
        )
    }

    fn act(&mut self, frame: &mut Frame, action: Action) {
        let height = self.body(frame).diff;
        self.app.apply(action, frame, height).expect("apply");
    }

    fn shot(&mut self, frame: &mut Frame) -> Shot {
        let body = self.body(frame);
        let view = self
            .app
            .view(frame, &mut self.highlighter, &History::new(), body)
            .expect("view");
        let chrome = self.chrome();
        let mut buf = Buffer::empty(self.area);
        let theme = Theme::default();
        render(
            &mut buf,
            self.area,
            &view,
            &theme,
            Glyphs::default(),
            &chrome,
        );
        let row = |y| (0..self.area.width).map(|x| buf[(x, y)].symbol()).collect();
        let laid = regions(self.area, &chrome, &view);
        Shot {
            rows: (0..self.area.height).map(row).collect(),
            bar: laid.diff.bar,
            laid,
            view,
        }
    }

    /// The screen once the worker is let go and every file is counted.
    fn counted(&mut self, frame: &mut Frame, wakes: &Receiver<()>) -> Shot {
        frame.worker().expect("a worker").hold(false);
        loop {
            let shot = self.shot(frame);
            if !shot.view.counting {
                return shot;
            }
            wakes
                .recv_timeout(PATIENCE)
                .expect("no wake with the total");
        }
    }
}

/// Give `frame` a worker that is left every first count, and answer its wakes.
/// It is held until [`Pane::counted`], so no answer comes before a test has drawn.
fn hire(frame: &mut Frame) -> Receiver<()> {
    let (tx, wakes) = channel();
    let workdir = frame.worktree().workdir().to_path_buf();
    frame.hand_to(rediff_in(workdir, move || {
        let _ = tx.send(());
    }));
    frame.worker().expect("a worker").hold(true);
    frame.count_for(Duration::ZERO);
    frame.advance().expect("advance");
    wakes
}

/// A press outlives the count landing, which changes the header and the bar.
#[test]
fn press_outlives_count() {
    let scratch = changed("counting-press");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let wakes = hire(&mut frame);
    let mut pane = Pane::new(80);
    let before = pane.shot(&mut frame);
    assert!(before.view.counting, "counted already");
    let was = before.laid;
    let row = (was.diff.top..was.diff.top + was.diff.rows)
        .find(|row| before.rows[usize::from(*row)].contains("+ new words"))
        .expect("a changed line");
    let press = |column| {
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    let (held, _) = vigia::drag_after(&before.view, was, &press(was.diff.gutter.0), None);
    let (copied, _) = vigia::selection_after(&press(20), was, None);
    let (held, copied) = (held.expect("no drag"), copied.expect("no copy"));

    let after = pane.counted(&mut frame, &wakes);
    assert_ne!(was, after.laid, "the count changed nothing");
    let held = pane.app.counted(held, &mut frame);
    let now = pane.app.held_now(&held, &mut frame).expect("read");
    assert_eq!(now.as_ref(), Some(&held));
    assert!(held.is_drawn(&after.view));
    assert_eq!(
        held.rows(&after.view, after.laid.diff.top),
        Some((row, row))
    );
    assert_eq!(
        vigia::repainted(Some(copied), was.diff.place(), after.laid.diff.place()),
        Some(copied)
    );
}

/// When the count lands, the total and the scrollbar come and nothing moves.
#[test]
fn landing_moves_nothing() {
    let scratch = changed("counting-still");
    let worktree = scratch.worktree();
    for (width, wrap) in [(80, false), (80, true), (40, false), (40, true)] {
        let case = format!("{width} columns, wrap {wrap}");
        let mut frame = worktree.frame();
        let wakes = hire(&mut frame);
        let mut pane = Pane::new(width);
        if wrap {
            pane.act(&mut frame, Action::ToggleWrap);
        }
        // Not at the top, where a place that was lost would look kept.
        pane.shot(&mut frame);
        pane.act(&mut frame, Action::Scroll(12));
        let before = pane.shot(&mut frame);
        assert!(before.view.counting, "{case}: counted already");
        assert!(
            before.rows[0].contains("counting"),
            "{case}: {}",
            before.rows[0]
        );
        assert_eq!(before.bar, None, "{case}: a bar with no total");
        assert_ne!(before.view.top, Position::default());

        let after = pane.counted(&mut frame, &wakes);
        assert!(
            after.rows[0].contains(&format!("+{}", FILES + 1)),
            "{case}: {}",
            after.rows[0]
        );
        assert_eq!(after.bar, Some(width - 1), "{case}: no bar");
        assert_eq!(after.view.top, before.view.top, "{case}");
        assert_eq!(after.body(), before.body(), "{case}");
        // The next move takes the column the whole diff needs, and is one row.
        pane.act(&mut frame, Action::Scroll(1));
        let moved = pane.shot(&mut frame).view;
        assert_eq!(moved.top, after.view.steps()[1], "{case}");
        assert_eq!(moved.gutter, Some(if wrap { 4 } else { 2 }), "{case}");
        // And counts the same rows as a pane that never waited.
        pane.act(&mut frame, Action::Top);
        let mut plain = worktree.frame();
        plain.advance().expect("advance");
        let mut other = Pane::new(width);
        if wrap {
            other.act(&mut plain, Action::ToggleWrap);
        }
        // Neither follows any more, which the footer says.
        other.act(&mut plain, Action::Top);
        assert_eq!(
            pane.shot(&mut frame).rows,
            other.shot(&mut plain).rows,
            "{case}"
        );
    }
}

/// Moving needs no count, and a drag on a bar that has gone waits.
#[test]
fn moves_before_the_count() {
    let scratch = changed("counting-moves");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let wakes = hire(&mut frame);
    let mut pane = Pane::new(80);
    pane.shot(&mut frame);
    pane.act(&mut frame, Action::Scroll(3));
    let stood = pane.shot(&mut frame).view.top;
    assert_eq!(stood.row, 3);
    for at in [0, vigia::TRACK_SCALE / 2, vigia::TRACK_SCALE] {
        pane.act(&mut frame, Action::DiffTo(at));
        assert_eq!(pane.shot(&mut frame).view.top, stood, "a drag to {at}");
    }
    pane.act(&mut frame, Action::Bottom);
    let last = pane.shot(&mut frame).view;
    assert_eq!(last.top.file, FILES - 1);
    // Down to the end of the diff and up over the file before the last.
    pane.act(&mut frame, Action::Scroll(100));
    assert!(pane.shot(&mut frame).view.ended);
    pane.act(&mut frame, Action::Scroll(-60));
    let up = pane.shot(&mut frame).view;
    assert!(up.top.file < FILES - 1, "{:?}", up.top);
    assert!(up.counting, "moving counted every file");
    assert!(frame.stats().computed + frame.stats().measured < FILES as u64 / 2);

    assert_eq!(pane.counted(&mut frame, &wakes).view.top, up.top);
    pane.act(&mut frame, Action::DiffTo(0));
    assert_eq!(pane.shot(&mut frame).view.top, Position::default());
}

/// The keys, a click on the list and one on the empty bar column all answer
/// while no file is counted, and read only what they pass. One that waited for
/// the held worker would hang.
#[test]
fn gestures_before_the_count() {
    let scratch = changed("counting-gestures");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let _wakes = hire(&mut frame);
    let mut pane = Pane::new(80);
    let first = pane.shot(&mut frame);
    let press = |column, row| {
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    let key = |code| Event::Key(KeyEvent::from(code));
    let mut answer = |pane: &mut Pane, event| {
        let shot = pane.shot(&mut frame);
        let at = regions(pane.area, &pane.chrome(), &shot.view);
        if let Some(action) = vigia::action_for(&event, at) {
            pane.act(&mut frame, action);
        }
        let shot = pane.shot(&mut frame);
        assert!(shot.view.counting, "{event:?} counted every file");
        shot.view.top
    };
    let stepped = answer(&mut pane, key(KeyCode::Char('j')));
    assert_eq!((stepped.file, stepped.row), (0, 1));
    let paged = answer(&mut pane, key(KeyCode::PageDown));
    assert!((paged.file, paged.row) > (0, 1), "{paged:?}");
    // The empty column, at its top, its middle and its end.
    let rows = first.view.region as u16;
    let top = pane.area.height - 2 - rows;
    for row in [top, top + rows / 2, top + rows - 1] {
        assert_eq!(answer(&mut pane, press(79, row)), paged, "row {row}");
    }
    let clicked = answer(&mut pane, press(5, 4));
    assert_eq!((clicked.file, clicked.row), (2, 0));
    let last = answer(&mut pane, key(KeyCode::Char('G')));
    assert_eq!(last.file, FILES - 1);
    let read = frame.stats().computed + frame.stats().measured;
    assert!(read < FILES as u64 / 2, "{read} files read");
}

/// A file saved while the rest are counted is on the screen in the next frame.
#[test]
fn follow_during_the_count() {
    let scratch = changed("counting-follow");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let _wakes = hire(&mut frame);
    let mut pane = Pane::new(80);
    pane.app = App::new();
    pane.shot(&mut frame);
    let path = "src/f25.txt";
    let text = std::fs::read_to_string(scratch.root().join(path)).expect("read");
    scratch.write(path, format!("saved just now\n{text}"));
    frame.advance().expect("advance");
    pane.app.follow(path, &frame);
    let shot = pane.shot(&mut frame);
    assert!(shot.view.counting);
    assert_eq!(shot.view.top.file, 25);
    let drawn = shot.rows.iter().any(|row| row.contains("saved just now"));
    assert!(drawn, "{:#?}", shot.rows);
}

/// A count that ends at once draws no word for it: an opening pane leaves the
/// place empty.
#[test]
fn short_count_opening() {
    let scratch = changed("counting-short");
    let worktree = scratch.worktree();
    for width in [80, 40] {
        let mut frame = worktree.frame();
        frame.count_briefly(PATIENCE);
        let wakes = hire(&mut frame);
        let mut pane = Pane::new(width);
        let before = pane.shot(&mut frame);
        assert!(before.view.counting);
        assert_eq!(before.bar, None);
        let right = before.rows[0].trim_end();
        assert!(right.ends_with("notes ▾"), "{right}");
        // At 40 columns the entry has the place of the changed count.
        assert_eq!(right.contains("40 changed"), width == 80, "{right}");
        let after = pane.counted(&mut frame, &wakes);
        let right = after.rows[0].trim_end();
        assert!(right.contains("notes ▾   +"), "{right}");
        assert_eq!(right.contains("40 changed"), width == 80, "{right}");
        assert_eq!(after.body(), before.body());
    }
}

/// An open pane keeps its total and its bar through a short count, and moves
/// neither.
#[test]
fn short_count_later() {
    let scratch = changed("counting-kept");
    scratch.git(&["checkout", "-q", "-b", "side"]);
    scratch.git(&["commit", "-q", "--allow-empty", "-m", "a branch point"]);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let wakes = hire(&mut frame);
    let mut pane = Pane::new(80);
    pane.act(&mut frame, Action::Scroll(100));
    let whole = pane.counted(&mut frame, &wakes);
    (0..50).for_each(|at| scratch.write(&format!("src/new{at}.txt"), "one\n"));
    frame.count_briefly(PATIENCE);
    frame.worker().expect("a worker").hold(true);
    frame.advance().expect("advance");
    let shot = pane.shot(&mut frame);
    assert!(shot.view.counting);
    let bar = |shot: &Shot| {
        let ends = |row: &String| row.chars().last();
        shot.rows[10..].iter().map(ends).collect::<Vec<_>>()
    };
    assert_eq!(bar(&shot), bar(&whole));
    assert_eq!(shot.view.churn, None, "an old total given out as this one");
    assert!(shot.rows[0].contains("+41   -41"), "{}", shot.rows[0]);
    let after = pane.counted(&mut frame, &wakes);
    assert!(after.rows[0].contains("+91   -41"), "{}", after.rows[0]);

    // Another comparison has none to keep.
    let (at, named) = worktree.branch_point().expect("a branch point");
    frame.stand(Standing::Since { at, named });
    frame.worker().expect("a worker").hold(true);
    frame.advance().expect("advance");
    let shot = pane.shot(&mut frame);
    assert!(!shot.rows[0].contains("-41"), "{}", shot.rows[0]);
    assert!(shot.view.counting);
    assert_eq!(shot.bar, None);
}

/// A pinned file's bar measures that file, which is on the screen.
#[test]
fn pin_keeps_its_bar() {
    let scratch = changed("counting-pin");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let _wakes = hire(&mut frame);
    let mut pane = Pane::new(40);
    pane.area.height = 12;
    pane.act(&mut frame, Action::ToggleSingle);
    let shot = pane.shot(&mut frame);
    assert!(shot.view.counting);
    assert_eq!(shot.bar, Some(39));
    pane.act(&mut frame, Action::DiffTo(vigia::TRACK_SCALE));
    assert!(pane.shot(&mut frame).view.ended, "the drag did nothing");
}

/// A diff small enough for the first paint opens with its total.
#[test]
fn small_diff_opens_whole() {
    let scratch = Scratch::new("counting-small");
    let write =
        |lines| (0..4).for_each(|at| scratch.write(&format!("{at}.txt"), "x\n".repeat(lines)));
    write(1);
    scratch.commit_all("base");
    write(60);
    let worktree = scratch.worktree();
    // Again where a busy machine took the paint's time away.
    let whole = (0..10).any(|_| {
        let mut frame = worktree.frame();
        let workdir = worktree.workdir().to_path_buf();
        frame.hand_to(rediff_in(workdir, || {}));
        frame.advance().expect("advance");
        let shot = Pane::new(80).shot(&mut frame);
        shot.bar.is_some() && !shot.rows[0].contains("counting")
    });
    assert!(whole, "four files were left to the worker");
}

/// Many files landing in an open pane are counted off the paint as well.
#[test]
fn burst_put_off() {
    let scratch = changed("counting-burst");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let wakes = hire(&mut frame);
    let mut pane = Pane::new(80);
    let whole = pane.counted(&mut frame, &wakes);
    (0..50).for_each(|at| scratch.write(&format!("src/new{at}.txt"), "one\n"));
    let read = |frame: &Frame| frame.stats().computed + frame.stats().measured;
    let before = read(&frame);
    frame.worker().expect("a worker").hold(true);
    frame.advance().expect("advance");
    let shot = pane.shot(&mut frame);
    assert!(shot.view.counting);
    assert_eq!(shot.bar, None);
    assert_eq!(read(&frame), before, "a paint read files it does not draw");
    assert_eq!(shot.view.top, whole.view.top);
    let total = pane
        .counted(&mut frame, &wakes)
        .view
        .churn
        .expect("a total");
    assert_eq!(total.added, whole.view.churn.expect("a total").added + 50);
}

/// The line-number column a pane kept through a count stays in its worktree.
#[test]
fn switch_drops_the_column() {
    let (wide, narrow) = (changed("counting-from"), Scratch::new("counting-to"));
    narrow.write("a.txt", "one\n".repeat(200));
    let (wide, narrow) = (wide.worktree(), narrow.worktree());
    let mut frame = wide.frame();
    let wakes = hire(&mut frame);
    let mut pane = Pane::new(80);
    pane.act(&mut frame, Action::ToggleWrap);
    let kept = pane.counted(&mut frame, &wakes);
    assert_eq!(kept.view.gutter, Some(2));
    let mut other = Pane::new(80);
    other.act(&mut frame, Action::ToggleWrap);
    frame.stand(Standing::Current);
    frame.advance().expect("advance");
    other.counted(&mut frame, &wakes);
    other.app.stood();
    let stood = other.shot(&mut frame).view.gutter;
    assert_eq!(stood, Some(4), "another comparison kept the column");
    pane.app.leave_worktree();
    let mut frame = narrow.frame();
    frame.advance().expect("advance");
    assert_eq!(pane.shot(&mut frame).view.gutter, Some(3));
}

/// The last total stands while a short burst of first diffs is with the worker.
#[test]
fn handed_rows_hold_total() {
    let scratch = changed("counting-handed");
    let paths: Vec<String> = (0..3).map(|at| format!("src/a{at}.txt")).collect();
    let write = |round: usize| {
        for (at, path) in paths.iter().enumerate() {
            scratch.write(path, support::swapped_lines(at, round));
        }
    };
    write(0);
    for path in &paths {
        scratch.git(&["add", path]);
    }
    scratch.git(&["commit", "-q", "-m", "more"]);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let wakes = hire(&mut frame);
    let mut pane = Pane::new(80);
    pane.act(&mut frame, Action::ToggleOverview);
    pane.counted(&mut frame, &wakes);
    frame.count_for(PATIENCE);
    write(1);
    frame.advance().expect("advance");
    frame.worker().expect("a worker").hold(true);
    let shot = pane.shot(&mut frame);
    assert!(!shot.view.stale.is_empty(), "every row was read here");
    assert_eq!(shot.view.churn, None);
    let header = &shot.rows[0];
    assert!(header.contains("+41   -41"), "{header}");
    let after = pane.counted(&mut frame, &wakes);
    assert!(after.view.churn.is_some());
}

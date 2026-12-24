//! A mixed diff walked one step at a time, down and up. `SPEC.md` §11.1.

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use vigia::{
    Action, App, Glyphs, Pointing, Position, Row, Theme, View, body_layout, regions, render,
};
use vigia_core::{Frame, Highlighter, History, LineKind, Note, Standing};

use support::{Scratch, note, png};

/// A small repeatable generator, so a seed names one diff on every platform.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below as u64) as usize
    }
}

/// `count` words, no two alike, so no two rows of one line are.
fn words(count: usize, word: &str) -> String {
    (0..count).map(|at| format!("{word}{at}")).collect()
}

/// One line of a generated file: mostly short, and otherwise each shape that
/// breaks in its own way.
fn line(dice: &mut Dice, tag: &str) -> String {
    match dice.roll(12) {
        0 => String::new(),
        1..=5 => format!("    let {tag} = {};", dice.roll(9999)),
        6 | 7 => format!("  {tag} {}", words(12 + dice.roll(30), " word")),
        8 => format!("{tag}={}", words(60 + dice.roll(500), "x")),
        9 => format!("{tag} {}", words(8 + dice.roll(40), "漢字かな")),
        10 => format!("\t\t{tag}\t{}", words(6 + dice.roll(20), "a\tbc\t")),
        _ => format!("{}{tag} {}", " ".repeat(50), words(20, "deep ")),
    }
}

/// A repository whose diff mixes files, runs, pictures and line numbers that
/// grow a digit on the way down.
fn mixed(name: &str, seed: u64, pictures: bool) -> (Scratch, Vec<Note>) {
    let mut dice = Dice(seed * 7919 + 1);
    let scratch = Scratch::new(name);
    let sizes = [130usize, 24, 1030, 12, 60];
    let mut texts = Vec::new();
    for (n, size) in sizes.iter().enumerate() {
        let lines: Vec<String> = (0..*size)
            .map(|at| line(&mut dice, &format!("f{n}_{at}")))
            .collect();
        scratch.write(&format!("src/f{n}.rs"), lines.join("\n") + "\n");
        texts.push(lines);
    }
    if pictures {
        scratch.write("src/f2a.png", png(400, 300, 1));
    }
    scratch.commit_all("base");
    let mut notes = Vec::new();
    // The middle of each edit, so 99 to 100 and 999 to 1000 are both crossed.
    for (n, at) in [
        (0usize, 97usize),
        (0, 10),
        (1, 8),
        (2, 996),
        (2, 400),
        (4, 30),
    ] {
        for off in 0..4 + dice.roll(6) {
            texts[n][at + off] = line(&mut dice, &format!("new{n}_{at}_{off}"));
        }
        let text = texts[n][at].clone();
        if dice.roll(2) == 0 {
            notes.push(Note {
                path: format!("src/f{n}.rs"),
                ..note(
                    &format!("note-{n}-{at}"),
                    at as u32 + 1,
                    &text,
                    &"why is this line here ".repeat(1 + dice.roll(40)),
                )
            });
        }
        scratch.write(&format!("src/f{n}.rs"), texts[n].join("\n") + "\n");
        if n == 1 {
            // Staged, and edited again below: a diff in both runs.
            scratch.git(&["add", "src/f1.rs"]);
            texts[1][20] = line(&mut dice, "again");
            scratch.write("src/f1.rs", texts[1].join("\n") + "\n");
        }
    }
    if pictures {
        scratch.write("src/f2a.png", png(400, 300, 2));
    }
    (scratch, notes)
}

struct Pane {
    app: App,
    highlighter: Highlighter,
    history: History,
    area: Rect,
    /// The worker's wakes, where the frame has one.
    wakes: Option<Receiver<()>>,
}

/// One painted position.
struct Shot {
    view: View,
    /// The thumb's first track row and its length, or `None` with no bar.
    thumb: Option<(usize, usize)>,
    track: usize,
}

impl Pane {
    fn new(width: u16, height: u16) -> Self {
        Self {
            app: App::new(),
            highlighter: Highlighter::eager(),
            history: History::new(),
            area: Rect::new(0, 0, width, height),
            wakes: None,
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
        body_layout(
            self.area,
            &self.chrome(),
            frame.files().len(),
            vigia::list_rows_wanted(frame.files()),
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
            .view(frame, &mut self.highlighter, &self.history, body)
            .expect("view");
        let chrome = self.chrome();
        let mut buf = Buffer::empty(self.area);
        render(
            &mut buf,
            self.area,
            &view,
            &Theme::default(),
            Glyphs::default(),
            &chrome,
        );
        assert_eq!(view.steps().len(), view.rows.len(), "a row is not a step");
        let diff = regions(self.area, &chrome, &view).diff;
        let (top, rows) = diff.track;
        let filled: Vec<usize> = diff.bar.map_or_else(Vec::new, |column| {
            (0..usize::from(rows))
                .filter(|at| buf[(column, top + *at as u16)].symbol() == "\u{2588}")
                .collect()
        });
        Shot {
            thumb: filled.first().map(|first| (*first, filled.len())),
            track: usize::from(rows),
            view,
        }
    }

    /// The pane over the diff `scratch` holds, at its top and following nothing.
    fn open(frame: &mut Frame, width: u16, wrap: bool) -> Self {
        frame.show_staged(true);
        frame.advance().expect("advance");
        let mut pane = Self::new(width, 34);
        if wrap {
            pane.act(frame, Action::ToggleWrap);
        }
        pane.act(frame, Action::Top);
        pane.shot(frame);
        pane
    }

    fn step(&mut self, frame: &mut Frame, rows: isize) -> Shot {
        self.act(frame, Action::Scroll(rows));
        self.settled(frame)
    }

    /// The screen once the worker owes it nothing.
    fn settled(&mut self, frame: &mut Frame) -> Shot {
        loop {
            let shot = self.shot(frame);
            let Some(wakes) = self.wakes.as_ref().filter(|_| !shot.view.stale.is_empty()) else {
                return shot;
            };
            wakes
                .recv_timeout(Duration::from_secs(30))
                .expect("the worker never answered");
        }
    }

    /// Paint until every file is counted.
    fn counted(&mut self, frame: &mut Frame) {
        while self.settled(frame).view.churn.is_none() {
            let wakes = self.wakes.as_ref().expect("only a worker counts later");
            wakes
                .recv_timeout(Duration::from_secs(30))
                .expect("the worker never counted");
        }
    }

    /// Every place a step down reaches, from the top.
    fn places(&mut self, frame: &mut Frame) -> Vec<Position> {
        self.act(frame, Action::Top);
        let mut places = vec![self.shot(frame).view.top];
        loop {
            let top = self.step(frame, 1).view.top;
            if places.last() == Some(&top) {
                return places;
            }
            places.push(top);
        }
    }
}

/// The screen that opens on row `under` of the first line that has as many.
fn inside(pane: &mut Pane, frame: &mut Frame, under: usize) -> View {
    let places = pane.places(frame);
    let place = places.iter().position(|place| place.under == under);
    pane.act(frame, Action::Top);
    pane.shot(frame);
    pane.step(frame, place.expect("a long line") as isize).view
}

/// What a walked diff holds beside its lines.
#[derive(Clone, Copy, PartialEq)]
enum With {
    Text,
    Worker,
    NotesAndPictures,
}

/// Give `frame` a worker, and answer its wakes.
fn hire(frame: &mut Frame) -> Receiver<()> {
    let (tx, wakes) = channel();
    let workdir = frame.worktree().workdir().to_path_buf();
    frame.hand_to(vigia::rediff_in(workdir, move || {
        let _ = tx.send(());
    }));
    wakes
}

/// Walk generated diffs to their end and back, one step and one paint at a time.
fn walk(name: &str, wrap: bool, with: With) {
    for (width, seed) in [40u16, 60, 80, 120].into_iter().zip(1u64..) {
        for seed in [seed, seed + 4] {
            let hung = with == With::NotesAndPictures;
            let (scratch, notes) = mixed(&format!("{name}-{seed}"), seed, hung);
            let worktree = scratch.worktree();
            let mut frame = worktree.frame();
            let wakes = (with == With::Worker).then(|| hire(&mut frame));
            let mut pane = Pane::open(&mut frame, width, wrap);
            pane.wakes = wakes;
            pane.counted(&mut frame);
            // The first move after a count takes the line-number column of the whole
            // diff, which breaks lines elsewhere.
            pane.step(&mut frame, 1);
            pane.step(&mut frame, -1);
            pane.app.draw_pictures(hung);
            if hung {
                pane.app.set_notes(notes);
            }
            let down = one_way(
                &mut pane,
                &mut frame,
                1,
                &format!("{width} seed {seed} down"),
            );
            let mut up = one_way(
                &mut pane,
                &mut frame,
                -1,
                &format!("{width} seed {seed} up"),
            );
            up.reverse();
            assert!(
                down.len() > 80,
                "{width} seed {seed}: the diff is too short to walk"
            );
            assert_eq!(down, up, "{width} seed {seed}: up did not retrace down");
        }
    }
}

/// Step until nothing moves, checking each screen against the one before.
fn one_way(pane: &mut Pane, frame: &mut Frame, by: isize, case: &str) -> Vec<Position> {
    let mut last = pane.shot(frame);
    let mut places = vec![last.view.top];
    let total = last.view.bar_total();
    let long = last.thumb.expect("a bar").1;
    loop {
        let shot = pane.step(frame, by);
        let case = format!("{case}, {:?} to {:?}", last.view.top, shot.view.top);
        assert_eq!(
            shot.view.bar_total(),
            total,
            "{case}: the diff changed length"
        );
        let (first, length) = shot.thumb.expect("a bar");
        assert_eq!(length, long, "{case}: the thumb changed length");
        if shot.view.top == last.view.top {
            let end = if by > 0 { shot.track - length } else { 0 };
            assert_eq!(first, end, "{case}: the thumb stopped short of the end");
            return places;
        }
        let (above, below) = if by > 0 {
            (&last, &shot)
        } else {
            (&shot, &last)
        };
        assert_eq!(
            moved(&above.view, &below.view),
            Some(1),
            "{case}: not one row"
        );
        assert!(above.thumb <= below.thumb, "{case}: the thumb went back");
        let now = breaks(&shot.view);
        for (line, cuts) in breaks(&last.view) {
            if let Some(cut) = now.get(&line) {
                assert_eq!(*cut, cuts, "{case}: line {} broke elsewhere", line.0);
            }
        }
        places.push(shot.view.top);
        last = shot;
    }
}

#[test]
fn unwrapped_walk() {
    walk("walk-plain", false, With::Text);
}

#[test]
fn unwrapped_hung_walk() {
    walk("walk-plain-hung", false, With::NotesAndPictures);
}

#[test]
fn wrapped_walk() {
    walk("walk-wrap", true, With::Text);
}

#[test]
fn wrapped_worker_walk() {
    walk("walk-worker", true, With::Worker);
}

#[test]
fn wrapped_hung_walk() {
    walk("walk-hung", true, With::NotesAndPictures);
}

/// Several keys land between two paints, and a page or a wheel notch is several
/// rows at once.
#[test]
fn steps_between_paints() {
    for (wrap, hung) in [(true, false), (true, true), (false, true)] {
        let (scratch, notes) = mixed(&format!("walk-batch-{wrap}-{hung}"), 3, hung);
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        let mut pane = Pane::open(&mut frame, 60, wrap);
        pane.app.draw_pictures(hung);
        if hung {
            pane.app.set_notes(notes);
        }
        let places = pane.places(&mut frame);
        let last = places.len() - 1;
        let mut dice = Dice(41);
        let mut at = last;
        for _ in 0..if wrap { 200 } else { 600 } {
            let mut net = 0isize;
            // One direction near an end, where a step can have nowhere to go.
            let edge = at < 260 || at + 260 > last;
            let way = if dice.roll(2) == 0 { 1 } else { -1 };
            for _ in 0..1 + dice.roll(4) {
                let turn = if edge || dice.roll(3) > 0 { way } else { -way };
                let rows = turn * (1 + dice.roll(60) as isize);
                pane.act(&mut frame, Action::Scroll(rows));
                net += rows;
            }
            let was = at;
            at = at.saturating_add_signed(net).min(last);
            let top = pane.shot(&mut frame).view.top;
            assert_eq!(top, places[at], "wrap {wrap}: {net} rows from {was}");
        }
    }
}

/// A page keeps one row of the screen before it, and a drag puts the thumb
/// under the pointer.
#[test]
fn pages_and_drags() {
    for (wrap, hung, noted) in [
        (true, false, false),
        (true, true, false),
        (true, true, true),
        (false, false, false),
        (false, true, true),
    ] {
        let (scratch, notes) = mixed(&format!("walk-jump-{wrap}-{hung}-{noted}"), 5, hung);
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        let mut pane = Pane::open(&mut frame, 60, wrap);
        pane.app.draw_pictures(hung);
        if noted {
            pane.app.set_notes(notes);
        }
        let places = pane.places(&mut frame);
        let last = places.len() - 1;
        let height = pane.body(&frame).diff;
        pane.act(&mut frame, Action::Top);
        pane.shot(&mut frame);
        for page in 1..=last.div_ceil(height - 1) {
            pane.act(&mut frame, Action::Page(1));
            let top = pane.shot(&mut frame).view.top;
            let to = (page * (height - 1)).min(last);
            assert_eq!(top, places[to], "wrap {wrap}: page {page}");
        }

        let mut before = 0;
        for tenth in 0..=40u32 {
            let at = vigia::TRACK_SCALE * tenth / 40;
            pane.act(&mut frame, Action::DiffTo(at));
            let shot = pane.shot(&mut frame);
            let place = places.iter().position(|place| *place == shot.view.top);
            let place = place.expect("a drag landed on no step's place");
            assert!(place >= before, "wrap {wrap}: a drag down went up");
            // The lines whose rows are counted a row off move it by those rows,
            // and a note's rows are not counted at all.
            let wanted = last * tenth as usize / 40;
            assert!(
                noted || place.abs_diff(wanted) <= last / 50 + 1,
                "wrap {wrap}: {tenth}/40 of the track is row {wanted}, and the drag is at {place}"
            );
            assert_eq!(shot.view.rows.len(), height, "wrap {wrap}: a short screen");
            let (thumb, length) = shot.thumb.expect("a bar");
            let under = (shot.track - length) * tenth as usize / 40;
            assert!(
                thumb.abs_diff(under) <= 1,
                "wrap {wrap}: {tenth}/40 of the track drew the thumb at {thumb}, not {under}"
            );
            before = place;
        }
        assert_eq!(
            before, last,
            "wrap {wrap}: the bottom of the track is not the end"
        );
        let up = pane.step(&mut frame, -1).view.top;
        assert_eq!(
            up,
            places[last - 1],
            "wrap {wrap}: a step up from a drag's end"
        );
    }
}

/// The top row's file, its row in it, and the text of the first two rows.
fn standing(pane: &mut Pane, frame: &mut Frame) -> (usize, usize, [String; 2]) {
    let shot = pane.shot(frame);
    let text = |at: usize| match &shot.view.rows[at] {
        Row::Line { text, .. } | Row::Wrap { text, .. } => text.clone(),
        _ => String::new(),
    };
    (shot.view.top.file, shot.view.top.row, [text(0), text(1)])
}

/// A resize or `w` moves no text off the top.
#[test]
fn width_keeps_place() {
    let (scratch, _) = mixed("walk-width", 2, false);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let mut pane = Pane::open(&mut frame, 60, true);
    let places = pane.places(&mut frame);
    let mut inside = 0;
    for place in (0..places.len()).step_by(7) {
        pane.act(&mut frame, Action::Top);
        pane.shot(&mut frame);
        let (file, row, text) = {
            pane.act(&mut frame, Action::Scroll(place as isize));
            standing(&mut pane, &mut frame)
        };
        // The clamp is what moves the last screenful.
        if place + 80 > places.len() {
            break;
        }
        inside += usize::from(places[place].under > 0);
        let start: String = text[0].chars().take(6).collect();
        for change in ["narrow", "wide", "off"] {
            match change {
                "narrow" => pane.area.width = 41,
                "wide" => pane.area.width = 133,
                _ => pane.act(&mut frame, Action::ToggleWrap),
            }
            // Twice, since a paint that stored a rounded place would drift.
            standing(&mut pane, &mut frame);
            let (to_file, to_row, now) = standing(&mut pane, &mut frame);
            assert_eq!(
                (to_file, to_row),
                (file, row),
                "{change}: row {place} left its line"
            );
            if change != "off" && !start.is_empty() {
                // The row can end inside those characters.
                let found = now.concat().find(&start);
                assert!(
                    found.is_some_and(|found| found < now[0].len()),
                    "{change}: row {place} lost the text it stood on"
                );
            }
            pane.area.width = 60;
            if change == "off" {
                pane.act(&mut frame, Action::ToggleWrap);
            }
            let top = pane.shot(&mut frame).view.top;
            assert_eq!(top, places[place], "{change} and back moved row {place}");
        }
    }
    assert!(inside > 10, "no place inside a wrapped line was tried");
}

/// `count` lines, line `at` being one of `long` words.
fn lines_with(at: usize, count: usize, long: usize) -> String {
    (0..count)
        .map(|n| {
            if n == at {
                format!(
                    "long {}
",
                    words(long, " word")
                )
            } else {
                format!(
                    "line {n}
"
                )
            }
        })
        .collect()
}

#[test]
fn shorter_line_keeps_place() {
    let scratch = Scratch::new("walk-shorter");
    scratch.write("a.txt", lines_with(500, 45, 0));
    scratch.commit_all("base");
    scratch.write("a.txt", lines_with(40, 90, 200));
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let mut pane = Pane::open(&mut frame, 40, true);
    let stood = inside(&mut pane, &mut frame, 20).top;
    let text = |row: &Row| match row {
        Row::Line { text, .. } | Row::Wrap { text, .. } => text.clone(),
        row => panic!("not a line: {row:?}"),
    };
    let was = text(&pane.shot(&mut frame).view.rows[0]);
    for long in [190, 100, 30, 3] {
        scratch.write("a.txt", lines_with(40, 90, long));
        frame.advance().expect("advance");
        let view = pane.shot(&mut frame).view;
        if long == 190 {
            assert_eq!((text(&view.rows[0]), view.top), (was.clone(), stood));
        }
        assert_eq!(
            (view.top.file, view.top.row),
            (stood.file, stood.row),
            "{long} words"
        );
        assert!(
            view.top.under <= stood.under,
            "{long} words: past the line's end"
        );
        assert!(!text(&view.rows[0]).is_empty(), "{long} words: a blank top");
    }
    let row = |place: &Position| (place.row, place.under);
    let here = pane.shot(&mut frame).view.top;
    let next = pane.step(&mut frame, 1).view.top;
    assert!(
        row(&next) > row(&here),
        "a step down from a shorter line stayed"
    );
}

/// A thousandth line written off the screen widens the number column once.
#[test]
fn wider_numbers_keep_place() {
    let scratch = Scratch::new("walk-digits");
    scratch.write("a.txt", lines_with(20, 60, 150));
    scratch.write("b.txt", lines_with(0, 999, 0));
    scratch.commit_all("base");
    scratch.write("a.txt", lines_with(21, 60, 150));
    scratch.write(
        "b.txt",
        lines_with(0, 998, 0)
            + "changed
",
    );
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let mut pane = Pane::open(&mut frame, 40, true);
    let was = inside(&mut pane, &mut frame, 9);
    scratch.write(
        "b.txt",
        lines_with(0, 998, 0)
            + "changed
more
",
    );
    frame.advance().expect("advance");
    let now = pane.shot(&mut frame).view;
    assert_eq!((was.gutter, now.gutter), (Some(3), Some(4)));
    assert_eq!((now.top.file, now.top.row), (was.top.file, was.top.row));
    let text = |view: &View| match &view.rows[0] {
        Row::Wrap { text, .. } => text.clone(),
        row => panic!("not inside the line: {row:?}"),
    };
    let (was, now_text) = (text(&was), text(&now));
    let start: String = was.trim().chars().take(6).collect();
    assert!(now_text.contains(&start), "{now_text:?} lost {start:?}");
    let (total, top) = (now.bar_total(), now.top);
    let still = pane.shot(&mut frame).view;
    assert_eq!(
        (still.bar_total(), still.top),
        (total, top),
        "the change was not once"
    );
}

/// Rows the text moved up between two screens, or `None` where no move of one
/// screen gives the other.
fn moved(from: &View, to: &View) -> Option<usize> {
    (0..from.rows.len()).find(|&by| {
        let kept = &from.rows[by..];
        kept.len() <= to.rows.len() && kept.iter().zip(&to.rows).all(|(a, b)| same(a, b))
    })
}

fn same(a: &Row, b: &Row) -> bool {
    match (a, b) {
        (
            Row::Line {
                number: a, text: x, ..
            },
            Row::Line {
                number: b, text: y, ..
            },
        ) => a == b && x == y,
        (Row::Wrap { text: x, .. }, Row::Wrap { text: y, .. }) => x == y,
        _ => a == b,
    }
}

/// Where each line whole on this screen breaks.
fn breaks(view: &View) -> std::collections::HashMap<(u32, bool, String), Vec<usize>> {
    let mut found = std::collections::HashMap::new();
    let mut at = 0;
    while at < view.rows.len() {
        let Row::Line {
            kind, number, text, ..
        } = &view.rows[at]
        else {
            at += 1;
            continue;
        };
        let (mut whole, mut cuts) = (text.clone(), vec![text.len()]);
        at += 1;
        while let Some(Row::Wrap { text, .. }) = view.rows.get(at) {
            whole.push_str(text);
            cuts.push(text.len());
            at += 1;
        }
        if at < view.rows.len() {
            found.insert((*number, *kind == LineKind::Removed, whole), cuts);
        }
    }
    found
}

/// Steps taken while the worker reads the files they land in are kept, and the
/// thumb moves for its answer and not for the steps.
#[test]
fn late_worker_keeps_steps() {
    let (scratch, _) = mixed("walk-late", 4, false);
    let worktree = scratch.worktree();
    // Unwrapped, a row of an unread file is a row of the screen.
    for (wrap, rows) in [(false, [60, 6, 13]), (true, [1, 2, 3])] {
        let mut frame = worktree.frame();
        let places = Pane::open(&mut frame, 60, wrap).places(&mut frame);
        let mut frame = worktree.frame();
        let wakes = hire(&mut frame);
        let mut pane = Pane::open(&mut frame, 60, wrap);
        pane.wakes = Some(wakes);
        pane.settled(&mut frame);
        frame.worker().expect("a worker").hold(true);
        for rows in rows {
            pane.act(&mut frame, Action::Scroll(rows));
            pane.shot(&mut frame);
        }
        frame.worker().expect("a worker").hold(false);
        pane.counted(&mut frame);
        let top = pane.settled(&mut frame).view.top;
        let at = rows.iter().sum::<isize>() as usize;
        assert_eq!(top, places[at], "wrap {wrap}: the steps were lost");
        if wrap {
            thumb_waits(&scratch, &mut pane, &mut frame, &places[at..]);
        }
    }
}

/// Step down `places` while the worker holds an edit's answer, and count how
/// often the bar changed once it lands.
fn thumb_waits(scratch: &Scratch, pane: &mut Pane, frame: &mut Frame, places: &[Position]) {
    // An edit off the screen, large enough for the worker, with its answer held.
    scratch.write("src/f4.rs", words(4000, "a line\n"));
    scratch.wait_settled();
    frame.worker().expect("a worker").hold(true);
    frame.advance().expect("advance");
    let was = pane.shot(frame);
    let bar = |shot: &Shot| (shot.view.bar_total(), shot.thumb.map(|(_, length)| length));
    for place in &places[1..=10] {
        pane.act(frame, Action::Scroll(1));
        let shot = pane.shot(frame);
        assert_eq!(bar(&shot), bar(&was), "the thumb moved before the answer");
        assert_eq!(shot.view.top, *place, "a step moved another way");
    }
    frame.worker().expect("a worker").hold(false);
    let mut totals = vec![was.view.bar_total()];
    let wakes = pane.wakes.take().expect("wakes");
    while wakes.recv_timeout(Duration::from_secs(4)).is_ok() {
        totals.push(pane.shot(frame).view.bar_total());
    }
    totals.dedup();
    assert!(
        totals.len() == 2,
        "the thumb did not settle once: {totals:?}"
    );
}

/// A note is written on the line the reader sees, though its first row is above
/// the screen.
#[test]
fn anchor_inside_a_line() {
    let scratch = Scratch::new("walk-anchor");
    scratch.write("a.txt", lines_with(500, 45, 0));
    scratch.commit_all("base");
    scratch.write("a.txt", lines_with(40, 90, 200));
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let mut pane = Pane::open(&mut frame, 40, true);
    let view = inside(&mut pane, &mut frame, 5);
    let anchor = view.anchor_at(0).expect("no note can be written here");
    let whole = format!("long {}", words(200, " word"));
    assert_eq!((anchor.line, anchor.path.as_str()), (41, "a.txt"));
    assert_eq!(anchor.text, whole, "the note's line is a piece of it");
    assert_eq!(
        view.lines_in((0, 0)),
        Some(vec![whole]),
        "a copy is a piece of the line"
    );
}

/// A diff of one long line among short ones, and a pane inside it.
fn long_line<'w>(scratch: &Scratch, frame: &mut Frame<'w>, width: u16) -> (Pane, View) {
    let mut pane = Pane::open(frame, width, true);
    let view = inside(&mut pane, frame, 9);
    assert_eq!(view.top.under, 9, "{}", scratch.root().display());
    (pane, view)
}

fn long_fixture(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write("a.txt", lines_with(500, 45, 0));
    scratch.commit_all("base");
    scratch.write("a.txt", lines_with(40, 90, 200));
    scratch
}

/// A note box opened inside a line, wherever it pulls the screen, gives the
/// place back when it closes.
#[test]
fn box_gives_the_place_back() {
    let scratch = long_fixture("walk-box");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let (mut pane, view) = long_line(&scratch, &mut frame, 40);
    for at in [0, view.rows.len() - 1] {
        let anchor = view.anchor_at(at).expect("a line to write on");
        pane.app.open_box(anchor, None);
        let pulled = pane.shot(&mut frame).view;
        assert_eq!(pulled.top, view.top, "row {at}: the box moved the reader");
        pane.app.take_box().expect("the box");
        let back = pane.shot(&mut frame).view;
        assert_eq!((back.top, &back.rows), (view.top, &view.rows), "row {at}");
    }
}

/// The same at the end of the diff, where the box's own rows are gone once it
/// closes.
#[test]
fn box_at_the_end() {
    let scratch = long_fixture("walk-box-end");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let mut pane = Pane::open(&mut frame, 40, true);
    let end = pane.step(&mut frame, 10_000).view;
    assert!(
        end.ended && end.top.row > 0,
        "not at the end: {:?}",
        end.top
    );
    for at in [2, end.rows.len() / 2, end.rows.len() - 1] {
        // Without the anchor a follow lands with, no frame pulls it back.
        let anchor = end.anchor_at(at).expect("a line to write on");
        pane.app.open_box(anchor, None);
        for _ in 0..3 {
            assert_eq!(pane.shot(&mut frame).view.top, end.top, "row {at}, open");
        }
        pane.app.take_box().expect("the box");
        let back = pane.shot(&mut frame).view;
        assert_eq!((back.top, &back.rows), (end.top, &end.rows), "row {at}");
    }
    let last = end.anchor_at(end.rows.len() - 1).expect("the last line");
    pane.app.open_box(last, None);
    pane.shot(&mut frame);
    let below = pane.step(&mut frame, 50).view.top;
    assert_eq!(below, end.top, "a place past the end without the box");
}

/// The same where the screen opens on a row of a note under the box's line.
#[test]
fn box_over_a_note() {
    let scratch = long_fixture("walk-box-note");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let (mut pane, view) = long_line(&scratch, &mut frame, 40);
    let anchor = view.anchor_at(0).expect("a line to write on");
    pane.app.set_notes(vec![Note {
        path: anchor.path.clone(),
        ..note("n1", anchor.line, &anchor.text, &words(120, "why "))
    }]);
    let on_note = |view: &View| matches!(view.rows[0], Row::Note { .. });
    let mut stood = pane.shot(&mut frame).view;
    while !on_note(&stood) {
        stood = pane.step(&mut frame, 1).view;
    }
    stood = pane.step(&mut frame, 1).view;
    assert!(on_note(&stood));
    pane.app.open_box(anchor, None);
    for _ in 0..3 {
        assert_eq!(pane.shot(&mut frame).view.top, stood.top, "open");
    }
    pane.app.take_box().expect("the box");
    let back = pane.shot(&mut frame).view;
    assert_eq!((back.top, &back.rows), (stood.top, &stood.rows));
}

/// A note deleted under a screen that opens on its rows leaves the screen on the
/// line it was pinned to.
#[test]
fn deleted_note_keeps_line() {
    let scratch = long_fixture("walk-note-gone");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let (mut pane, view) = long_line(&scratch, &mut frame, 40);
    let anchor = view.anchor_at(0).expect("a line to write on");
    let length = pane.places(&mut frame);
    let last = length
        .iter()
        .rfind(|place| (place.file, place.row) == (view.top.file, view.top.row))
        .copied();
    pane.app.set_notes(vec![Note {
        path: anchor.path.clone(),
        ..note("n1", anchor.line, &anchor.text, &words(120, "why "))
    }]);
    pane.act(&mut frame, Action::Top);
    let mut stood = pane.shot(&mut frame).view;
    while !matches!(stood.rows[3], Row::Note { .. }) || !matches!(stood.rows[0], Row::Note { .. }) {
        stood = pane.step(&mut frame, 1).view;
    }
    pane.app.set_notes(Vec::new());
    assert_eq!(Some(pane.shot(&mut frame).view.top), last);
}

/// The mark of a note on a line the screen opens inside is on the first row the
/// reader sees of it, so a press there finds the note.
#[test]
fn mark_inside_a_line() {
    let scratch = long_fixture("walk-mark");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let (mut pane, view) = long_line(&scratch, &mut frame, 40);
    let anchor = view.anchor_at(0).expect("a line to write on");
    pane.app.set_notes(vec![Note {
        path: anchor.path.clone(),
        ..note("n1", anchor.line, &anchor.text, "why")
    }]);
    let marked = pane.shot(&mut frame).view;
    assert_eq!(marked.top, view.top);
    assert_eq!(marked.marked_at(0), ["n1"]);
}

/// A pane that comes back to a worktree at another width opens on the text it
/// left.
#[test]
fn worktree_keeps_the_place() {
    let scratch = long_fixture("walk-back");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let (mut pane, _) = long_line(&scratch, &mut frame, 40);
    let kept = pane.app.kept();
    pane.area.width = 80;
    let stayed = pane.shot(&mut frame).view.top;
    assert_ne!(stayed.under, 9, "the width changed nothing");
    pane.app.leave_worktree();
    pane.app.restore_place(&kept);
    assert_eq!(pane.shot(&mut frame).view.top, stayed);
}

/// Every image is sized on the worker, and all of them reach the bar in one
/// paint: before it and after it, no step changes the thumb.
#[test]
fn images_settle_once() {
    const IMAGES: u32 = 30;
    for wrap in [false, true] {
        let scratch = Scratch::new(&format!("walk-images-{wrap}"));
        let name = |n: u32| format!("img/{n:02}.png");
        (0..IMAGES).for_each(|n| scratch.write(&name(n), png(200 + n, 150, 1)));
        scratch.write("z.txt", lines_with(60, 0, 0));
        scratch.commit_all("base");
        (0..IMAGES).for_each(|n| scratch.write(&name(n), png(200, 150 + n * 9, 2)));
        scratch.write("z.txt", lines_with(60, 9, 40));
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        let wakes = hire(&mut frame);
        frame.worker().expect("a worker").hold(true);
        // Its own counts, on however slow a machine: the worker is held.
        frame.count_for(Duration::from_secs(60));
        let mut pane = Pane::open(&mut frame, 60, wrap);
        pane.app.draw_pictures(true);

        let bar = |shot: &Shot| (shot.view.bar_total(), shot.thumb.map(|(_, length)| length));
        let was = bar(&pane.shot(&mut frame));
        for step in 0..60 {
            pane.act(&mut frame, Action::Scroll(1));
            let now = bar(&pane.shot(&mut frame));
            assert_eq!(now, was, "wrap {wrap}: step {step} before the sizes");
        }
        // Counted again while the worker has them, as on the wake that ends the
        // margin they were written in.
        scratch.write(&name(2), png(200, 150 + 2 * 9, 2));
        scratch.write(&name(20), png(200, 150 + 20 * 9, 2));
        scratch.wait_settled();
        frame.advance().expect("advance");
        assert_eq!(
            bar(&pane.shot(&mut frame)),
            was,
            "wrap {wrap}: counted again"
        );
        frame.worker().expect("a worker").hold(false);
        let mut bars = vec![was];
        while wakes.recv_timeout(Duration::from_secs(2)).is_ok() {
            pane.act(&mut frame, Action::Scroll(1));
            bars.push(bar(&pane.shot(&mut frame)));
        }
        bars.dedup();
        assert_eq!(bars.len(), 2, "wrap {wrap}: not settled once: {bars:?}");

        pane.act(&mut frame, Action::Top);
        let mut last = None;
        while last != Some(pane.app.position()) {
            last = Some(pane.app.position());
            assert_eq!(
                bar(&pane.shot(&mut frame)),
                bars[1],
                "wrap {wrap}: {last:?}"
            );
            pane.act(&mut frame, Action::Scroll(1));
            pane.shot(&mut frame);
        }
        // An edit keeps the sizes known until the new ones are in.
        scratch.write(&name(3), png(200, 400, 3));
        frame.advance().expect("advance");
        assert_eq!(bar(&pane.shot(&mut frame)), bars[1], "wrap {wrap}: an edit");
    }
}

/// Images written again count at their new sizes, on the screen and off it.
#[test]
fn image_edit_settles() {
    let scratch = Scratch::new("walk-image-again");
    let name = |n: u32| format!("img/{n:02}.png");
    (0..12).for_each(|n| scratch.write(&name(n), png(200, 150, 1)));
    scratch.commit_all("base");
    (0..12).for_each(|n| scratch.write(&name(n), png(200, 200, 2)));
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let wakes = hire(&mut frame);
    let mut pane = Pane::open(&mut frame, 60, false);
    pane.app.draw_pictures(true);
    let settle = |pane: &mut Pane, frame: &mut Frame| {
        pane.shot(frame);
        while wakes.recv_timeout(Duration::from_secs(1)).is_ok() {
            pane.shot(frame);
        }
        pane.shot(frame).view.bar_total()
    };
    let before = settle(&mut pane, &mut frame);
    // Small enough to be counted without the worker.
    scratch.write(&name(11), png(20, 70, 3));
    scratch.wait_settled();
    frame.advance().expect("advance");
    frame.worker().expect("a worker").hold(true);
    let waiting = pane.shot(&mut frame).view.bar_total();
    assert_eq!(waiting, before, "the old sizes went before the new came");
    // Written once more after the worker sized it and before a paint heard so,
    // and counted by a drag, which paints nothing.
    frame.worker().expect("a worker").hold(false);
    while wakes.recv_timeout(Duration::from_secs(1)).is_ok() {}
    scratch.write(&name(0), png(200, 700, 3));
    scratch.write(&name(11), png(20, 200, 4));
    scratch.wait_settled();
    frame.advance().expect("advance");
    pane.act(&mut frame, Action::DiffTo(0));
    let grown = settle(&mut pane, &mut frame);
    assert!(grown > before, "{grown} rows, {before} before");
    let mut fresh = worktree.frame();
    let mut other = Pane::open(&mut fresh, 60, false);
    other.app.draw_pictures(true);
    assert_eq!(other.shot(&mut fresh).view.bar_total(), grown);
}

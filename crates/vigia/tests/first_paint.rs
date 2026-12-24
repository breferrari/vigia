//! I7, held against the shell rather than against the core.

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use vigia::{App, Body, Glyphs, Pointing, Row, Theme, body_layout, render};
use vigia_core::{ChangeKind, Frame, Highlighter, History, Samples, Standing, Worktree};

use support::{
    Scratch, absolute_gates_apply, budget, exclusively_timed, highlight_delta, holds_p99_rounds,
};

/// I7: startup to first paint.
const I7_STARTUP: Duration = Duration::from_millis(50);

/// I9: a paint in a pane that is open.
const I9_FRAME: Duration = Duration::from_millis(16);

/// The fixture the I4 and I9 gates use, so the numbers are comparable.
const FILES: usize = 100;
const LINES: usize = 500;

/// An ordinary terminal.
fn area() -> Rect {
    Rect::new(0, 0, 80, 24)
}

/// What one cold start cost, and what it drew.
struct FirstPaint {
    /// Discover, advance, build a highlighter, collect and paint.
    first: Duration,
    /// The frame after it, which is the one that pays for the compile.
    second: Duration,
    /// Rows the first frame's body had, which is not recoverable from the rows
    /// themselves: it is `Body::diff`, and a frame that drew too few is exactly
    /// what this gate must not accept.
    height: usize,
    /// Rows the whole body holds, drawn or scrolled past, which is what tells
    /// two runs over one tree apart on a pane that clips both.
    total_rows: usize,
    /// The two frames' rows with every span stripped.
    plain: Vec<Row>,
    coloured: Vec<Row>,
    /// Lines the first frame parsed, and the second.
    parsed_first: u64,
    parsed_second: u64,
}

/// One cold start, staged as `vigia::run` stages it.
fn cold_start(root: &std::path::Path) -> FirstPaint {
    cold_start_at(root, &Standing::Current)
}

/// The same cold start, walking whichever position `standing` names.
fn cold_start_at(root: &std::path::Path, standing: &Standing) -> FirstPaint {
    let began = Instant::now();
    let worktree = Worktree::discover(root).expect("discover");
    let mut frame = worktree.frame();
    frame.stand(standing.clone());
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    let mut app = App::new();
    let history = History::new();

    let chrome = app.chrome(
        "fixture",
        None,
        vigia::Stood { standing, now: 0 },
        Pointing::default(),
        Default::default(),
        "",
    );
    let body = body_layout(area(), &chrome, frame.files().len(), frame.files().len());
    let theme = Theme::default();
    let mut buf = Buffer::empty(area());

    let before = highlighter.stats();
    let view = app
        .view(&mut frame, &mut highlighter, &history, body)
        .expect("view");
    render(&mut buf, area(), &view, &theme, Glyphs::default(), &chrome);
    let first = began.elapsed();
    let parsed_first = highlight_delta(before, highlighter.stats()).lines;
    let total_rows = view.total_rows;
    let plain = stripped(&view.rows);

    // The frame after it, timed separately, and it is an eager highlighter's second
    // frame rather than the product's.
    let before = highlighter.stats();
    let began = Instant::now();
    let view = app
        .view(&mut frame, &mut highlighter, &history, body)
        .expect("view");
    let chrome = app.chrome(
        "fixture",
        None,
        vigia::Stood { standing, now: 0 },
        Pointing::default(),
        Default::default(),
        "",
    );
    render(&mut buf, area(), &view, &theme, Glyphs::default(), &chrome);
    let second = began.elapsed();
    let parsed_second = highlight_delta(before, highlighter.stats()).lines;
    let coloured = stripped(&view.rows);

    FirstPaint {
        total_rows,
        first,
        second,
        height: body.diff,
        plain,
        coloured,
        parsed_first,
        parsed_second,
    }
}

/// The same rows with every span removed, so two frames can be compared on
/// everything except the one thing that is meant to differ.
fn stripped(rows: &[Row]) -> Vec<Row> {
    rows.iter()
        .map(|row| match row {
            Row::Line {
                kind, number, text, ..
            } => Row::Line {
                kind: *kind,
                number: *number,
                text: text.clone(),
                spans: Vec::new(),
                emph: Vec::new(),
            },
            other => other.clone(),
        })
        .collect()
}

#[test]
fn the_shells_first_paint_holds_the_startup_budget() {
    let scratch = Scratch::large_diff("shell-i7", FILES, LINES);

    // Structural first, so a debug build still checks the shape even though it
    // cannot check the clock.
    let run = cold_start(scratch.root());

    // Non-vacuity, in the direction that matters most here: a frame is not allowed to
    // be fast because it drew less.
    assert_eq!(
        run.plain.len(),
        run.height,
        "the first paint drew {} of {} body rows, so it is fast because it drew \
         less rather than because it deferred the parse",
        run.plain.len(),
        run.height
    );

    // The assertion the row count cannot make. Deferring colour has to
    // change colour and nothing else, so the two frames must draw the same rows
    // once spans are taken out of the comparison.
    assert_eq!(
        run.plain, run.coloured,
        "the plain first frame and the coloured second one drew different rows, \
         so deferring the parse is changing what the reader sees rather than \
         only when it is coloured"
    );

    // And it really is the plain frame rather than a lucky one.
    assert_eq!(
        run.parsed_first, 0,
        "the first paint parsed {} lines, so it is still paying for the grammar \
         compile that I7 cannot afford",
        run.parsed_first
    );

    // And the product can still colour at all. Without this the whole gate is
    // satisfied by a build whose highlighter never runs, which is the exact
    // failure `SPEC.md` §7 names one invariant over.
    assert!(
        run.parsed_second > 0,
        "the second frame parsed nothing either, so this gate is timing a shell \
         that never highlights rather than one that defers"
    );

    if !absolute_gates_apply("cargo test --release -p vigia --test first_paint") {
        return;
    }
    let _timed = exclusively_timed();

    // Best of three, the idiom `crates/vigia-core/tests/budgets.rs` uses for its
    // absolute tier: what the code can do rather than what the machine happened to be
    // doing.
    let mut runs = Vec::new();
    for _ in 0..3 {
        runs.push(cold_start(scratch.root()));
    }
    let best = runs
        .iter()
        .min_by_key(|run| run.first)
        .expect("at least one run");

    eprintln!(
        "note: first paint {:?} (then {:?} for the frame that compiles the \
         grammar), over {FILES} files x {LINES} lines, {} rows drawn, {} lines \
         parsed on the first frame and {} on the second",
        best.first,
        best.second,
        best.plain.len(),
        best.parsed_first,
        best.parsed_second
    );

    assert!(
        best.first <= budget(I7_STARTUP),
        "I7: the shell's first paint took {:?}, over the {:?} budget. The frame \
         after it took {:?}, which is where the grammar compile lands",
        best.first,
        budget(I7_STARTUP),
        best.second
    );
}

/// A worktree of `files` files committed on a branch off a base, then rewritten.
///
/// The branch point is the base commit, so the two readings differ by an entire
/// commit: `current` sees the rewrite and `since` sees the files' whole contents.
/// That is the widest gap the two readings can have on one tree, which is what
/// makes it the fixture to price the new one against.
fn branched(name: &str, files: usize, lines: usize) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write("src/base.rs", "one\n");
    scratch.commit_all("baseline");
    scratch.git(&["checkout", "-q", "-b", "work"]);
    scratch.fill_large_diff(files, lines);
    scratch
}

/// I7 over the second reading, priced against the first on the same tree.
///
/// Standing somewhere else is a first paint of a new body rather than a frame,
/// so I7 is the bar and not I9. Two fixtures and both readings, **interleaved**
/// rather than run in blocks, so a machine that gets busy halfway moves both
/// numbers instead of one.
#[test]
fn standing_at_the_branch_point_holds_the_startup_budget() {
    let fixtures = [
        ("a small history", branched("shell-i7-since-small", 3, 40)),
        (
            "two hundred files",
            branched("shell-i7-since-wide", 200, LINES),
        ),
    ];

    // Structural first, so a debug build still checks that the fixture separates
    // the readings even where it cannot check the clock.
    for (what, scratch) in &fixtures {
        let worktree = Worktree::discover(scratch.root()).expect("discover");
        let (at, named) = worktree.branch_point().expect("a branch point");
        let since = Standing::Since { at, named };
        let live = cold_start_at(scratch.root(), &Standing::Current);
        let parked = cold_start_at(scratch.root(), &since);
        assert!(
            parked.total_rows != live.total_rows,
            "{what}: the branch point run laid out {} body rows and the live pane \
             {}, so the fixture is not separating the two readings and \
             the numbers below price one walk twice",
            parked.total_rows,
            live.total_rows
        );
    }

    if !absolute_gates_apply("cargo test --release -p vigia --test first_paint") {
        return;
    }
    let _timed = exclusively_timed();

    for (what, scratch) in &fixtures {
        let worktree = Worktree::discover(scratch.root()).expect("discover");
        let (at, named) = worktree.branch_point().expect("a branch point");
        let since = Standing::Since { at, named };

        // Alternated rather than blocked, and best of three each, which is the
        // idiom every absolute gate in this repository uses.
        let (mut live, mut parked) = (Vec::new(), Vec::new());
        for _ in 0..3 {
            live.push(cold_start_at(scratch.root(), &Standing::Current).first);
            parked.push(cold_start_at(scratch.root(), &since).first);
        }
        let best = |runs: &[Duration]| *runs.iter().min().expect("at least one run");
        let (live, parked) = (best(&live), best(&parked));

        eprintln!(
            "note: {what}: first paint {live:?} standing `current` and {parked:?} \
             standing at the branch point, against I7's {I7_STARTUP:?}"
        );

        assert!(
            parked <= budget(I7_STARTUP),
            "I7: {what}: the first paint at the branch point took {parked:?}, over \
             the {:?} budget. The same tree read `current` took {live:?}",
            budget(I7_STARTUP)
        );
    }
}

/// The opening two frames, as the state machine they are.
#[test]
fn the_first_frame_is_plain_and_owes_exactly_one_repaint() {
    let scratch = Scratch::large_diff("app-paint", 2, 8);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    let history = History::new();
    let body = Body::diff_only(8);

    let mut app = App::new();
    assert!(
        !app.owes_repaint(),
        "a shell that has drawn nothing is owed nothing; the debt is for a \
         plain frame that is already on screen"
    );

    // The plain one, which is I7's whole fix.
    let before = highlighter.stats();
    app.view(&mut frame, &mut highlighter, &history, body)
        .expect("view");
    assert_eq!(
        highlight_delta(before, highlighter.stats()).lines,
        0,
        "the first frame parsed, so the grammar compile is back on the frame \
         I7 gives fifty milliseconds to"
    );
    assert!(
        app.owes_repaint(),
        "the plain frame left no debt, so nothing makes the shell draw the \
         coloured one and the pane stays grey until something else wakes it"
    );

    // And the one that settles it.
    let before = highlighter.stats();
    app.view(&mut frame, &mut highlighter, &history, body)
        .expect("view");
    assert!(
        highlight_delta(before, highlighter.stats()).lines > 0,
        "the frame that settles the debt parsed nothing, so the shell never \
         colours at all"
    );
    assert!(
        !app.owes_repaint(),
        "the debt survived the frame that paid it, so `Shell::draw` would \
         loop forever"
    );

    // One direction only. A later frame must not re-owe, or a monitor would
    // draw every screen twice for the life of the process.
    app.view(&mut frame, &mut highlighter, &history, body)
        .expect("view");
    assert!(!app.owes_repaint());
}

#[test]
fn a_shell_past_its_first_paint_owes_nothing_and_colours_at_once() {
    // The test affordance, asserted rather than assumed: three gates depend
    // on it starting coloured, and if it ever stopped doing that they would
    // silently measure the plain frame instead.
    let scratch = Scratch::large_diff("app-paint-past", 2, 8);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    let history = History::new();

    let mut app = App::past_first_paint();
    assert!(!app.owes_repaint());
    let before = highlighter.stats();
    app.view(&mut frame, &mut highlighter, &history, Body::diff_only(8))
        .expect("view");
    assert!(
        highlight_delta(before, highlighter.stats()).lines > 0,
        "`past_first_paint`'s first frame drew plain, so every gate using it \
         to measure a coloured screen is measuring the opposite"
    );
    assert!(!app.owes_repaint());
}

/// The opening the shipped shell actually has, which the gate above
/// deliberately does not measure.
#[test]
fn the_opening_frames_never_compile_a_grammar_the_warmer_has_not_reached() {
    let scratch = Scratch::large_diff("first-paint-deferred", 4, 40);
    let worktree = Worktree::discover(scratch.root()).expect("discover");
    let mut frame = worktree.frame();
    frame.advance().expect("advance");

    // The shipped constructor, not the affordance every other gate here uses.
    let mut highlighter = Highlighter::new();
    let mut app = App::new();
    let history = History::new();
    let theme = Theme::default();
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
    let body = body_layout(area(), &chrome, frame.files().len(), frame.files().len());
    let mut buf = Buffer::empty(area());

    let mut draw = |app: &mut App, highlighter: &mut Highlighter| {
        let before = highlighter.stats();
        let view = app
            .view(&mut frame, highlighter, &history, body)
            .expect("view");
        render(&mut buf, area(), &view, &theme, Glyphs::default(), &chrome);
        highlight_delta(before, highlighter.stats()).lines
    };

    let first = draw(&mut app, &mut highlighter);
    let second = draw(&mut app, &mut highlighter);

    // Asserted apart, because only one of them is about this change.
    assert_eq!(
        first, 0,
        "the first frame parsed {first} lines, so I7's opening rule is broken \
         before this gate's own subject is even reached"
    );
    // The one the deferral owns.
    assert_eq!(
        second, 0,
        "the second frame parsed {second} lines under a grammar nothing has \
         compiled, so the reader waits on the 74-362ms it costs on a frame they \
         did not ask for"
    );
    assert!(
        !highlighter.wanted().is_empty(),
        "neither opening frame asked for a warm, so the diff on screen would \
         stay plain until the agent in the other pane happened to write again, \
         which on a tree nobody is touching is never"
    );

    // The warm the shell would spawn, served the way the shell serves it.
    let wanted = highlighter.wanted().to_vec();
    highlighter
        .warm_ahead(scratch.root().to_path_buf(), wanted, None)
        .join()
        .expect("the warmer thread");

    assert!(
        draw(&mut app, &mut highlighter) > 0,
        "the frame after the warm still parsed nothing, so the deferral is a \
         screen that never gains its colour rather than one that gains it late"
    );
}

/// I7 with a changed PNG first: the first frame draws its size line and the
/// rows held for its pictures, and decodes nothing. `SPEC.md` §11.1.
#[test]
fn png_first_paint() {
    picture_first_paint("a.png", support::screen_png(10), support::screen_png(200));
}

#[test]
fn svg_first_paint() {
    picture_first_paint(
        "a.svg",
        support::icon_svg(1).into_bytes(),
        support::icon_svg(2).into_bytes(),
    );
}

/// The same with a changed PDF first.
#[cfg(feature = "pdf")]
#[test]
fn pdf_first_paint() {
    picture_first_paint("a.pdf", support::icon_pdf(1), support::icon_pdf(200));
}

/// I7 with a changed picture first: `path` committed as `old` and rewritten
/// as `new`, and the first frame decodes nothing.
fn picture_first_paint(path: &str, old: Vec<u8>, new: Vec<u8>) {
    let scratch = Scratch::new("first-paint-picture");
    scratch.write(path, old);
    scratch.write("b.txt", support::numbered_lines(50));
    scratch.commit_all("baseline");
    scratch.write(path, new);
    scratch.write("b.txt", support::numbered_lines(60));
    let pane = Rect::new(0, 0, 120, 40);

    let _timed = exclusively_timed();
    // Best of three cold starts, the idiom the other first-paint gates use.
    let first = (0..3)
        .map(|_| picture_cold_start(&scratch, path, pane))
        .min()
        .expect("three runs");
    if !absolute_gates_apply("cargo test --release -p vigia --test first_paint") {
        return;
    }
    assert!(
        first < budget(I7_STARTUP),
        "I7: first paint with a changed {path} took {first:?} at best of three, over {:?}",
        budget(I7_STARTUP)
    );
}

/// One cold start over `scratch` to its first painted frame, which decodes
/// nothing; how long it took.
fn picture_cold_start(scratch: &Scratch, path: &str, pane: Rect) -> Duration {
    use vigia::pictures::{self, Inks, Pictures};

    let began = Instant::now();
    let worktree = Worktree::discover(scratch.root()).expect("discover");
    let mut frame = worktree.frame();
    let opened = began.elapsed();
    frame.advance().expect("advance");
    let advanced = began.elapsed();
    let mut highlighter = Highlighter::eager();
    let mut app = App::new();
    app.draw_pictures(true);
    let history = History::new();
    let mut pictures = Pictures::new(
        Inks {
            canvas: (0x0d, 0x11, 0x17),
            changed: (0xf8, 0x51, 0x49),
        },
        ratatui_image::picker::Picker::halfblocks(),
        Box::new(|| {}),
    );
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
    let made = began.elapsed();
    let body = body_layout(pane, &chrome, frame.files().len(), frame.files().len());
    let mut buf = Buffer::empty(pane);
    let mut view = app
        .view(&mut frame, &mut highlighter, &history, body)
        .expect("view");
    let viewed = began.elapsed();
    pictures.attach(&mut view.rows, &view.near, &frame);
    let attached = began.elapsed();
    render(
        &mut buf,
        pane,
        &view,
        &Theme::dark(),
        Glyphs::default(),
        &chrome,
    );
    let first = began.elapsed();
    eprintln!(
        "note: first paint with {path}: opened {opened:?}, advanced {advanced:?}, pictures made {made:?}, viewed {viewed:?}, attached {attached:?}, painted {first:?}"
    );

    assert_eq!(
        pictures::decodes_off_worker(),
        0,
        "the first frame decoded a picture"
    );
    assert!(
        view.rows
            .iter()
            .any(|row| matches!(row, Row::Sized { ready: None, .. })),
        "the first frame did not draw the size line on its own"
    );
    assert!(
        view.rows
            .iter()
            .any(|row| matches!(row, Row::Picture { ready: None, .. })),
        "the first frame held no rows for the pictures"
    );
    // Its worker finishes here, not beside the next run.
    pictures.attach(&mut [], &[], &frame);
    assert!(
        pictures.settle(support::ceiling(Duration::from_secs(60))),
        "a cold start's worker did not finish"
    );
    first
}

/// Changed files in the largest [`many_files`] fixtures.
const MANY: usize = 10_000;

/// Lines in each of its files, and how many of them each edit rewrites. Edited
/// in place, [`MANY`] files are 100,000 changed lines, I4's size.
const MANY_LINES: usize = 100;
const EDITED: usize = 5;

/// Cold starts of each case.
const ROUNDS: usize = 5;

/// `files` files, each with a staged edit and then an unstaged change. The
/// first `moved` change folder, every second one with an edit as well, and the
/// rest are edited in place.
fn many_files(name: &str, files: usize, moved: usize) -> Scratch {
    let scratch = Scratch::new(name);
    // Packed below, as a large repository is, and never in the background.
    scratch.git(&["config", "maintenance.auto", "false"]);
    let path = |folder: &str, at: usize| format!("{folder}/d{}/mod_{at}.rs", at % 100);
    let content = |at: usize, version: &str| {
        let edited: String = (0..EDITED)
            .map(|line| format!("fn {version}_{at}_{line}() {{}}\n"))
            .collect();
        edited + &support::generated(MANY_LINES - EDITED, &format!("mod_{at}"))
    };
    for at in 0..files {
        scratch.write(&path("src", at), content(at, "committed"));
    }
    scratch.commit_all("baseline");
    for at in 0..files {
        scratch.write(&path("src", at), content(at, "staged"));
    }
    scratch.git(&["add", "-A"]);
    scratch.git(&["repack", "-a", "-d", "-q"]);
    for at in 0..files {
        let folder = if at < moved {
            scratch.remove(&path("src", at));
            "lib"
        } else {
            "src"
        };
        let version = if at < moved && at % 2 == 0 {
            "staged"
        } else {
            "unstaged"
        };
        scratch.write(&path(folder, at), content(at, version));
    }
    scratch.wait_settled();
    scratch
}

/// What one start over [`many_files`] cost, each clock from the start.
struct ManyStart {
    walked: Duration,
    painted: Duration,
    /// The paint with the total and the scrollbar.
    counted: Duration,
    /// That paint on its own.
    landing: Duration,
    /// The frame after it with nothing changed, on its own.
    next: Duration,
    rows: usize,
    renamed: usize,
    lines: u32,
}

fn chrome_of(app: &App) -> vigia::Chrome {
    app.chrome(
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

/// One cold start over `scratch`, staged as [`cold_start`] stages it.
fn many_start(scratch: &Scratch, renames: bool, staged: bool) -> ManyStart {
    let began = Instant::now();
    let worktree = Worktree::discover(scratch.root()).expect("discover");
    let mut frame = worktree.frame();
    vigia::arm_frame(&mut frame, &vigia::Config::default());
    frame.track_renames(renames);
    frame.show_staged(staged);
    frame.advance().expect("advance");
    let walked = began.elapsed();
    let (tx, wakes) = std::sync::mpsc::channel();
    frame.hand_to(vigia::rediff_in(scratch.root().to_path_buf(), move || {
        let _ = tx.send(());
    }));

    let mut highlighter = Highlighter::eager();
    let mut app = App::new();
    let history = History::new();
    let chrome = chrome_of(&app);
    let theme = Theme::default();
    let mut buf = Buffer::empty(area());
    let mut paint = |frame: &mut Frame| {
        let files = frame.files().len();
        let body = body_layout(area(), &chrome, files, files);
        let view = app
            .view(frame, &mut highlighter, &history, body)
            .expect("view");
        assert_eq!(view.rows.len(), body.diff, "the paint is not full");
        render(&mut buf, area(), &view, &theme, Glyphs::default(), &chrome);
        view.churn
    };
    let mut total = paint(&mut frame);
    let painted = began.elapsed();
    let mut landing = painted;
    while total.is_none() {
        wakes
            .recv_timeout(Duration::from_secs(60))
            .expect("the count never landed");
        let paints = Instant::now();
        total = paint(&mut frame);
        landing = paints.elapsed();
    }
    let counted = began.elapsed();
    let churn = total.expect("a total");
    let rows = frame.files().len();
    let renamed = frame
        .files()
        .iter()
        .filter(|change| matches!(change.kind, ChangeKind::Renamed { .. }))
        .count();
    // Takes the grammar's compile, which is not this measurement's.
    paint(&mut frame);

    let began = Instant::now();
    frame.advance().expect("advance");
    paint(&mut frame);
    let next = began.elapsed();

    ManyStart {
        walked,
        painted,
        counted,
        landing,
        next,
        rows,
        renamed,
        lines: churn.added + churn.removed,
    }
}

/// I7 at I4's size, 100,000 changed lines in ten thousand files: the diff is drawn
/// before they are counted, and the total comes on a later frame.
#[test]
fn many_files_budget() {
    if !absolute_gates_apply("cargo test --release -p vigia --test first_paint") {
        return;
    }
    let _timed = exclusively_timed();
    let scratch = many_files("first-paint-gate", MANY, 0);
    let mut runs: Vec<ManyStart> = (0..ROUNDS)
        .map(|_| many_start(&scratch, true, false))
        .collect();
    runs.sort_by_key(|run| run.painted);
    let median = &runs[ROUNDS / 2];
    eprintln!(
        "note: {MANY} files: first paint {:?} in the median (walk {:?}), the total after {:?}, on a paint of {:?}",
        median.painted, median.walked, median.counted, median.landing
    );
    assert!(
        median.landing != median.painted,
        "the first paint counted all"
    );
    assert_eq!(median.lines as usize, MANY * EDITED * 2);
    assert!(
        median.painted <= budget(I7_STARTUP),
        "I7: {MANY} changed files: the first paint took {:?}, over {:?}, of which the walk is {:?}",
        median.painted,
        budget(I7_STARTUP),
        median.walked
    );
}

/// How many changed files a first paint still counts itself, so the pane opens
/// with its total: the gate holds a hundred, and the rest is for the record.
#[test]
fn whole_opening() {
    if !absolute_gates_apply("cargo test --release -p vigia --test first_paint") {
        return;
    }
    let _timed = exclusively_timed();
    for files in [100, 150, 200, 250, 300, 400] {
        let scratch = many_files("first-paint-whole", files, 0);
        let whole = (0..ROUNDS)
            .map(|_| many_start(&scratch, true, false))
            .filter(|run| run.landing == run.painted)
            .count();
        eprintln!("note: {files} files: {whole} of {ROUNDS} opened with the total");
        assert!(
            files > 100 || whole > ROUNDS / 2,
            "a hundred files were put off"
        );
    }
}

/// First paint at ten thousand changed files, with rename tracking and the
/// staged run each on and off. `SPEC.md` §10 holds the numbers.
///
/// The walk also asks each edited file's attributes where git-lfs is configured, so
/// run it with `GIT_CONFIG_GLOBAL` naming an empty file, then one that sets
/// `filter.lfs.clean`.
#[test]
#[ignore = "a measurement for the record, not a gate"]
fn ten_thousand_files() {
    let _timed = exclusively_timed();
    for (files, moved) in [(MANY / 10, 0), (MANY, 0), (MANY, MANY / 10), (MANY, MANY)] {
        let scratch = many_files("first-paint-many", files, moved);
        let mut cases = [(true, false), (false, false), (true, true), (false, true)]
            .map(|(renames, staged)| (renames, staged, Vec::new()));
        // Interleaved, so a machine that slows down slows every case.
        for _ in 0..ROUNDS {
            for (renames, staged, runs) in &mut cases {
                runs.push(many_start(&scratch, *renames, *staged));
            }
        }
        for (renames, staged, mut runs) in cases {
            let mut median = |clock: fn(&ManyStart) -> Duration| {
                runs.sort_by_key(clock);
                clock(&runs[ROUNDS / 2])
            };
            let (walked, counted) = (median(|run| run.walked), median(|run| run.counted));
            let landing = median(|run| run.landing);
            let (next, painted) = (median(|run| run.next), median(|run| run.painted));
            let run = &runs[0];
            let slowest = runs[ROUNDS - 1].painted;
            // A move is one row when it is paired and two when it is not.
            let staged_rows = if staged { files } else { 0 };
            assert_eq!(run.rows, files + moved - run.renamed + staged_rows);
            if renames {
                assert!(run.renamed >= moved / 2, "the exact moves were not paired");
            } else {
                assert_eq!(run.renamed, 0, "a move was paired with tracking off");
            }
            if moved == 0 && !staged {
                assert_eq!(run.lines as usize, files * EDITED * 2);
            }
            eprintln!(
                "note: {files} files, {moved} moved, renames {renames}, staged {staged}: {} rows, {} renamed, {} lines, medians: walked {walked:?}, painted {painted:?} ({:?} to {slowest:?}), counted {counted:?} (that paint {landing:?}), next {next:?}",
                run.rows, run.renamed, run.lines, run.painted,
            );
        }
    }
}

/// What an open pane pays when [`MANY`] files it has counted are written
/// again, and when as many it never counted land. `SPEC.md` §10 holds the numbers.
#[test]
#[ignore = "a measurement for the record, not a gate"]
fn ten_thousand_landing() {
    let _timed = exclusively_timed();
    for case in ["counted", "new", "untracked"] {
        let run = landing(case, MANY);
        let worst = run.paints.max().expect("a paint");
        eprintln!(
            "note: {MANY} {case} files written: walk {:?}, first paint {:?}, worst paint {worst:?}, {} paints, right total after {:?}",
            run.walked,
            run.first,
            run.paints.len(),
            run.whole
        );
    }
}

/// I9 while files the pane has counted are all written again, for the paints
/// that ask for them and those that take them.
#[test]
fn rewritten_files_budget() {
    if !absolute_gates_apply("cargo test --release -p vigia --test first_paint") {
        return;
    }
    let _timed = exclusively_timed();
    for files in [MANY / 4, MANY] {
        let run = landing("counted", files);
        holds_p99_rounds(
            &format!("I9: a paint while {files} rewritten files are read again"),
            budget(I9_FRAME),
            &run.paints,
            || format!("({} paints)", run.paints.len()),
            || {
                let again = landing("counted", files);
                (again.paints, Some(again.cpu))
            },
        );
    }
}

/// The paints from a write of many files until the total is right.
struct Landing {
    walked: Duration,
    first: Duration,
    paints: Samples,
    cpu: Samples,
    whole: Duration,
}

/// `files` files written under an open pane: `counted` ones it has counted
/// before, `new` ones it has not, or `untracked` ones git has not seen.
fn landing(case: &str, files: usize) -> Landing {
    let scratch = Scratch::new("first-paint-landing");
    let write = |files: usize, lines: usize| {
        for at in 0..files {
            let body = support::generated(lines, &format!("mod_{at}"));
            scratch.write(&format!("src/d{}/mod_{at}.rs", at % 100), body);
        }
    };
    let counted = if case == "counted" { files } else { 1 };
    write(if case == "untracked" { 1 } else { files }, 50);
    scratch.commit_all("baseline");
    write(counted, 55);
    scratch.wait_settled();
    let worktree = Worktree::discover(scratch.root()).expect("discover");
    let mut frame = worktree.frame();
    vigia::arm_frame(&mut frame, &vigia::Config::default());
    let (tx, wakes) = std::sync::mpsc::channel();
    frame.hand_to(vigia::rediff_in(scratch.root().to_path_buf(), move || {
        let _ = tx.send(());
    }));
    let mut highlighter = Highlighter::eager();
    let mut app = App::new();
    let history = History::new();
    let mut paint = |frame: &mut Frame| {
        let (churn, wall, cpu) = support::timed_cpu(|| {
            let files = frame.files().len();
            let body = body_layout(area(), &chrome_of(&app), files, files);
            app.view(frame, &mut highlighter, &history, body)
                .expect("view")
                .churn
        });
        (churn.map(|churn| churn.added as usize), wall, cpu)
    };
    // Until the total is `added`, whichever clock or answer brings the next paint.
    let mut steady = |frame: &mut Frame, added: usize| {
        let began = Instant::now();
        frame.advance().expect("advance");
        let walked = began.elapsed();
        let (mut paints, mut cpu) = (Samples::new(4096), Samples::new(4096));
        let (mut total, first, spent) = paint(frame);
        paints.push(first);
        cpu.push(spent);
        while total != Some(added) {
            let pause = frame.settles_in(std::time::SystemTime::now());
            let pause = pause.unwrap_or(Duration::from_secs(60));
            if wakes.recv_timeout(pause).is_err() {
                frame.advance().expect("advance");
            }
            let (now, wall, spent) = paint(frame);
            paints.push(wall);
            cpu.push(spent);
            total = now;
            assert!(began.elapsed() < Duration::from_secs(120), "never steady");
        }
        Landing {
            walked,
            first,
            paints,
            cpu,
            whole: began.elapsed(),
        }
    };
    steady(&mut frame, counted * 5);
    write(files, 60);
    let known = if case == "untracked" { 50 } else { files * 50 };
    steady(&mut frame, files * 60 - known)
}

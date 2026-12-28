//! I9, held against the shell rather than against the core.

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use std::cell::RefCell;
use std::path::Path;
use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui_image::picker::ProtocolType;
use vigia::{
    ARRIVING_FRAME, Action, App, BOX_ROWS, Body, Change, Glyphs, Input, Key, LEAVING, NoteEffects,
    PaintStats, Pointing, Row, Theme, View, WHEEL_ROWS, body_layout, box_cells, box_entrance,
    note_cells, opening, regions, render,
};
use vigia_core::{
    CHECKPOINT_STRIDE, Class, Frame, HISTORY_PATHS, HISTORY_SAMPLE, Highlighter, History, LineKind,
    Named, Note, Others, Samples, Side, Standing, Status,
};

use support::{
    PROSE_EXT, PROSE_SPANS, Scratch, WIDE_EXT, WIDE_UNPARSED_EXT, absolute_gates_apply, budget,
    delta, exclusively_timed, generated, highlight_delta, holds_p99, holds_p99_rounds,
    prose_generated, settle, settle_spans, swapped_lines, time, time_cpu, timed_cpu,
};

/// I9: steady-state frame time.
const I9_FRAME: Duration = Duration::from_millis(16);

/// The fixture the core's own I9 gate uses, so the two numbers are comparable.
const FILES: usize = 100;
const LINES: usize = 500;

/// The file rewritten before every frame, which is the one the view is sitting
/// on.
const EDITED_PATH: &str = "src/mod_0.rs";

/// Timed frames between bulk rewrites in the gate at the bottom of this file.
const REWRITE_EVERY: usize = 50;

/// How long the bulk rewrite may go unrefreshed before the files it wrote start
/// settling underneath the window that is supposed to be measuring them.
const REWRITE_WITHIN: Duration = Duration::from_millis(1_000);

/// Frames discarded before sampling, and frames sampled.
const WARMUP_FRAMES: usize = 50;
const SAMPLED_FRAMES: usize = 250;

/// Sample the history the way `vigia::run` does, `stat` included.
fn sample(history: &mut History, root: &Path, path: &str) {
    sample_all(history, root, &[path.to_owned()]);
}

/// [`sample`] over a whole burst, which is what a bulk rewrite delivers.
fn sample_all(history: &mut History, root: &Path, paths: &[String]) {
    // `vigia::weigh`, which is the one `run` calls.
    history.record_sized(vigia::sized(root, paths), Instant::now());
}

/// Rounds the burst gate times before taking a median.
const SAMPLED_BURSTS: usize = 30;

/// The widest burst a wake can carry, as paths.
fn bulk_burst() -> Vec<String> {
    (0..HISTORY_PATHS)
        .map(|f| format!("src/mod_{f}.rs"))
        .collect()
}

/// An ordinary terminal.
fn area() -> Rect {
    Rect::new(0, 0, 80, 24)
}

fn layout(app: &App, files: usize) -> Body {
    layout_of(app, area(), files)
}

/// The same, on a pane that is not the ordinary terminal.
fn layout_of(app: &App, pane: Rect, files: usize) -> Body {
    body_layout(
        pane,
        &app.chrome(
            "fixture",
            None,
            vigia::Stood {
                standing: &Standing::Current,
                now: 0,
            },
            Pointing::default(),
            Default::default(),
            "",
        ),
        files,
        files,
    )
}

fn body(app: &App, files: usize) -> usize {
    layout(app, files).diff
}

/// Note rows on the screen carrying a class the grammar gave them. A run the
/// grammar never coloured is still a run, so this asks for a class it had to
/// produce: a pane of blocks drawn plain would satisfy a gate named for what
/// quoting costs.
fn coloured_note_rows(view: &View) -> usize {
    view.rows
        .iter()
        .filter(|row| {
            matches!(row, Row::Note { runs, .. }
                if runs
                    .iter()
                    .any(|run| !matches!(run.class, None | Some(Class::Plain))))
        })
        .count()
}

/// One frame of the shell, timed whole: diff, collect, paint.
fn shell_frame(
    frame: &mut Frame,
    app: &mut App,
    highlighter: &mut Highlighter,
    history: &History,
    buf: &mut Buffer,
    theme: &Theme,
    screen: Body,
) {
    let began = Instant::now();
    frame.advance().expect("advance");
    frame_body(frame, app, highlighter, history, buf, theme, screen);
    // Recorded from an inner clock rather than handed the caller's, because every
    // caller times this differently: some wrap it in `time`, some in `timed`, and the
    // scroll gates wrap a whole motion.
    app.record_frame(began.elapsed());
}

/// Everything a frame does except walk status, which is the half an ageing wake
/// pays and a tick pays on top of.
fn frame_body(
    frame: &mut Frame,
    app: &mut App,
    highlighter: &mut Highlighter,
    history: &History,
    buf: &mut Buffer,
    theme: &Theme,
    screen: Body,
) -> View {
    app.sample_memory();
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
    let view = app.view(frame, highlighter, history, screen).expect("view");
    // The pane comes from the buffer being painted rather than from [`area`].
    let pane = buf.area;
    render(buf, pane, &view, theme, Glyphs::default(), &chrome);
    view
}

/// The screen has to have been full, or a frame that drew two rows is a cheap
/// frame for a reason that is not the code.
fn drew_a_full_screen(
    app: &mut App,
    frame: &mut Frame,
    highlighter: &mut Highlighter,
    history: &History,
    screen: Body,
    height: usize,
) -> View {
    let view = app.view(frame, highlighter, history, screen).expect("view");
    assert_eq!(
        view.rows.len(),
        height,
        "the body drew {} of {height} rows, so the frames above were not full \
         screens",
        view.rows.len()
    );
    view
}

/// The edits have to still be landing.
fn the_edits_still_land(frame: &mut Frame, path: &str, marker: &str) {
    let at = frame
        .files()
        .iter()
        .position(|change| change.path == path)
        .expect("the edited file is still a change");
    let (_, diff) = frame.diff(at).expect("diff");
    assert!(
        diff.hunks.iter().any(|hunk| hunk
            .lines
            .iter()
            .any(|line| line.kind == LineKind::Added && line.text == marker)),
        "the diff for {path} does not contain {marker:?}, so the edits stopped \
         reaching it"
    );
}

#[test]
fn a_real_frame_with_highlighting_holds_the_frame_budget() {
    frame_budget_at_depth("shell-i9", 0);
}

/// The pane the rail is measured on.
const RAIL_PANE: Rect = Rect {
    x: 0,
    y: 0,
    width: 200,
    height: 40,
};

/// I9 beside a rail, where the pinned list draws several times the rows it does
/// on the pane every other gate here measures.
#[test]
fn a_frame_beside_a_rail_holds_the_frame_budget() {
    // The rail is asked for since §11.2 B14, and asked for the same way here as in the
    // timed loop below.
    let scratch = Scratch::large_diff("i9-rail-shape", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    let mut app = App::new();
    let stacked = layout(&app, FILES).list;
    app.apply(
        Action::ToggleRail,
        &mut frame,
        layout_of(&app, RAIL_PANE, FILES).diff,
    )
    .expect("ask for the rail");
    let rail = layout_of(&app, RAIL_PANE, FILES);
    assert!(
        rail.rail,
        "the {}x{} pane this gate is named for does not draw a rail",
        RAIL_PANE.width, RAIL_PANE.height
    );
    assert!(
        rail.list > stacked * 3,
        "the rail draws {} pinned rows against the stacked layout's {stacked}, \
         which is not the deeper region this gate exists to time",
        rail.list
    );
    frame_budget_on("shell-i9-rail", 0, RAIL_PANE, Overlay::Bare, true, false);
}

#[test]
fn the_timed_frame_draws_the_readouts_it_is_timing() {
    // A gate over the gates, and this repo has paid twice for not having one.
    let scratch = Scratch::large_diff("readouts-in-the-gate", 4, 20);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();
    let screen = layout(&app, 4);
    let theme = Theme::default();
    let mut buf = Buffer::empty(area());

    for _ in 0..2 {
        shell_frame(
            &mut frame,
            &mut app,
            &mut highlighter,
            &history,
            &mut buf,
            &theme,
            screen,
        );
    }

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
    assert!(
        chrome.frame.is_some(),
        "the timed frame never recorded what it cost, so every wall-clock gate \
         in this file is measuring a screen without the frame readout on it"
    );
    // Every tier-1 target has a cheap read, so this asserts unconditionally rather than
    // behind a `cfg`.
    assert!(
        chrome.memory.is_some(),
        "the timed frame read no memory, so the syscall the status bar performs \
         every frame is outside every budget in this file"
    );
}

/// Sizing a whole burst does not measurably change the frame it sits in.
#[test]
fn sizing_a_whole_burst_does_not_change_the_frame_it_sits_in() {
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();

    let scratch = Scratch::large_diff("burst-frame", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let mut history = History::new();
    let screen = layout(&app, FILES);
    let theme = Theme::default();
    let mut buf = Buffer::empty(area());
    let paths = bulk_burst();

    // Interleaved, because a sequential pair under varying load is not a
    // controlled experiment. This repo nearly filed a phantom regression that
    // way: a 125ms tail landed on the arm the branch did not touch.
    let (mut sized, mut bare) = (Samples::new(SAMPLED_BURSTS), Samples::new(SAMPLED_BURSTS));
    for round in 1..=SAMPLED_BURSTS {
        for weighed in [true, false] {
            scratch.rewrite_all(FILES, LINES, round);
            let (wall, _) = time_cpu(|| {
                if weighed {
                    history.record_sized(vigia::sized(scratch.root(), &paths), Instant::now());
                } else {
                    history.record(paths.iter().map(String::as_str), Instant::now());
                }
                shell_frame(
                    &mut frame,
                    &mut app,
                    &mut highlighter,
                    &history,
                    &mut buf,
                    &theme,
                    screen,
                );
            });
            // Warm rounds only, for the reason every gate in this file warms:
            // the first frames fault in whatever the platform caches.
            if round > SAMPLED_BURSTS / 4 {
                if weighed {
                    sized.push(wall)
                } else {
                    bare.push(wall)
                }
            }
        }
    }

    let weighed = sized.percentile(0.5).expect("a sampled round");
    let plain = bare.percentile(0.5).expect("a sampled round");
    // Non-vacuity: both arms have to have done the work, or this compares two numbers
    // neither of which is a frame.
    let recorded = history.stats().recorded;
    assert!(
        recorded >= (HISTORY_PATHS * SAMPLED_BURSTS) as u64,
        "the store recorded {recorded} paths across {SAMPLED_BURSTS} rounds of          both arms, so at least one arm sized a burst the history never took"
    );
    assert!(
        plain > Duration::ZERO,
        "the unsized arm took no time, so this compared nothing"
    );
    // The delta against a fraction of the frame, not a ratio against the whole one.
    let delta = weighed.saturating_sub(plain);
    // An eighth was calibrated on one machine and the cost is host-dependent.
    let allowed = budget(I9_FRAME / 2);
    // No absolute claim here, and the attempt to add one is worth recording.
    assert!(
        delta <= allowed,
        "sizing a {HISTORY_PATHS}-path burst added {delta:?} to the frame          ({plain:?} to {weighed:?}) against {allowed:?}, which is a `stat` that          has become a read or a walk rather than a syscall on metadata the status          walk has already warmed"
    );
}

#[test]
fn the_memory_read_costs_a_fraction_of_the_frame_it_sits_in() {
    // The one *variable* cost the readouts add, and the reason the whole design turns
    // on it: spec §5.1 ships this cell precisely because the read is a syscall on
    // all three tier-1 targets rather than the process spawn `soak.rs` uses, which is
    // 42.8ms median on Windows against this 16ms budget.
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();

    const RUNS: u32 = 1000;
    let budget = I9_FRAME / 100;

    // Warmed, because the first read faults in whatever the platform needs.
    // Spec §7's rule about steady state applies to a syscall as much as to
    // a frame.
    for _ in 0..100 {
        vigia::memory::resident();
    }

    let taken = time(|| {
        for _ in 0..RUNS {
            std::hint::black_box(vigia::memory::resident());
        }
    });
    let each = taken / RUNS;

    // Non-vacuity, and it is the assertion that matters most on a platform
    // nobody checked: a `resident()` that returned `None` immediately would post
    // a superb number here and draw nothing at all.
    assert!(
        vigia::memory::resident().is_some(),
        "this platform reads no memory, so the timing below measured an early \
         return rather than a syscall"
    );
    assert!(
        each < budget,
        "one memory read costs {each:?}, over the {budget:?} this gate allows \
         against I9's {I9_FRAME:?}. A read at that cost is a subprocess or a \
         walk rather than a syscall, and spec §5.1 ships the readout on the \
         strength of it being a syscall"
    );
    eprintln!("note: one memory read is {each:?} against a {I9_FRAME:?} frame");
}

#[test]
fn a_frame_holds_the_budget_however_deep_the_reader_has_scrolled() {
    // The case the gate above is structurally blind to, and it is not exotic:
    // `App::new()` starts at row zero, so measuring only there measures the
    // cheapest position of the shape being tested.
    frame_budget_at_depth("shell-i9-deep", 500);
}

/// Sample the frame budget with the viewport `depth` rows into the diff.
fn frame_budget_at_depth(name: &str, depth: usize) {
    frame_budget_on(name, depth, area(), Overlay::Bare, false, false);
}

/// The same, on a named pane.
/// Which overlay a timed frame carries, and what its box has to be drawn with.
///
/// One parameter rather than two flags, because the pane never draws both:
/// Spec §11.2 B22 rules one overlay at a time, and a pair of bools could
/// ask for a frame that cannot exist.
enum Overlay<'a> {
    /// Nothing over the pane.
    Bare,
    /// The gestures sheet, at the rung whose name is here.
    Sheet(&'a str),
    /// The config menu.
    Menu,
    /// The position list, spec §11.1, over a history the box cannot all draw.
    Positions,
}

fn frame_budget_on(
    name: &str,
    depth: usize,
    pane: Rect,
    overlay: Overlay<'_>,
    rail: bool,
    single: bool,
) {
    let scratch = Scratch::large_diff(name, FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    assert_eq!(frame.files().len(), FILES, "fixture is not {FILES} files");

    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let mut history = History::new();

    // Asked for before the layout is taken, because it changes the layout.
    if rail {
        let stacked = layout_of(&app, pane, FILES).diff;
        app.apply(vigia::Action::ToggleRail, &mut frame, stacked)
            .expect("toggle the rail");
    }

    // The pin, asked for the same way, and it moves no rows: spec §11.2
    // B16 narrows what the walk may *reach* rather than how tall the body is, so
    // unlike the rail above it needs no re-layout and the height taken below is
    // the same one either way.
    if single {
        app.apply(vigia::Action::ToggleSingle, &mut frame, 0)
            .expect("pin the diff");
    }

    let screen = layout_of(&app, pane, FILES);
    let height = screen.diff;

    // One match, read twice: the action that raises the overlay, and the words its
    // box has to be drawn with once the frames are timed.
    let asked: Option<(vigia::Action, &str, Option<&str>)> = match overlay {
        Overlay::Bare => None,
        Overlay::Sheet(rung) => Some((
            vigia::Action::ToggleSheet,
            vigia::SHEET_SPLICE.trim(),
            Some(rung),
        )),
        Overlay::Menu => Some((vigia::Action::ToggleMenu, vigia::MENU_SPLICE.trim(), None)),
        // The caret opens on now, whose show line names it.
        Overlay::Positions => Some((vigia::Action::TogglePositions, "current", None)),
    };
    // Retained state, so one toggle covers every frame the loop below times.
    if let Some((action, _, _)) = asked {
        app.apply(action, &mut frame, height)
            .expect("raise the overlay");
    }
    // The rows the list draws are the shell's to walk, so this gate hands the app what
    // a walk produced: every frame below then paints a full box, which is the cost the
    // frame path pays and the one I9 bounds.
    if matches!(overlay, Overlay::Positions) {
        let walk = worktree
            .commits_from(None, POSITIONS_PAGE)
            .expect("a page of history");
        let point = walk.commits.last().expect("a commit").id;
        app.set_places(vigia::Places {
            commits: walk.commits,
            more: walk.more,
            current: Some(vigia::Facts {
                files: FILES,
                added: 900,
                removed: 100,
            }),
            point: Some((
                vigia_core::Standing::Since {
                    at: point,
                    named: "main".to_owned(),
                },
                Some(vigia::Facts {
                    files: FILES,
                    added: 900,
                    removed: 100,
                }),
            )),
            ..Default::default()
        });
    }

    if depth > 0 {
        // A manual scroll, which disengages follow exactly as a reader's would
        // (spec §11.1). The view then stays where it was put while the
        // edits keep landing, which is the whole point.
        app.apply(
            vigia::Action::Scroll(isize::try_from(depth).expect("a sane depth")),
            &mut frame,
            height,
        )
        .expect("scroll");
        let view = app
            .view(&mut frame, &mut highlighter, &history, screen)
            .expect("view");
        assert_eq!(
            view.top.row, depth,
            "the scroll landed at row {} rather than {depth}, so the fixture \
             does not have one hunk deep enough to measure",
            view.top.row
        );
        assert_eq!(view.top.file, 0, "the scroll crossed into another file");
    }

    // Untimed, so a debug run catches an overlay that no longer draws its word.
    let overlay_at = asked.map(|_| {
        let mut drawn = Buffer::empty(pane);
        shell_frame(
            &mut frame,
            &mut app,
            &mut highlighter,
            &history,
            &mut drawn,
            &Theme::default(),
            screen,
        );
        let laid = vigia::regions(
            pane,
            &app.chrome(
                "fixture",
                None,
                vigia::Stood {
                    standing: &Standing::Current,
                    now: 0,
                },
                Pointing::default(),
                Default::default(),
                "",
            ),
            &app.view(&mut frame, &mut highlighter, &history, screen)
                .expect("view"),
        );
        let at = laid
            .sheet()
            .or(laid.menu())
            .or(laid.positions())
            .map(|s| Rect::new(s.left, s.top, s.width, s.height))
            .expect("this gate asked for an overlay and the pane published none");
        (drawn, at)
    });
    if let (Some((_, word, rung)), Some((drawn, at))) = (asked, &overlay_at) {
        overlay_drawn(drawn, *at, word, rung);
    }

    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }

    let _timed = exclusively_timed();

    // "Under continuous edits", taken literally and the same way the core's gate takes
    // it: one line is rewritten before every frame, so each frame revalidates
    // ninety-nine files, recomputes the one that moved, and re-highlights the one hunk
    // on screen.
    let mut edits = 0usize;
    // A cell rather than a `String`, because the sampler now outlives the reader.
    let marker = RefCell::new(String::new());
    let theme = Theme::default();
    let mut buf = Buffer::empty(pane);
    let mut next_frame =
        |frame: &mut Frame, app: &mut App, highlighter: &mut Highlighter, history: &mut History| {
            *marker.borrow_mut() = format!("fn edited_{edits}() {{ let value = {edits}; }}");
            scratch.edit_line(EDITED_PATH, 0, &marker.borrow());
            edits += 1;
            time_cpu(|| {
                // Inside the timed region on purpose.
                sample(history, scratch.root(), EDITED_PATH);
                shell_frame(frame, app, highlighter, history, &mut buf, &theme, screen);
            })
        };

    for _ in 0..WARMUP_FRAMES {
        next_frame(&mut frame, &mut app, &mut highlighter, &mut history);
    }

    let before = highlighter.stats();
    let mut frames = Samples::new(SAMPLED_FRAMES);
    for _ in 0..SAMPLED_FRAMES {
        frames.push(next_frame(&mut frame, &mut app, &mut highlighter, &mut history).0);
    }
    let cost = highlight_delta(before, highlighter.stats());

    // Non-vacuity, in the three directions this gate can be hollow.
    assert!(
        cost.lines > 0,
        "no lines were highlighted across {SAMPLED_FRAMES} frames, so this gate \
         is measuring the core's frame path and nothing else"
    );

    // The screen has to have been full, or a frame that drew two rows would be
    // a cheap frame for a reason that is not the code.
    drew_a_full_screen(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        screen,
        height,
    );

    // And the edits have to be still landing.
    the_edits_still_land(&mut frame, EDITED_PATH, &marker.borrow());

    // The highlighter has to be re-parsing every frame, which is what says the edits
    // reach *it* and not merely the diff.
    assert_eq!(
        cost.parsed, SAMPLED_FRAMES as u64,
        "{} hunks were re-parsed across {SAMPLED_FRAMES} frames, so the visible \
         hunk is not changing under the highlighter and this is not the steady \
         state I9 describes",
        cost.parsed
    );

    // And the cost has to follow the screen rather than the hunk, at any depth.
    let per_frame = cost.lines / SAMPLED_FRAMES as u64;
    let bound = (height + CHECKPOINT_STRIDE) as u64;
    assert!(
        per_frame <= bound,
        "{per_frame} lines were highlighted per frame for a {height}-row body at \
         depth {depth}, over the {bound} a rewind to the last checkpoint can \
         cost, so a frame is parsing more of the hunk than it draws"
    );

    holds_p99(
        &format!(
            "I9: a real frame with highlighting over {FILES} files on a {}x{} pane \
             drawing {} pinned rows",
            pane.width, pane.height, screen.list
        ),
        budget(I9_FRAME),
        &frames,
        || {
            format!(
                "({} hunks parsed, {} reused, {} lines, {} bytes)",
                cost.parsed, cost.reused, cost.lines, cost.bytes
            )
        },
        || next_frame(&mut frame, &mut app, &mut highlighter, &mut history),
    );

    // The timed frames drew the overlay too.
    if let (Some((_, word, rung)), Some((_, at))) = (asked, overlay_at) {
        overlay_drawn(&buf, at, word, rung);
    }
}

/// Asserts `buf` spells `word` inside the overlay's rect `at`, and `rung` when
/// one was asked for.
fn overlay_drawn(buf: &Buffer, at: Rect, word: &str, rung: Option<&str>) {
    let drawn = (at.top()..at.bottom())
        .map(|y| {
            (at.left()..at.right())
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        drawn.contains(word),
        "this gate asked for {word:?} and the overlay does not draw it"
    );
    if let Some(rung) = rung {
        assert!(
            drawn.contains(rung),
            "the overlay is a sheet but not the {rung:?} rung this gate is named for"
        );
    }
}

#[test]
fn many_files_tick_budget() {
    let scratch = Scratch::large_diff("shell-i9-many", MANY_FILES, 2);
    idle_tick_holds(&scratch, "edited", 0);
}

#[test]
fn new_files_tick_budget() {
    let scratch = Scratch::new("shell-i9-new");
    scratch.write("base.txt", "base\n");
    scratch.commit_all("base");
    for file in 0..MANY_FILES {
        scratch.write(&format!("src/mod_{file}.rs"), "one\ntwo\n");
    }
    idle_tick_holds(&scratch, "new", MANY_FILES as u64);
}

const MANY_FILES: usize = 2_000;

/// Hold an idle tick over `scratch`'s [`MANY_FILES`] changed files to I9, with
/// `unix_probes` files asked of the disk where Windows asks sixteen.
fn idle_tick_holds(scratch: &Scratch, what: &str, unix_probes: u64) {
    const TICKS: usize = 100;
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.watcher_named(Named::default());
    let primed = settle_spans(&mut frame);
    assert_eq!(
        primed, MANY_FILES as u64,
        "the fixture was not all measured"
    );

    let tick = |frame: &mut Frame| {
        frame.watcher_named(Named::default());
        time_cpu(|| {
            frame.advance().expect("advance");
            frame.height(|_, _| 1).expect("height");
        })
    };
    tick(&mut frame);
    let before = frame.stats();
    tick(&mut frame);
    // Windows looks at sixteen in turn.
    assert_eq!(
        delta(before, frame.stats()).probes,
        if cfg!(windows) { 16 } else { unix_probes },
        "unchanged files were asked of the disk again"
    );

    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();
    let mut ticks = Samples::new(TICKS);
    for _ in 0..TICKS {
        ticks.push(tick(&mut frame).0);
    }
    holds_p99(
        &format!("I9: a tick over {MANY_FILES} {what} files, none of them moved"),
        budget(I9_FRAME),
        &ticks,
        String::new,
        || tick(&mut frame),
    );
}

#[test]
fn ticking_over_an_undrawn_worktree_holds_the_frame_budget() {
    // The gate whose absence was the finding.
    let scratch = Scratch::large_diff("shell-i9-undrawn", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();

    // Waits out the margin exactly as `settle` does, and diffs nothing.
    let primed = settle_spans(&mut frame);
    assert_eq!(frame.files().len(), FILES, "fixture is not {FILES} files");
    assert_eq!(
        primed, FILES as u64,
        "priming measured {primed} of {FILES} files, so this fixture is already \
         materialised and the walk it is meant to time has been deleted"
    );

    let mut app = App::past_first_paint();
    let mut highlighter = Highlighter::eager();
    let mut history = History::new();
    let height = body(&app, FILES);
    let screen = layout(&app, FILES);

    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }

    let _timed = exclusively_timed();

    let mut edits = 0usize;
    // A cell rather than a `String`, because the sampler now outlives the reader.
    let marker = RefCell::new(String::new());
    let theme = Theme::default();
    let mut buf = Buffer::empty(area());
    let mut next_frame =
        |frame: &mut Frame, app: &mut App, highlighter: &mut Highlighter, history: &mut History| {
            *marker.borrow_mut() = format!("fn edited_{edits}() {{ let value = {edits}; }}");
            scratch.edit_line(EDITED_PATH, 0, &marker.borrow());
            edits += 1;
            time_cpu(|| {
                sample(history, scratch.root(), EDITED_PATH);
                shell_frame(frame, app, highlighter, history, &mut buf, &theme, screen);
            })
        };

    for _ in 0..WARMUP_FRAMES {
        next_frame(&mut frame, &mut app, &mut highlighter, &mut history);
    }

    let before = frame.stats();
    let mut frames = Samples::new(SAMPLED_FRAMES);
    for _ in 0..SAMPLED_FRAMES {
        frames.push(next_frame(&mut frame, &mut app, &mut highlighter, &mut history).0);
    }
    let cost = delta(before, frame.stats());

    // The non-vacuity that matters here, and it is not the usual one.
    let touchable = screen.list + screen.diff;
    assert!(
        frame.tracked() <= touchable,
        "the frame holds {} diffs for a screen that can reach {touchable} files \
         at most, so the worktree has been materialised behind this gate and the \
         height walk it exists to time costs nothing",
        frame.tracked()
    );

    // The screen has to have been full, or a frame that drew two rows is cheap
    // for a reason that is not the code.
    drew_a_full_screen(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        screen,
        height,
    );

    // And the edits have to still be landing.
    the_edits_still_land(&mut frame, EDITED_PATH, &marker.borrow());

    holds_p99(
        &format!(
            "I9: a tick over {FILES} changed files of which the viewport has drawn \
             a screenful"
        ),
        budget(I9_FRAME),
        &frames,
        || {
            format!(
                "({} files measured and {} bytes read across {SAMPLED_FRAMES} ticks)",
                cost.measured, cost.bytes
            )
        },
        || next_frame(&mut frame, &mut app, &mut highlighter, &mut history),
    );
}

#[test]
fn what_a_bulk_rewrite_of_undrawn_files_costs() {
    // Everything here is asserted: the structural counts exactly, and the clock
    // against I9, since a frame inside the margin is a stat per file and no read.
    let scratch = Scratch::large_diff("shell-i9-undrawn-bulk", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let primed = settle_spans(&mut frame);
    assert_eq!(frame.files().len(), FILES, "fixture is not {FILES} files");
    assert_eq!(
        primed, FILES as u64,
        "priming measured {primed} of {FILES} files, so this fixture is already \
         materialised and the walk it is meant to time has been deleted"
    );

    let mut app = App::past_first_paint();
    let mut highlighter = Highlighter::eager();
    let mut history = History::new();
    let height = body(&app, FILES);
    let screen = layout(&app, FILES);

    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }

    let _timed = exclusively_timed();

    let theme = Theme::default();
    let mut buf = Buffer::empty(area());

    // Frames after a rewrite are untimed, and a rewrite never lands inside a timed one.
    const CYCLES: usize = 9;
    const ABSORB: usize = 10;
    const PER_CYCLE: usize = 30;

    let mut in_margin = Samples::new(CYCLES * PER_CYCLE);
    let mut settled_frames = 0usize;
    let mut deferred_in_margin = 0u64;
    let before = frame.stats();

    for round in 1..=CYCLES {
        scratch.rewrite_all(FILES, LINES, round);
        for _ in 0..ABSORB {
            sample(&mut history, scratch.root(), EDITED_PATH);
            shell_frame(
                &mut frame,
                &mut app,
                &mut highlighter,
                &history,
                &mut buf,
                &theme,
                screen,
            );
        }
        for _ in 0..PER_CYCLE {
            let was = frame.stats().deferred;
            let (cost, _) = time_cpu(|| {
                sample(&mut history, scratch.root(), EDITED_PATH);
                shell_frame(
                    &mut frame,
                    &mut app,
                    &mut highlighter,
                    &history,
                    &mut buf,
                    &theme,
                    screen,
                );
            });
            // Split on zero, not on `FILES`: a frame inside the margin keeps every
            // undrawn height waiting, and a settled one keeps none.
            match frame.stats().deferred - was {
                0 => settled_frames += 1,
                n => {
                    deferred_in_margin += n;
                    in_margin.push(cost);
                }
            }
        }
    }
    let cost = delta(before, frame.stats());
    // Every frame the loop drove, absorbing ones included, because `cost` is a
    // delta across all of them. Dividing by the timed subset alone overstated the
    // per-frame figures by the absorbers' share.
    let drove = CYCLES * (ABSORB + PER_CYCLE);

    // Undrawn, for the reason the gate above gives at more length.
    let touchable = screen.list + screen.diff;
    assert!(
        frame.tracked() <= touchable,
        "the frame holds {} diffs for a screen that can reach {touchable} \
         files at most, so this run is not the undrawn case",
        frame.tracked()
    );

    // The premise, and it is a count rather than a clock.
    let wanted = CYCLES * PER_CYCLE * 2 / 3;
    let timed = in_margin.len() + settled_frames;
    assert!(
        in_margin.len() >= wanted,
        "only {} of {timed} timed frames re-measured the changed set, under the \
         {wanted} this gate needs, and {settled_frames} had settled. The margin \
         is settling faster than a chunk runs, so shorten the chunk rather than \
         widening the budget",
        in_margin.len()
    );

    // And each of those frames re-measured nearly the whole changed set, not a handful
    // of it.
    let per_frame = deferred_in_margin / in_margin.len() as u64;
    let floor = (FILES - touchable) as u64;
    assert!(
        per_frame >= floor,
        "an in-margin frame kept {per_frame} heights waiting on average, under \
         the {floor} a screen leaves undrawn, so these frames were only \
         part-way into the margin"
    );

    // And the rewrites have to have reached the diff, which no count of measures
    // can see. The line is taken from the generator rather than written out, so
    // it cannot drift from what `rewrite_all` actually wrote.
    let written = generated(LINES, &format!("bulk{CYCLES}"));
    let landed = written
        .lines()
        .nth(LINES / 2)
        .expect("the generator produced that line");
    the_edits_still_land(&mut frame, EDITED_PATH, landed);

    drew_a_full_screen(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        screen,
        height,
    );

    let p99 = in_margin.percentile(0.99).expect("samples");

    // The whole distribution, because a single percentile cannot distinguish a
    // regression from a mis-specified measurement and this one demonstrably
    // cannot. Spec §10 carries the numbers this prints.
    eprintln!(
        "note: a bulk rewrite of {FILES} undrawn files, inside the margin: \
         p50 {:?} p99 {p99:?} max {:?} over {} in-margin frames of {timed} \
         timed ({settled_frames} settled), {} waiting, {} measured and {} stats \
         per frame across all {drove} driven",
        in_margin.percentile(0.50).expect("samples"),
        in_margin.max().expect("samples"),
        in_margin.len(),
        cost.deferred / drove as u64,
        cost.measured / drove as u64,
        cost.probes / drove as u64,
    );

    holds_p99(
        &format!(
            "I9: a frame inside the settle margin over {FILES} files the screen does \
             not draw, every height waiting"
        ),
        budget(I9_FRAME),
        &in_margin,
        || {
            format!(
                "({} waiting, {} measured, {} stats per frame)",
                cost.deferred / drove as u64,
                cost.measured / drove as u64,
                cost.probes / drove as u64
            )
        },
        || {
            scratch.rewrite_all(FILES, LINES, CYCLES + 1);
            sample(&mut history, scratch.root(), EDITED_PATH);
            time_cpu(|| {
                shell_frame(
                    &mut frame,
                    &mut app,
                    &mut highlighter,
                    &history,
                    &mut buf,
                    &theme,
                    screen,
                );
            })
        },
    );
}

#[test]
fn the_frame_budget_holds_through_a_bulk_rewrite() {
    // The third position in this gate's input space, after "at the top" and "deep in a
    // hunk".
    let scratch = Scratch::large_diff("shell-i9-bulk", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    assert_eq!(frame.files().len(), FILES, "fixture is not {FILES} files");

    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let mut history = History::new();
    let height = body(&app, FILES);
    let screen = layout(&app, FILES);

    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }

    let _timed = exclusively_timed();

    let theme = Theme::default();
    let mut buf = Buffer::empty(area());
    let mut draw =
        |frame: &mut Frame, app: &mut App, highlighter: &mut Highlighter, history: &mut History| {
            time_cpu(|| {
                sample(history, scratch.root(), EDITED_PATH);
                shell_frame(frame, app, highlighter, history, &mut buf, &theme, screen);
            })
        };

    // Warm up *before* the first rewrite, not after. Warming afterwards would
    // spend the margin this gate exists to measure and leave the samples in the
    // settled state every other gate here already covers.
    for _ in 0..WARMUP_FRAMES {
        draw(&mut frame, &mut app, &mut highlighter, &mut history);
    }

    // The event, re-established every `REWRITE_EVERY` frames, and the frame that
    // absorbs its write-back deliberately not timed.
    let before = frame.stats();
    let highlighted = highlighter.stats();
    let mut frames = Samples::new(SAMPLED_FRAMES);
    let mut rewrites = 0;
    let mut rewritten_at = Instant::now();
    for at in 0..SAMPLED_FRAMES {
        if at.is_multiple_of(REWRITE_EVERY) || rewritten_at.elapsed() >= REWRITE_WITHIN {
            rewrites += 1;
            scratch.rewrite_all(FILES, LINES, rewrites);
            rewritten_at = Instant::now();
            draw(&mut frame, &mut app, &mut highlighter, &mut history);
        }
        // The drawn file, rewritten before each frame. One file rather than a
        // hundred, the idiom the two gates above already use, and the term that
        // decides frame cost, since only drawn files are fingerprinted at all.
        scratch.edit_line(
            EDITED_PATH,
            0,
            &format!("fn bulk_edited_{at}() {{ let value = {at}; }}"),
        );
        frames.push(draw(&mut frame, &mut app, &mut highlighter, &mut history).0);
    }
    let cost = delta(before, frame.stats());
    let parsed = highlight_delta(highlighted, highlighter.stats());

    // Non-vacuity, first in the direction this whole file exists for.
    assert!(
        parsed.lines > 0 && parsed.parsed >= SAMPLED_FRAMES as u64,
        "{} hunks were re-parsed over {} lines across {SAMPLED_FRAMES} frames, so \
         the visible hunk is not changing under the highlighter and this gate is \
         timing the core's frame path with the syntax parser missing",
        parsed.parsed,
        parsed.lines
    );

    // Non-vacuity.
    assert!(
        cost.computed >= SAMPLED_FRAMES as u64,
        "{} diffs were recomputed across {SAMPLED_FRAMES} frames, so frames were \
         reusing and this gate timed settled frames",
        cost.computed
    );

    // And the premise, checked rather than assumed: a file the viewport never drew is
    // still inside its margin now, so it was for the whole window, since settledness
    // only ever increases with time.
    let undrawn = FILES - 1;
    let probed = frame.stats();
    frame.diff(undrawn).expect("diff");
    frame.diff(undrawn).expect("diff");
    let probe = delta(probed, frame.stats());
    let since = rewritten_at.elapsed();
    assert_eq!(
        probe.reused, 0,
        "a file the viewport never drew was reusable {since:?} after the last of \
         {rewrites} rewrites, across {SAMPLED_FRAMES} frames, so the bulk rewrite \
         settled part-way through and the tail of this window was not the event. \
         A gap past {REWRITE_WITHIN:?} means the runner outran the rewrite cadence \
         rather than the shell doing anything wrong"
    );

    // And the screen has to have been full, for the reason the gate above gives.
    let view = drew_a_full_screen(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        screen,
        height,
    );

    // Which also settles what the probe above assumed.
    assert!(
        view.top.file + view.read <= undrawn,
        "the viewport drew files {}..{} of {FILES}, which reaches the file the \
         settle probe treats as never drawn",
        view.top.file,
        view.top.file + view.read
    );

    // The re-measure continues the sequence rather than restarting it, which matters
    // more here than on the steady-state gates: what this one measures is a frame
    // *inside the settle margin* after a bulk rewrite, so a second pass that only
    // edited one line would measure a cheaper condition and could mask a real breach.
    let mut at = SAMPLED_FRAMES;
    holds_p99(
        &format!(
            "I9: a frame inside the settle margin after every one of {FILES} files \
             was rewritten at once"
        ),
        budget(I9_FRAME),
        &frames,
        || {
            format!(
                "({} diffs recomputed, {} reused, {} bytes)",
                cost.computed, cost.reused, cost.bytes
            )
        },
        || {
            if at.is_multiple_of(REWRITE_EVERY) || rewritten_at.elapsed() >= REWRITE_WITHIN {
                rewrites += 1;
                scratch.rewrite_all(FILES, LINES, rewrites);
                rewritten_at = Instant::now();
                draw(&mut frame, &mut app, &mut highlighter, &mut history);
            }
            scratch.edit_line(
                EDITED_PATH,
                0,
                &format!("fn bulk_edited_{at}() {{ let value = {at}; }}"),
            );
            at += 1;
            draw(&mut frame, &mut app, &mut highlighter, &mut history)
        },
    );
}

/// The wide fixture's shape, and why these two numbers.
const WIDE_FILES: usize = 20;
const WIDE_LINES: usize = 60;

/// The wide fixture at the scale the hundred-file gates use.
const WIDE_MANY_FILES: usize = 100;

/// Display rows one wide file contributes: every line removed and every line
/// added.
const WIDE_HUNK_ROWS: usize = WIDE_LINES * 2;

/// Where the upward scroll starts, in rows from the top of the diff.
const UP_FROM: usize = 1_000;

/// Files that have to sit above the viewport before an upward scroll is one.
const UP_FILES: usize = 4;

/// How the worktree is brought to a settled state before a scroll is timed.
#[derive(Clone, Copy)]
enum Prime {
    /// `settle`: the margin waited out and every file diffed. The steady
    /// state the wide gates are about, and the reason they could never see the
    /// walk.
    Materialised,
    /// `settle_spans`: the margin waited out, nothing diffed. What a reader has
    /// a second after launch.
    Launched,
}

/// One scroll run's setup.
#[derive(Clone, Copy)]
struct Scroll {
    motion: Motion,
    ext: &'static str,
    files: usize,
    /// Frames discarded before sampling. Zero for the gate that exists to
    /// contain the first frames rather than to begin after them.
    warmup: usize,
    prime: Prime,
}

impl Scroll {
    /// The shape every gate had before : twenty files, materialised, warmed.
    fn wide(motion: Motion, ext: &'static str) -> Self {
        Self {
            motion,
            ext,
            files: WIDE_FILES,
            warmup: WARMUP_FRAMES,
            prime: Prime::Materialised,
        }
    }
}

/// What one scroll of a wide fixture cost, per stage and per partition.
struct Scrolled {
    /// Frames that reused every hunk they drew: the steady state I9 is about.
    warm: Samples,
    /// The same frames, in thread CPU time rather than wall clock.
    warm_cpu: Samples,
    /// Frames that entered a hunk nothing had parsed: spec §7's cold path.
    cold: Samples,
    collect: Samples,
    paint: Samples,
    /// The worst single cold frame's parse, in lines.
    cold_lines: u64,
    /// Lines the whole run highlighted.
    lines: u64,
    /// Hunks the run swept out of the cache, which is the third suspect's own
    /// number: an eviction is only a cost when the reader comes back to it.
    evicted: u64,
    boundaries: usize,
    widest: usize,
    body_rows: usize,
    /// Rows the body had, carried from the run rather than re-derived.
    height: usize,
    painted: PaintStats,
    /// Frames the run drove, warmup included.
    frames: usize,
}

impl Scrolled {
    fn report(&self, what: &str) {
        eprintln!(
            "{what}: {} warm frames p50 {:?} p99 {:?} max {:?} | \
             {} cold frames p50 {:?} p99 {:?} max {:?} | \
             collect p99 {:?} paint p99 {:?} | \
             {} boundaries, {} lines highlighted, {} hunks evicted, \
             worst cold parse {} lines, \
             {} rows painted from {} characters, widest line {}",
            self.warm.len(),
            self.warm.percentile(0.50).unwrap_or_default(),
            self.warm.percentile(0.99).unwrap_or_default(),
            self.warm.max().unwrap_or_default(),
            self.cold.len(),
            self.cold.percentile(0.50).unwrap_or_default(),
            self.cold.percentile(0.99).unwrap_or_default(),
            self.cold.max().unwrap_or_default(),
            self.collect.percentile(0.99).unwrap_or_default(),
            self.paint.percentile(0.99).unwrap_or_default(),
            self.boundaries,
            self.lines,
            self.evicted,
            self.cold_lines,
            self.painted.rows,
            self.painted.examined,
            self.widest,
        );
    }
}

/// Frames in one leg of [`Motion::Back`], chosen to cross two files each way.
const LEG: usize = 80;

/// How the reader is moving.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Motion {
    Down,
    /// From [`UP_FROM`] rows in, upwards, into hunks nothing has parsed.
    Up,
    /// Down a couple of files, then back up over the same ground, repeatedly.
    Back,
}

impl Motion {
    fn step(self, at: usize) -> isize {
        match self {
            Motion::Down => WHEEL_ROWS,
            Motion::Up => -WHEEL_ROWS,
            Motion::Back if (at / LEG).is_multiple_of(2) => WHEEL_ROWS,
            Motion::Back => -WHEEL_ROWS,
        }
    }
}

#[test]
fn scrolling_down_wide_lines_holds_the_frame_budget() {
    let Some(run) = scroll("wide-down", Scroll::wide(Motion::Down, WIDE_EXT)) else {
        return;
    };
    hold_the_scroll_budget(&run, "scroll down", || {
        scroll("wide-down-again", Scroll::wide(Motion::Down, WIDE_EXT))
    });
}

#[test]
fn scrolling_a_hundred_files_from_the_first_frame_holds_the_frame_budget() {
    let Some(run) = scroll(
        "wide-many-first",
        Scroll {
            motion: Motion::Down,
            ext: WIDE_EXT,
            files: WIDE_MANY_FILES,
            warmup: 0,
            prime: Prime::Launched,
        },
    ) else {
        return;
    };
    hold_the_scroll_budget(&run, "scroll down from the first frame", || {
        scroll(
            "wide-many-first-again",
            Scroll {
                motion: Motion::Down,
                ext: WIDE_EXT,
                files: WIDE_MANY_FILES,
                warmup: 0,
                prime: Prime::Launched,
            },
        )
    });
}

#[test]
fn scrolling_up_wide_lines_holds_the_frame_budget() {
    // The direction spec §10 names as the worst case and which nothing had ever
    // run.
    let Some(run) = scroll("wide-up", Scroll::wide(Motion::Up, WIDE_EXT)) else {
        return;
    };
    hold_the_scroll_budget(&run, "scroll up", || {
        scroll("wide-up-again", Scroll::wide(Motion::Up, WIDE_EXT))
    });
}

#[test]
fn scrolling_back_over_ground_already_read_holds_the_frame_budget() {
    let Some(run) = scroll("wide-back", Scroll::wide(Motion::Back, WIDE_EXT)) else {
        return;
    };
    hold_the_scroll_budget(&run, "scroll back", || {
        scroll("wide-back-again", Scroll::wide(Motion::Back, WIDE_EXT))
    });
}

#[test]
fn the_parse_is_attributed_by_subtracting_a_grammarless_run() {
    // The third suspect, given a number instead of a ranking.
    let Some(parsed) = scroll("wide-parse", Scroll::wide(Motion::Down, WIDE_EXT)) else {
        return;
    };
    let Some(plain) = scroll("wide-plain", Scroll::wide(Motion::Down, WIDE_UNPARSED_EXT)) else {
        return;
    };
    parsed.report("scroll down, with a grammar");
    plain.report("scroll down, grammarless");

    assert_eq!(
        plain.lines, 0,
        "the grammarless run highlighted {} lines, so `.{WIDE_UNPARSED_EXT}` is \
         no longer grammarless and this subtraction is between two parses",
        plain.lines
    );
    assert!(
        parsed.lines > 0,
        "the run under a grammar highlighted nothing, so there is no parse to \
         attribute"
    );

    let with = parsed.collect.percentile(0.99).unwrap_or_default();
    let without = plain.collect.percentile(0.99).unwrap_or_default();
    eprintln!(
        "the parse is {:?} of a scrolled frame's collect at p99 ({with:?} with a \
         grammar against {without:?} without), over {} lines",
        with.saturating_sub(without),
        parsed.lines,
    );
}

/// Scroll a wide-character fixture one notch a frame and measure it.
fn scroll(name: &str, setup: Scroll) -> Option<Scrolled> {
    let Scroll {
        motion,
        ext,
        files,
        warmup,
        prime,
    } = setup;
    let scratch = Scratch::wide_lines_as(name, files, WIDE_LINES, ext);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    match prime {
        Prime::Materialised => settle(&mut frame),
        Prime::Launched => {
            let measured = settle_spans(&mut frame);
            assert_eq!(
                measured, files as u64,
                "priming measured {measured} of {files} files, so this run is \
                 already materialised and is not the launch state it claims"
            );
        }
    }
    assert_eq!(frame.files().len(), files, "fixture is not {files} files");

    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();
    let height = body(&app, files);
    let screen = layout(&app, files);

    if motion == Motion::Up {
        app.apply(
            Action::Scroll(isize::try_from(UP_FROM).expect("a sane depth")),
            &mut frame,
            height,
        )
        .expect("scroll");
        // Resolved by the collect rather than by the scroll: `App` adds the rows to the
        // current file's offset and lets `View::collect` carry the overrun into the
        // files below, which is what keeps a scroll to one diff per file.
        let view = app
            .view(&mut frame, &mut highlighter, &history, screen)
            .expect("view");
        assert!(
            view.top.file >= UP_FILES,
            "{UP_FROM} rows landed on file {} of {files}, so there are fewer \
             than {UP_FILES} files above the viewport and scrolling up will \
             reach the top before it has crossed anything",
            view.top.file
        );
    }

    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return None;
    }

    let _timed = exclusively_timed();

    let theme = Theme::default();
    let mut buf = Buffer::empty(area());

    // Their sum is what the budget is held against, so nothing is counted twice.
    let mut run = Scrolled {
        warm: Samples::new(SAMPLED_FRAMES),
        warm_cpu: Samples::new(SAMPLED_FRAMES),
        cold: Samples::new(SAMPLED_FRAMES),
        collect: Samples::new(SAMPLED_FRAMES),
        paint: Samples::new(SAMPLED_FRAMES),
        cold_lines: 0,
        lines: 0,
        evicted: 0,
        boundaries: 0,
        widest: 0,
        body_rows: 0,
        height,
        painted: PaintStats::default(),
        frames: warmup + SAMPLED_FRAMES,
    };
    let mut at_file = usize::MAX;

    for at in 0..(warmup + SAMPLED_FRAMES) {
        app.apply(Action::Scroll(motion.step(at)), &mut frame, height)
            .expect("scroll");

        let before = highlighter.stats();
        let (screen, collect, collect_cpu) = timed_cpu(|| {
            app.view(&mut frame, &mut highlighter, &history, screen)
                .expect("view")
        });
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
        let (painted, paint, paint_cpu) = timed_cpu(|| {
            render(
                &mut buf,
                area(),
                &screen,
                &theme,
                Glyphs::default(),
                &chrome,
            )
        });
        let parsed = highlight_delta(before, highlighter.stats());

        if screen.top.file != at_file {
            at_file = screen.top.file;
            run.boundaries += 1;
        }
        run.body_rows = screen.rows.len();
        run.widest = run.widest.max(
            screen
                .rows
                .iter()
                .filter_map(|row| match row {
                    Row::Line { text, .. } => Some(text.chars().count()),
                    _ => None,
                })
                .max()
                .unwrap_or(0),
        );

        if at < warmup {
            continue;
        }

        run.lines += parsed.lines;
        run.evicted += parsed.evicted;
        // Accumulated, like the two above it.
        run.painted += painted;
        run.collect.push(collect);
        run.paint.push(paint);

        // The partition, and it is spec §7's carve-out rather than a convenience:
        // a frame that parses a hunk for the first time is on the cold path, which I9
        // excludes by definition.
        if parsed.parsed > 0 {
            run.cold.push(collect + paint);
            run.cold_lines = run.cold_lines.max(parsed.lines);
        } else {
            run.warm.push(collect + paint);
            run.warm_cpu.push(collect_cpu + paint_cpu);
        }
    }

    Some(run)
}

/// The assertions both directions share.
fn hold_the_scroll_budget(run: &Scrolled, what: &str, again: impl FnOnce() -> Option<Scrolled>) {
    run.report(what);

    let height = run.height;

    // Non-vacuity, in four directions.
    assert_eq!(
        run.body_rows, height,
        "the last body drew {} of {height} rows, so these were not full screens",
        run.body_rows
    );

    // Boundaries have to have been crossed, or this measured one file and the
    // cold half of the partition is empty for a reason that is the fixture
    // rather than the code.
    assert!(
        run.boundaries >= UP_FILES,
        "the viewport crossed {} file boundaries in {} frames, so this run never \
         entered a hunk it had not parsed",
        run.boundaries,
        run.frames
    );
    assert!(
        !run.cold.is_empty() && !run.warm.is_empty(),
        "the partition is one-sided: {} warm frames and {} cold",
        run.warm.len(),
        run.cold.len()
    );

    // Highlighting has to have actually happened, which is the direction this
    // whole file exists for and the one the partition above cannot see: a run
    // over a file type nothing recognises has warm frames, cold frames and
    // boundaries, and is the core's frame path with the syntax parser missing.
    assert!(
        run.lines > 0,
        "no lines were highlighted across the sampled frames, so this gate is \
         timing a collect with the parser idle"
    );

    // The lines have to be wider than the pane, or this is `large_diff` with a
    // different name on it and it cannot tell a bounded paint from an unbounded
    // one.
    assert!(
        run.widest > usize::from(area().width),
        "the widest drawn line is {} characters against an {}-column pane, so \
         this fixture never exceeds the pane",
        run.widest,
        area().width
    );

    // And a cold frame has to be bounded by the hunk it entered, which is what
    // says the rewind still holds at this width: one whole new hunk, plus a
    // screenful of the neighbour beside it, plus the stride a changed hunk can
    // rewind past.
    let cold_bound = (WIDE_HUNK_ROWS + height + CHECKPOINT_STRIDE) as u64;
    assert!(
        run.cold_lines <= cold_bound,
        "a frame entering a new hunk parsed {} lines, over the {cold_bound} that \
         one hunk plus a screen can cost, so the parse is not bounded by what \
         the frame entered",
        run.cold_lines
    );

    holds_p99_rounds(
        &format!("I9: {what} through wide lines"),
        budget(I9_FRAME),
        &run.warm,
        || {
            format!(
                "over {} steady frames (collect p99 {:?}, paint p99 {:?}; {} cold \
                 frames at {:?} p99)",
                run.warm.len(),
                run.collect.percentile(0.99).unwrap_or_default(),
                run.paint.percentile(0.99).unwrap_or_default(),
                run.cold.len(),
                run.cold.percentile(0.99).unwrap_or_default(),
            )
        },
        // A whole scripted motion rather than a frame, because that is the unit
        // this gate samples: the run partitions its own frames into the ones that
        // entered a hunk and the ones that did not, and a single extra frame
        // belongs to neither.
        || {
            let again =
                again().expect("the re-measure skipped the absolute tier the first round ran");
            (again.warm, Some(again.warm_cpu))
        },
    );
}

/// Files in the prose fixture, and lines each.
const PROSE_FILES: usize = 10;
const PROSE_LINES: usize = 200;

/// A screenful of ordinary Markdown prose holds the frame budget.
#[test]
fn a_frame_over_prose_with_code_spans_holds_the_frame_budget() {
    let Some(parsed) = prose_frame(PROSE_EXT) else {
        return;
    };
    let Some(plain) = prose_frame(WIDE_UNPARSED_EXT) else {
        return;
    };

    // The premise, because it is the half that can rot: the control really
    // parses nothing, and the gated arm really parses.
    assert_eq!(
        plain.lines, 0,
        "the grammarless run highlighted {} lines, so `.{WIDE_UNPARSED_EXT}` is \
         no longer grammarless and this subtraction is between two parses",
        plain.lines
    );
    // At least one parsed line per frame, not one across the whole sample.
    assert!(
        parsed.lines >= SAMPLED_FRAMES as u64,
        "{} lines were highlighted across {SAMPLED_FRAMES} frames, under the one \
         a frame this gate's steady state claims, so the parser is idle for most \
         of the sample and this is not the measurement it reports",
        parsed.lines
    );

    let with = parsed.samples.percentile(0.99).unwrap_or_default();
    let without = plain.samples.percentile(0.99).unwrap_or_default();
    eprintln!(
        "prose with {PROSE_SPANS} code spans a line: p99 {with:?} with a grammar, \
         {without:?} grammarless, so the parse is {:?} of the frame over {} lines",
        with.saturating_sub(without),
        parsed.lines,
    );

    holds_p99_rounds(
        &format!("I9: a frame over Markdown prose carrying {PROSE_SPANS} code spans a line"),
        budget(I9_FRAME),
        &parsed.samples,
        || {
            format!(
                "({} hunks parsed, {} lines; grammarless control p99 {without:?})",
                parsed.parsed, parsed.lines,
            )
        },
        // A whole run rather than a frame, and the difference is not cosmetic.
        || {
            let again = prose_frame(PROSE_EXT)
                .expect("the re-measure skipped the absolute tier the first round ran");
            (again.samples, Some(again.cpu))
        },
    );
}

/// One prose arm: what a frame costs over `ext`, and what the highlighter did.
struct ProseRun {
    samples: Samples,
    /// The same frames in thread CPU time, for the reason [`Scrolled`] carries
    /// one: contention inflates a wall clock and cannot inflate this.
    cpu: Samples,
    parsed: u64,
    lines: u64,
}

/// Drive I9's own shape over the prose fixture and measure it.
fn prose_frame(ext: &str) -> Option<ProseRun> {
    let scratch = Scratch::prose_lines_as(&format!("prose-{ext}"), PROSE_FILES, PROSE_LINES, ext);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    assert_eq!(
        frame.files().len(),
        PROSE_FILES,
        "fixture is not {PROSE_FILES} files"
    );

    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return None;
    }

    let _timed = exclusively_timed();

    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let mut history = History::new();
    let height = body(&app, PROSE_FILES);
    let screen = layout(&app, PROSE_FILES);

    let edited = format!("docs/prose_0.{ext}");

    let mut edits = 0usize;
    let marker = RefCell::new(String::new());
    let theme = Theme::default();
    let mut buf = Buffer::empty(area());
    let mut next_frame =
        |frame: &mut Frame, app: &mut App, highlighter: &mut Highlighter, history: &mut History| {
            // The edit is prose of the same shape, so the rewritten line costs what
            // every other line on screen costs.
            *marker.borrow_mut() = prose_generated(1, &format!("edit{edits}"))
                .trim_end()
                .to_string();
            scratch.edit_line(&edited, 0, &marker.borrow());
            edits += 1;
            time_cpu(|| {
                sample(history, scratch.root(), &edited);
                shell_frame(frame, app, highlighter, history, &mut buf, &theme, screen);
            })
        };

    for _ in 0..WARMUP_FRAMES {
        next_frame(&mut frame, &mut app, &mut highlighter, &mut history);
    }

    let before = highlighter.stats();
    let mut samples = Samples::new(SAMPLED_FRAMES);
    let mut cpu = Samples::new(SAMPLED_FRAMES);
    for _ in 0..SAMPLED_FRAMES {
        let (wall, thread) = next_frame(&mut frame, &mut app, &mut highlighter, &mut history);
        samples.push(wall);
        cpu.push(thread);
    }
    let cost = highlight_delta(before, highlighter.stats());

    // The screen has to have been full, or a frame that drew two rows is cheap
    // for a reason that is not the code.
    drew_a_full_screen(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        screen,
        height,
    );

    Some(ProseRun {
        samples,
        cpu,
        parsed: cost.parsed,
        lines: cost.lines,
    })
}

/// Rounds the ageing comparison samples, warmed the way every gate here warms.
const SAMPLED_AGEINGS: usize = 50;

#[test]
fn an_ageing_wake_costs_a_fraction_of_the_tick_it_is_not() {
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();

    let scratch = Scratch::large_diff("ageing-wake", 20, 40);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    let mut app = App::past_first_paint();
    let mut highlighter = Highlighter::eager();
    let mut history = History::new();
    let screen = layout(&app, 20);
    let theme = Theme::default();
    let mut buf = Buffer::empty(area());

    // A window at the path cap, driven on a clock that actually crosses a sample
    // boundary, and both halves are easy to get wrong.
    let paths: Vec<String> = (0..HISTORY_PATHS).map(|n| format!("src/f{n}.rs")).collect();
    let stamped = Instant::now();
    history.record_sized(
        paths.iter().map(|path| (path.as_str(), Some(4_000u64))),
        stamped,
    );

    let (mut ageing, mut ticking) = (Samples::new(SAMPLED_AGEINGS), Samples::new(SAMPLED_AGEINGS));
    for round in 1..=SAMPLED_AGEINGS {
        for walks in [false, true] {
            // One sample per arm, not per round.
            let step = u32::try_from(round * 2 + usize::from(walks)).expect("a round");
            let at = stamped + HISTORY_SAMPLE * step;
            let (wall, _) = time_cpu(|| {
                // The ageing arm is exactly what `Shell::draw` does on a wake that
                // changed nothing on disk: roll the window, then draw.
                if walks {
                    frame.advance().expect("advance");
                }
                history.record_sized([], at);
                frame_body(
                    &mut frame,
                    &mut app,
                    &mut highlighter,
                    &history,
                    &mut buf,
                    &theme,
                    screen,
                );
            });
            if round > SAMPLED_AGEINGS / 4 {
                if walks {
                    ticking.push(wall)
                } else {
                    ageing.push(wall)
                }
            }
        }
    }

    let aged = ageing.percentile(0.5).expect("a sampled round");
    let ticked = ticking.percentile(0.5).expect("a sampled round");

    // Non-vacuity on exactly that: every pass has to have crossed a boundary
    // and walked the projection, or neither arm timed an
    // ageing wake and the comparison is about `Frame::advance` alone.
    let walked = history.stats().repeaks;
    assert!(
        walked >= (SAMPLED_AGEINGS * 2) as u64,
        "the fixture walked the projection {walked} times over {} arms, so they \
         are not crossing sample boundaries and neither is an ageing wake",
        SAMPLED_AGEINGS * 2
    );
    assert!(
        history.tracked() > 0,
        "the fixture's window drained before the rounds ended, so the later ones \
         priced a walk over nothing"
    );

    // Non-vacuity through the shared helper rather than a copy of it, which is
    // what its own docblock asks for: a `height` term drifting out of step is
    // invisible in a second spelling.
    drew_a_full_screen(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        screen,
        screen.diff,
    );

    assert!(
        aged < ticked,
        "an ageing wake cost {aged:?} against a tick's {ticked:?}, so the path \
         that skips the status walk is no longer cheaper than the one that does \
         it, which is the whole reason I1 could be amended for this clock"
    );
    // And it is a *fraction*, not merely smaller. Stated loosely on purpose: the
    // reference machine measures roughly a third, and a gate pinned near that
    // would be a gate about the runner rather than about the path.
    assert!(
        aged * 2 < ticked,
        "an ageing wake cost {aged:?} against a tick's {ticked:?}, less than half \
         a saving where the reference machine measures 165µs against 529µs"
    );
}

/// The pane the sheet's own budget is measured on.
const SHEET_PANE: Rect = Rect {
    x: 0,
    y: 0,
    width: 120,
    height: 25,
};

/// The size of the sheet `pane` draws, with the sheet up.
fn sheet_size_on(name: &str, pane: Rect) -> (u16, u16) {
    let mut app = App::new();
    let scratch = Scratch::large_diff(name, FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    let screen = layout_of(&app, pane, FILES);
    app.apply(vigia::Action::ToggleSheet, &mut frame, screen.diff)
        .expect("toggle the sheet");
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
    let laid = vigia::regions(pane, &chrome, &{
        let mut highlighter = Highlighter::eager();
        let history = History::new();
        app.view(&mut frame, &mut highlighter, &history, screen)
            .expect("view")
    });
    let drawn = laid
        .sheet()
        .expect("the pane this gate is named for draws no sheet");
    (drawn.width, drawn.height)
}

/// I9 with the gestures sheet drawn over the frame.
#[test]
fn a_frame_under_the_sheet_holds_the_frame_budget() {
    assert_eq!(
        sheet_size_on("shell-i9-sheet-shape", SHEET_PANE),
        (104, 22),
        "the {}x{} pane does not draw the two-column rung, so this gate is not \
         timing the shape it is named for",
        SHEET_PANE.width,
        SHEET_PANE.height
    );

    frame_budget_on(
        "shell-i9-sheet",
        0,
        SHEET_PANE,
        Overlay::Sheet("keyboard"),
        false,
        false,
    );
}

/// Rows of history the position list's own budget is measured over. More than any
/// pane here can draw, so the box is full at every width and the paint is the widest
/// one the gate can ask for.
const POSITIONS_PAGE: usize = 64;

/// I9 with the position list drawn over the frame. Spec §11.1.
#[test]
fn a_frame_under_the_position_list_holds_the_frame_budget() {
    frame_budget_on(
        "shell-i9-positions",
        0,
        SHEET_PANE,
        Overlay::Positions,
        false,
        false,
    );
}

/// I9 with the pane standing at one commit alone. Spec §11.1.
///
/// The frame path is a different shape here rather than a cheaper one by
/// assertion: no status walk, no read of the working tree, no history and no
/// notes. That it is cheaper is what the numbers below say; what they are here to
/// catch is a still picture that stopped being still, because a walk reappearing
/// on this path costs the whole run on every write while nothing on screen moves.
#[test]
fn a_parked_frame_holds_the_frame_budget() {
    let scratch = Scratch::large_diff("shell-i9-parked", FILES, LINES);
    let worktree = scratch.worktree();
    let commit = worktree
        .commits_from(None, 1)
        .expect("a page of history")
        .commits
        .into_iter()
        .next()
        .expect("the fixture committed its baseline");

    let mut app = App::new();
    app.stands(vigia::Asked::At(Standing::Only {
        at: commit.id,
        named: commit.named.clone(),
    }));
    let mut frame = worktree.frame();
    frame.stand(Standing::Only {
        at: commit.id,
        named: commit.named,
    });
    frame.advance().expect("advance");
    assert_eq!(
        frame.files().len(),
        FILES,
        "the commit the pane is parked at does not hold the fixture's files, so \
         the frames below are timing a pane with nothing on it"
    );

    let pane = area();
    let screen = layout_of(&app, pane, FILES);
    let mut highlighter = Highlighter::eager();
    // The watch's own store, full, so a frame that went back to reading it would
    // pay for that here rather than being timed on an empty one.
    let mut history = History::new();
    for change in frame.files() {
        sample(&mut history, scratch.root(), &change.path);
    }

    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }

    let _timed = exclusively_timed();

    let theme = Theme::default();
    let mut buf = Buffer::empty(pane);
    // `frame_body` rather than `shell_frame`, because the walk is exactly what a
    // parked tick does not do: the two ends are commits and nothing can move them.
    let mut next_frame =
        |frame: &mut Frame, app: &mut App, highlighter: &mut Highlighter, history: &History| {
            time_cpu(|| {
                frame_body(frame, app, highlighter, history, &mut buf, &theme, screen);
            })
        };

    for _ in 0..WARMUP_FRAMES {
        next_frame(&mut frame, &mut app, &mut highlighter, &history);
    }

    let before = highlighter.stats();
    let mut frames = Samples::new(SAMPLED_FRAMES);
    for _ in 0..SAMPLED_FRAMES {
        frames.push(next_frame(&mut frame, &mut app, &mut highlighter, &history).0);
    }
    let cost = highlight_delta(before, highlighter.stats());

    // The screen has to have been full, or a frame that drew two rows is cheap for
    // a reason that is not the code.
    drew_a_full_screen(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        screen,
        screen.diff,
    );
    // And the still picture has to still be still, in both directions. Nothing may
    // be re-parsed, because nothing moved; and the hunk on screen has to be reached
    // on every frame, or these numbers belong to a pane that drew from a cache
    // nobody asked and would stay green with the highlighter cut out of the path.
    assert_eq!(
        cost.parsed, 0,
        "{} hunks were re-parsed over a commit that cannot change, so the frame \
         path is rebuilding a picture nothing moved",
        cost.parsed
    );
    assert_eq!(
        cost.reused, SAMPLED_FRAMES as u64,
        "{} of {SAMPLED_FRAMES} frames reached the highlighter, so the rest drew \
         without one and the cost below is not a whole frame's",
        cost.reused
    );

    holds_p99(
        &format!(
            "I9: a frame parked at one commit over {FILES} files on a {}x{} pane",
            pane.width, pane.height
        ),
        budget(I9_FRAME),
        &frames,
        || format!("({} hunks reused, {} lines)", cost.reused, cost.lines),
        || next_frame(&mut frame, &mut app, &mut highlighter, &history),
    );
}

/// The pane the roomy rung's own budget is measured on.
const ROOMY_PANE: Rect = Rect {
    x: 0,
    y: 0,
    width: 120,
    height: 50,
};

/// I9 with the roomy rung drawn over the frame.
#[test]
fn a_frame_under_the_roomy_sheet_holds_the_frame_budget() {
    assert_eq!(
        sheet_size_on("shell-i9-roomy-shape", ROOMY_PANE),
        (68, 47),
        "the {}x{} pane does not draw the roomy rung, so this gate is not timing \
         the shape it is named for",
        ROOMY_PANE.width,
        ROOMY_PANE.height
    );

    frame_budget_on(
        "shell-i9-roomy",
        0,
        ROOMY_PANE,
        Overlay::Sheet("moving"),
        false,
        false,
    );
}

/// I9 with the config menu drawn over the frame (spec §11.2 B22).
///
/// The overlay's own cost is the box, which is bounded by the settings list rather
/// than by the diff, so the dear case is a pane deep enough to be drawing a full
/// screenful underneath it.
#[test]
fn a_frame_under_the_config_menu_holds_the_frame_budget() {
    frame_budget_on("shell-i9-menu", 0, SHEET_PANE, Overlay::Menu, false, false);
}

/// I9 with the diff pinned to one file, which is spec §11.2 B16.
#[test]
fn a_pinned_frame_holds_the_frame_budget() {
    frame_budget_on("shell-i9-single", 0, area(), Overlay::Bare, false, true);
}

/// The pane the overview's own budget is measured on. Deep, because the state's
/// whole cost is the list, and the list runs to the body: on the ordinary
/// twenty-four-row terminal it would draw a fifth of the rows a reader with a
/// tall pane sees, and the dear case is the one worth timing.
const OVERVIEW_PANE: Rect = Rect {
    x: 0,
    y: 0,
    width: 80,
    height: 60,
};

/// I9 with the body as the file list alone (spec §11.1).
///
/// Its own gate rather than a call into `frame_budget_on`, because all three of
/// that driver's non-vacuity checks are about diff rows: lines highlighted, a
/// full screen of content, and a hunk re-parsed every frame. This state builds no
/// diff row by construction, so routing it through there would mean turning those
/// off for one caller, which is the shape of a gate weakened to admit a change.
/// What stands in their place is the pair below: every row of the region is a
/// listed file, and no diff row was built at all.
#[test]
fn an_overview_frame_holds_the_frame_budget() {
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();

    let scratch = Scratch::large_diff("shell-i9-overview", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let mut history = History::new();

    // Before the layout is taken, because it decides what the layout is.
    app.apply(vigia::Action::ToggleOverview, &mut frame, 0)
        .expect("ask for the overview");
    let screen = layout_of(&app, OVERVIEW_PANE, FILES);
    let theme = Theme::default();
    let mut buf = Buffer::empty(OVERVIEW_PANE);

    // "Under continuous edits", the way every other I9 gate takes it: one line of
    // one file is rewritten before every frame, so each frame revalidates
    // ninety-nine files and re-diffs one.
    let mut edits = 0usize;
    // A cell rather than a `String`, because the sampler outlives the reader below.
    let marker = RefCell::new(String::new());
    let mut next_frame =
        |frame: &mut Frame, app: &mut App, highlighter: &mut Highlighter, history: &mut History| {
            *marker.borrow_mut() = format!("fn edited_{edits}() {{ let value = {edits}; }}");
            scratch.edit_line(EDITED_PATH, 0, &marker.borrow());
            edits += 1;
            time_cpu(|| {
                sample(history, scratch.root(), EDITED_PATH);
                shell_frame(frame, app, highlighter, history, &mut buf, &theme, screen);
            })
        };

    for _ in 0..WARMUP_FRAMES {
        next_frame(&mut frame, &mut app, &mut highlighter, &mut history);
    }
    let mut frames = Samples::new(SAMPLED_FRAMES);
    for _ in 0..SAMPLED_FRAMES {
        frames.push(next_frame(&mut frame, &mut app, &mut highlighter, &mut history).0);
    }

    // Non-vacuity, in the two directions this state can be hollow: a region that
    // drew almost nothing would be cheap for a reason that is not the code, and a
    // frame that walked the diff anyway would be timing the wrong shape.
    let view = app
        .view(&mut frame, &mut highlighter, &history, screen)
        .expect("view");
    assert_eq!(
        view.list.len(),
        screen.list,
        "the overview drew {} of the {} rows the split gave it, so this gate is \
         timing a region that is mostly blank",
        view.list.len(),
        screen.list
    );
    assert!(
        view.list.len() > layout_of(&App::new(), OVERVIEW_PANE, FILES).list,
        "the region is {} rows, no deeper than the capped list every other state \
         draws, so this gate times no more of it than the gates already \
         here do",
        view.list.len()
    );
    assert!(
        view.rows.is_empty(),
        "{} diff row(s) were built, so the state under test is not the one this \
         gate is named for",
        view.rows.len()
    );

    // And the edits have to be still landing.
    the_edits_still_land(&mut frame, EDITED_PATH, &marker.borrow());

    holds_p99(
        &format!(
            "I9: a frame drawing the file list alone over {FILES} files on a              {}x{} pane, {} listed rows and no diff",
            OVERVIEW_PANE.width, OVERVIEW_PANE.height, screen.list
        ),
        budget(I9_FRAME),
        &frames,
        || format!("({} listed rows, {} files)", screen.list, FILES),
        || next_frame(&mut frame, &mut app, &mut highlighter, &mut history),
    );
}

/// The pane the note frames are measured on: fifty lines and the rows their
/// notes take under them, as far as one screen holds.
///
/// Not tall enough for all fifty enclosures, and deliberately. An enclosure is
/// three rows, so fifty of them need 272, and a pane that tall costs 17.94ms to
/// paint with the notes and 17.87ms without: past the budget on the painting
/// alone, whatever is drawn on it, and taller than any terminal a reader has.
/// The store still holds fifty, so the walk, the ledger and both placements do
/// fifty notes' work; the screen draws what fits.
const NOTED_PANE: Rect = Rect {
    x: 0,
    y: 0,
    width: 80,
    height: 160,
};

/// I9 with a screen full of notes (spec §11.2 B21), measured whole and on
/// I9's own steady state: one line rewritten before every frame, the same frame
/// with and without the notes, interleaved so a loaded machine moves both arms.
#[test]
fn a_frame_full_of_notes_holds_the_frame_budget() {
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();

    let scratch = Scratch::large_diff("notes-frame", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let mut history = History::new();
    let screen = layout_of(&app, NOTED_PANE, FILES);
    let theme = Theme::default();
    let mut buf = Buffer::empty(NOTED_PANE);

    // The fixture's hunk is every removed line then every added one, so the
    // working-tree side starts a file's length down, and the viewport is put
    // there. Half the notes carry their line's text and resolve where they are;
    // the other half carry text no line has, so each is looked for down the
    // whole ladder and lands on `changed`, which is the dearest placement.
    app.apply(
        Action::Scroll(isize::try_from(LINES + 2).expect("a sane depth")),
        &mut frame,
        screen.diff,
    )
    .expect("scroll to the working-tree side");
    let notes: Vec<Note> = {
        let (_, diff) = frame.diff(0).expect("diff");
        diff.rows_on(Side::New)
            .iter()
            .take(50)
            .enumerate()
            .map(|(i, (line, text))| Note {
                id: format!("n{i}"),
                path: diff.path.clone(),
                side: Side::New,
                line: *line,
                text: if i % 2 == 0 {
                    (*text).to_owned()
                } else {
                    "a line the file no longer holds".to_owned()
                },
                first: None,
                body: "the reader's words, one row each".to_owned(),
                status: Status::Open,
                reply: None,
                written: std::time::SystemTime::now(),
            })
            .collect()
    };
    assert_eq!(
        notes.len(),
        50,
        "the first file's diff has fewer than fifty lines"
    );

    // "Under continuous edits", as I9's own gate takes it: one line of the file
    // the viewport is inside is rewritten before every frame, so each frame
    // revalidates ninety-nine files and re-diffs one.
    let mut edits = 0usize;
    let mut next_frame = |frame: &mut Frame,
                          app: &mut App,
                          highlighter: &mut Highlighter,
                          history: &mut History,
                          with: bool| {
        scratch.edit_line(
            EDITED_PATH,
            0,
            &format!("fn edited_{edits}() {{ let value = {edits}; }}"),
        );
        edits += 1;
        app.set_notes(if with { notes.clone() } else { Vec::new() });
        time_cpu(|| {
            sample(history, scratch.root(), EDITED_PATH);
            shell_frame(frame, app, highlighter, history, &mut buf, &theme, screen);
        })
    };

    for _ in 0..WARMUP_FRAMES {
        for with in [true, false] {
            next_frame(&mut frame, &mut app, &mut highlighter, &mut history, with);
        }
    }
    let (mut noted, mut bare) = (Samples::new(SAMPLED_FRAMES), Samples::new(SAMPLED_FRAMES));
    for _ in 0..SAMPLED_FRAMES {
        for with in [true, false] {
            let (wall, _) = next_frame(&mut frame, &mut app, &mut highlighter, &mut history, with);
            if with {
                noted.push(wall);
            } else {
                bare.push(wall);
            }
        }
    }

    // Non-vacuity: the noted arm drew fifty notes on the screen it timed, half
    // where they were and half down the ladder.
    app.set_notes(notes.clone());
    let view = app
        .view(&mut frame, &mut highlighter, &history, screen)
        .expect("view");
    let drawn = view
        .rows
        .iter()
        .filter(|row| matches!(row, Row::Note { .. }))
        .count();
    // Pinned to what this fixture draws rather than to a floor under it: the
    // pane, the store and the diff are all fixed here, so a number that moves
    // is the walk or the layout changing and is worth stopping for.
    let marked = view.notes.marked.len();
    assert!(
        (25..=33).contains(&marked) && (78..=94).contains(&drawn),
        "the timed screen carries {marked} marks and {drawn} note rows, against          the 29 and 86 this budget was measured against"
    );
    let placed = |word: &str| {
        view.rows
            .iter()
            .filter(|row| matches!(row, Row::Note { state, last: true, .. } if *state == word))
            .count()
    };
    assert!(
        placed("sent") >= 10 && placed("changed") >= 12,
        "{} notes stood where they were and {} down the ladder, against the 13          and 15 this frame was measured with, so it is not paying for both          placements as it was",
        placed("sent"),
        placed("changed")
    );

    let with = noted.percentile(0.5).expect("a sampled frame");
    let without = bare.percentile(0.5).expect("a sampled frame");
    println!(
        "notes: frame p50 {with:?} with them, {without:?} without, over {FILES} files \
         and {LINES} lines on an {}x{} pane",
        NOTED_PANE.width, NOTED_PANE.height
    );
    holds_p99(
        "I9: a frame full of notes",
        budget(I9_FRAME),
        &noted,
        || format!("({without:?} p50 without the notes)"),
        || next_frame(&mut frame, &mut app, &mut highlighter, &mut history, true),
    );
}

/// I9 with fifty notes departing at once: every note's rows drawn, and both
/// halves of a resolve's departure run over them in turn, which is the most
/// spec §11.2 B21 lets a frame do with the notes. Interleaved with the same
/// fifty standing still, so a loaded machine moves both arms.
#[test]
fn a_frame_with_fifty_notes_departing_holds_the_frame_budget() {
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();

    let scratch = Scratch::large_diff("notes-departing", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let mut history = History::new();
    let screen = layout_of(&app, NOTED_PANE, FILES);
    let theme = Theme::default();
    let mut buf = Buffer::empty(NOTED_PANE);

    app.apply(
        Action::Scroll(isize::try_from(LINES + 2).expect("a sane depth")),
        &mut frame,
        screen.diff,
    )
    .expect("scroll to the working-tree side");
    // Fifty resolved notes, each with the agent's line, which is what a
    // departing note draws while it goes.
    let notes: Vec<Note> = {
        let (_, diff) = frame.diff(0).expect("diff");
        diff.rows_on(Side::New)
            .iter()
            .take(50)
            .enumerate()
            .map(|(i, (line, text))| Note {
                id: format!("d{i}"),
                path: diff.path.clone(),
                side: Side::New,
                line: *line,
                text: (*text).to_owned(),
                first: None,
                body: "the reader's words, one row each".to_owned(),
                status: Status::Resolved,
                reply: Some("swapped for saturating_mul; the unwrap_or went with it".to_owned()),
                written: std::time::SystemTime::now(),
            })
            .collect()
    };
    assert_eq!(
        notes.len(),
        50,
        "the first file's diff has fewer than fifty lines"
    );
    app.set_notes(notes.clone());
    // Both halves of a departure, because they are two effects now and each is
    // fifty of the same: whichever is dearer is the one the budget has to hold,
    // and a gate that only ever armed the arrival would not know which that is.
    let departures = |arriving: bool| {
        notes
            .iter()
            .map(|note| {
                let id = note.id.clone();
                if arriving {
                    Change::Resolved(id)
                } else {
                    Change::Swept(id)
                }
            })
            .collect::<Vec<_>>()
    };

    let mut effects = NoteEffects::default();
    let mut arriving = true;
    let mut edits = 0usize;
    // Cells rather than plain counters, because the sampler outlives the reader
    // and the probe at the end draws into its own buffer.
    let running = std::cell::Cell::new(0usize);
    // How many of each half were armed inside the window that was timed. The
    // alternation reaches the second half only if the sampled loop outlives one
    // effect's length, so a frame path that grew fast enough would leave the
    // flag where it started and time the arrival twice, at a p50 that looks the
    // same and with every other assertion here still green.
    let arrivals = std::cell::Cell::new(0usize);
    let sweeps = std::cell::Cell::new(0usize);
    let mut next_frame = |frame: &mut Frame,
                          app: &mut App,
                          highlighter: &mut Highlighter,
                          history: &mut History,
                          effects: &mut NoteEffects,
                          with: bool| {
        scratch.edit_line(
            EDITED_PATH,
            0,
            &format!("fn edited_{edits}() {{ let value = {edits}; }}"),
        );
        edits += 1;
        // Re-armed the moment one half has run its length, alternating, so every
        // departing frame timed below has fifty effects live on it and the run
        // as a whole times both. Arming sits outside `time_cpu`, so how often it
        // happens is not in the measurement.
        if with {
            effects.settle(Instant::now());
            if !effects.is_running() {
                effects.arm(departures(arriving), &theme, Instant::now());
                let counted = if arriving { &arrivals } else { &sweeps };
                counted.update(|v| v + 1);
                arriving = !arriving;
            }
            running.update(|v| v + usize::from(effects.is_running()));
        }
        time_cpu(|| {
            sample(history, scratch.root(), EDITED_PATH);
            let began = Instant::now();
            frame.advance().expect("advance");
            app.sample_memory();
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
            let view = app.view(frame, highlighter, history, screen).expect("view");
            render(
                &mut buf,
                NOTED_PANE,
                &view,
                &theme,
                Glyphs::default(),
                &chrome,
            );
            if with {
                let laid = regions(NOTED_PANE, &chrome, &view);
                effects.draw(ARRIVING_FRAME, &mut buf, &note_cells(&laid, &view));
            }
            app.record_frame(began.elapsed());
        })
    };

    for _ in 0..WARMUP_FRAMES {
        for with in [true, false] {
            next_frame(
                &mut frame,
                &mut app,
                &mut highlighter,
                &mut history,
                &mut effects,
                with,
            );
        }
    }
    running.set(0);
    arrivals.set(0);
    sweeps.set(0);
    let (mut departing, mut still) = (Samples::new(SAMPLED_FRAMES), Samples::new(SAMPLED_FRAMES));
    for _ in 0..SAMPLED_FRAMES {
        for with in [true, false] {
            let (wall, _) = next_frame(
                &mut frame,
                &mut app,
                &mut highlighter,
                &mut history,
                &mut effects,
                with,
            );
            if with {
                departing.push(wall);
            } else {
                still.push(wall);
            }
        }
    }

    // Non-vacuity, four ways: the effects were live on every departing frame
    // timed, both halves were among them, the fifty notes were on the screen,
    // and the effects change cells.
    assert_eq!(
        running.get(),
        SAMPLED_FRAMES,
        "effects were live on {} of {SAMPLED_FRAMES} departing frames, so the arm \
         this gate is named for was timed without its departures",
        running.get()
    );
    assert!(
        arrivals.get() > 0 && sweeps.get() > 0,
        "the timed window armed {} arrivals and {} sweeps, so this gate measured \
         one half of a departure twice and the other never",
        arrivals.get(),
        sweeps.get()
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
    let view = app
        .view(&mut frame, &mut highlighter, &history, screen)
        .expect("view");
    assert_eq!(
        view.notes.marked.len(),
        50,
        "{} lines carry a mark on the timed screen, not the fifty this gate is \
         named for",
        view.notes.marked.len()
    );
    let laid = regions(NOTED_PANE, &chrome, &view);
    let cells = note_cells(&laid, &view);
    assert_eq!(
        cells.len(),
        50,
        "{} notes have cells on the timed screen, not fifty, so the effects had \
         fewer rows to run over than this gate claims",
        cells.len()
    );
    let mut probe = Buffer::empty(NOTED_PANE);
    render(
        &mut probe,
        NOTED_PANE,
        &view,
        &theme,
        Glyphs::default(),
        &chrome,
    );
    let drawn = probe.clone();
    // Both halves, each at a moment it is moving: the arrival is off the mark on
    // its first frame, and the sweep's edge is soft over `SWEEP` columns and
    // eased at both ends, so one frame in it has not reached the first cell.
    for (half, at) in [(true, ARRIVING_FRAME), (false, LEAVING / 2)] {
        probe = drawn.clone();
        let mut fresh = NoteEffects::default();
        fresh.arm(departures(half), &theme, Instant::now());
        fresh.draw(at, &mut probe, &cells);
        assert_ne!(
            probe,
            drawn,
            "fifty departures left every cell as the renderer drew it {at:?} into \
             their {} half, so this gate timed effects nobody can see",
            if half { "arriving" } else { "leaving" }
        );
    }

    let with = departing.percentile(0.5).expect("a sampled frame");
    let without = still.percentile(0.5).expect("a sampled frame");
    println!(
        "fifty notes departing: frame p50 {with:?} with the departures running, \
         {without:?} with the notes still, over {FILES} files and {LINES} lines on \
         an {}x{} pane",
        NOTED_PANE.width, NOTED_PANE.height
    );
    holds_p99(
        "I9: a frame with fifty notes departing",
        budget(I9_FRAME),
        &departing,
        || format!("({without:?} p50 with the notes still)"),
        || {
            next_frame(
                &mut frame,
                &mut app,
                &mut highlighter,
                &mut history,
                &mut effects,
                true,
            )
        },
    );
}

/// What the staged run costs, in the frame it sits in rather than on its own.
#[test]
fn what_the_staged_run_costs_the_frame_it_is_drawn_in() {
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();

    let scratch = Scratch::large_diff("staged-frame", FILES, LINES);
    // Half the changed set staged, so both runs are populated and the pane is
    // actually drawing the shape B17 added rather than a second empty walk.
    let staged: Vec<String> = (0..FILES / 2).map(|i| format!("src/mod_{i}.rs")).collect();
    let mut args: Vec<&str> = vec!["add"];
    args.extend(staged.iter().map(String::as_str));
    scratch.git(&args);

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();
    let screen = layout(&app, FILES);
    let theme = Theme::default();
    let mut buf = Buffer::empty(area());

    let (mut both, mut one) = (Samples::new(SAMPLED_BURSTS), Samples::new(SAMPLED_BURSTS));
    for round in 1..=SAMPLED_BURSTS {
        for run in [true, false] {
            scratch.rewrite_all(FILES, LINES, round);
            frame.show_staged(run);
            let (wall, _) = time_cpu(|| {
                shell_frame(
                    &mut frame,
                    &mut app,
                    &mut highlighter,
                    &history,
                    &mut buf,
                    &theme,
                    screen,
                );
            });
            // Warm rounds only, for the reason every gate in this file warms.
            if round > SAMPLED_BURSTS / 4 {
                if run { both.push(wall) } else { one.push(wall) }
            }
        }
    }

    let with = both.percentile(0.5).expect("a sampled round");
    let without = one.percentile(0.5).expect("a sampled round");

    // Non-vacuity on what the run did rather than on what the fixture is. A
    // fixture assertion would be true by construction; this says the frame really
    // did hold two runs on the arm that claims to.
    frame.show_staged(true);
    frame.advance().expect("advance");
    let staged_files = frame
        .files()
        .iter()
        .filter(|change| change.origin == vigia_core::Origin::Staged)
        .count();
    assert!(
        staged_files > 0 && staged_files < frame.files().len(),
        "the fixture does not hold both runs, so the two arms are the same frame: \
         {staged_files} staged of {}",
        frame.files().len()
    );

    println!(
        "staged run: frame p50 {with:?} with both runs, {without:?} with one, over \
         {FILES} files and {LINES} lines"
    );
}

/// I9 with the note box open on the fifty-notes screen and its entrance
/// running: every note's rows, the box's rows under one line, and the effect
/// over the box's cells on every frame, which is the frame spec §11.2 B21
/// names as the dearest the box adds. The entrance is re-armed the moment it
/// ends, so no timed frame draws the box still.
#[test]
fn a_frame_with_the_box_open_and_its_entrance_running_holds_the_frame_budget() {
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();

    let scratch = Scratch::large_diff("notes-box-open", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let mut history = History::new();
    let screen = layout_of(&app, NOTED_PANE, FILES);
    let theme = Theme::default();
    let mut buf = Buffer::empty(NOTED_PANE);

    app.apply(
        Action::Scroll(isize::try_from(LINES + 2).expect("a sane depth")),
        &mut frame,
        screen.diff,
    )
    .expect("scroll to the working-tree side");
    let notes: Vec<Note> = {
        let (_, diff) = frame.diff(0).expect("diff");
        diff.rows_on(Side::New)
            .iter()
            .take(50)
            .enumerate()
            .map(|(i, (line, text))| Note {
                id: format!("n{i}"),
                path: diff.path.clone(),
                side: Side::New,
                line: *line,
                text: (*text).to_owned(),
                first: None,
                body: "the reader's words, one row each".to_owned(),
                status: Status::Open,
                reply: None,
                written: std::time::SystemTime::now(),
            })
            .collect()
    };
    app.set_notes(notes);

    // The box, open on the first line of the timed screen, holding four rows of
    // text so it draws at its cap.
    let view = app
        .view(&mut frame, &mut highlighter, &history, screen)
        .expect("view");
    let offset = view
        .rows
        .iter()
        .position(|row| matches!(row, Row::Line { .. }))
        .expect("a content row on the timed screen");
    let (anchor, existing) =
        opening(&view, offset, offset, app.notes()).expect("a line to open on");
    app.open_box(anchor, existing.as_ref());
    for c in "the settle margin is two seconds and the walk waits it out before it reads the height again, which is what keeps the burst off the frame; the wait is the frame's to own and the wake at its end is the one that reads, so nothing here polls and nothing here reads twice".chars() {
        app.box_edit(Input {
            key: Key::Char(c),
            ctrl: false,
            alt: false,
            shift: false,
        });
    }
    assert!(app.box_open());

    let mut entrance = box_entrance(&theme);
    // A cell rather than a counter, because the sampler outlives the reader.
    let processed = std::cell::Cell::new(0usize);
    let mut edits = 0usize;
    let mut next_frame =
        |frame: &mut Frame, app: &mut App, highlighter: &mut Highlighter, history: &mut History| {
            scratch.edit_line(
                EDITED_PATH,
                0,
                &format!("fn edited_{edits}() {{ let value = {edits}; }}"),
            );
            edits += 1;
            time_cpu(|| {
                sample(history, scratch.root(), EDITED_PATH);
                frame.advance().expect("advance");
                app.sample_memory();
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
                let view = app.view(frame, highlighter, history, screen).expect("view");
                let laid = regions(NOTED_PANE, &chrome, &view);
                render(
                    &mut buf,
                    NOTED_PANE,
                    &view,
                    &theme,
                    Glyphs::default(),
                    &chrome,
                );
                if let Some(over) = box_cells(&laid, &view) {
                    entrance.process(ARRIVING_FRAME.into(), &mut buf, over);
                    processed.update(|v| v + 1);
                }
                if entrance.done() {
                    entrance = box_entrance(&theme);
                }
            })
        };

    for _ in 0..WARMUP_FRAMES {
        next_frame(&mut frame, &mut app, &mut highlighter, &mut history);
    }
    let mut frames = Samples::new(SAMPLED_FRAMES);
    for _ in 0..SAMPLED_FRAMES {
        frames.push(next_frame(&mut frame, &mut app, &mut highlighter, &mut history).0);
    }

    // Non-vacuity: the box was on every timed screen at its cap, and the
    // entrance ran over it on every one.
    let view = app
        .view(&mut frame, &mut highlighter, &history, screen)
        .expect("view");
    let boxed = view
        .rows
        .iter()
        .filter(|row| matches!(row, Row::Box { .. }))
        .count();
    assert_eq!(
        boxed,
        BOX_ROWS + 2,
        "the timed screen drew {boxed} box rows rather than the box at its cap"
    );
    assert!(
        (23..=31).contains(&view.notes.marked.len()),
        "{} lines carry a mark on the timed screen, against the 27 this budget          was measured with, so the box was not timed over the same screen",
        view.notes.marked.len()
    );
    assert_eq!(
        processed.get(),
        WARMUP_FRAMES + SAMPLED_FRAMES,
        "the entrance ran on {} of the frames, so some timed frame drew the box still",
        processed.get()
    );

    println!(
        "the box open with its entrance running: frame p50 {:?} over {FILES} files and {LINES} lines on an {}x{} pane",
        frames.percentile(0.5).expect("a sampled frame"),
        NOTED_PANE.width,
        NOTED_PANE.height
    );
    holds_p99(
        "I9: a frame with the note box open and its entrance running over fifty notes",
        budget(I9_FRAME),
        &frames,
        String::new,
        || next_frame(&mut frame, &mut app, &mut highlighter, &mut history),
    );
}

/// I9 with every note's answer quoting code: the wrap, the run building and the
/// painting of a quoted block, on the frame path, in steady state.
///
/// Interleaved against the same answers written as prose, so a loaded machine
/// moves both arms and the number that matters is what the quoting costs over
/// the path that already shipped. The parse itself is not in here and cannot be:
/// it follows the agent's write, and `a_quoted_block_is_parsed_once_however_many
/// _frames_draw_it` is what holds that. What I9 gates is the steady frame, which
/// is what this times.
#[test]
fn a_frame_whose_answers_quote_code_holds_the_frame_budget() {
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();

    let scratch = Scratch::large_diff("notes-quoted", FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let mut history = History::new();
    let screen = layout_of(&app, NOTED_PANE, FILES);
    let theme = Theme::default();
    let mut buf = Buffer::empty(NOTED_PANE);

    app.apply(
        Action::Scroll(isize::try_from(LINES + 2).expect("a sane depth")),
        &mut frame,
        screen.diff,
    )
    .expect("scroll to the working-tree side");

    // The same bytes twice: once fenced, once as the words they would have been.
    const BLOCK: &str = "let margin = margin.saturating_mul(2);\n\
                         if margin > CEILING {\n\
                         \x20   return Err(Error::TooWide { margin });\n\
                         }";
    let answer = |fenced: bool| {
        if fenced {
            format!(
                "swapped it for `saturating_mul`:\n```rust\n{BLOCK}\n```\nthe caller is unchanged"
            )
        } else {
            format!("swapped it for saturating_mul:\n{BLOCK}\nthe caller is unchanged")
        }
    };

    let mut notes = |fenced: bool| -> Vec<Note> {
        let (_, diff) = frame.diff(0).expect("diff");
        diff.rows_on(Side::New)
            .iter()
            .take(20)
            .enumerate()
            .map(|(i, (line, text))| Note {
                id: format!("q{i}"),
                path: diff.path.clone(),
                side: Side::New,
                line: *line,
                text: (*text).to_owned(),
                first: None,
                body: "the reader's words".to_owned(),
                status: Status::Seen,
                reply: Some(answer(fenced)),
                written: std::time::SystemTime::now(),
            })
            .collect()
    };
    let (quoted, plain) = (notes(true), notes(false));
    assert_eq!(
        quoted.len(),
        20,
        "the first file's diff has fewer than twenty lines"
    );

    // One highlighter per arm, which is what makes this time the steady frame it
    // claims to. A quote lives in the highlighter and is swept by any pass that
    // does not ask for it, so a single one alternating between the two note sets
    // drops all twenty blocks on every prose frame and the fenced arm pays twenty
    // parses a sample. Measured that way it read 16.09ms p50 against 12.47ms,
    // which is the parse this cache exists to pay once per write.
    let mut warm = Highlighter::eager();
    let mut edits = 0usize;
    let mut next_frame = |frame: &mut Frame,
                          app: &mut App,
                          cold: &mut Highlighter,
                          warm: &mut Highlighter,
                          history: &mut History,
                          fenced: bool| {
        scratch.edit_line(
            EDITED_PATH,
            0,
            &format!("fn edited_{edits}() {{ let value = {edits}; }}"),
        );
        edits += 1;
        app.set_notes(if fenced {
            quoted.clone()
        } else {
            plain.clone()
        });
        let held = if fenced { warm } else { cold };
        time_cpu(|| {
            sample(history, scratch.root(), EDITED_PATH);
            shell_frame(frame, app, held, history, &mut buf, &theme, screen);
        })
    };

    for _ in 0..WARMUP_FRAMES {
        for fenced in [true, false] {
            next_frame(
                &mut frame,
                &mut app,
                &mut highlighter,
                &mut warm,
                &mut history,
                fenced,
            );
        }
    }
    let (mut fenced_frames, mut prose_frames) =
        (Samples::new(SAMPLED_FRAMES), Samples::new(SAMPLED_FRAMES));
    for _ in 0..SAMPLED_FRAMES {
        for fenced in [true, false] {
            let (wall, _) = next_frame(
                &mut frame,
                &mut app,
                &mut highlighter,
                &mut warm,
                &mut history,
                fenced,
            );
            if fenced {
                fenced_frames.push(wall);
            } else {
                prose_frames.push(wall);
            }
        }
    }

    // Non-vacuity: the timed screen really did draw quoted code, in colour.
    app.set_notes(quoted.clone());
    let view = app
        .view(&mut frame, &mut warm, &history, screen)
        .expect("view");
    // A run the grammar never coloured is still a run, so this asks for a class
    // the grammar had to produce: a pane of blocks drawn plain would satisfy a
    // gate named for what quoting costs.
    let coloured = coloured_note_rows(&view);
    assert!(
        coloured >= 20,
        "{coloured} rows on the timed screen carry a class the grammar gave \
         them, so this gate timed a pane whose answers were not highlighted"
    );

    let fenced_p50 = fenced_frames.percentile(0.5).expect("a sampled frame");
    let prose_p50 = prose_frames.percentile(0.5).expect("a sampled frame");
    println!(
        "quoted: frame p50 {fenced_p50:?} with the answers fenced, {prose_p50:?} with \
         the same bytes as prose, over {FILES} files on an {}x{} pane",
        NOTED_PANE.width, NOTED_PANE.height
    );
    holds_p99(
        "I9: a frame whose answers quote code",
        budget(I9_FRAME),
        &fenced_frames,
        || format!("({prose_p50:?} p50 with the same bytes as prose)"),
        || {
            next_frame(
                &mut frame,
                &mut app,
                &mut highlighter,
                &mut warm,
                &mut history,
                true,
            )
        },
    );
}

/// Lines a long answer quotes, so its arrival is a parse the window bounds.
const ARRIVING_LINES: usize = 2_000;

/// What one pane pays on the frame a long fenced answer arrives, against the
/// same bytes as prose: the block is parsed as far as the rows the pane draws,
/// so every sample is an arrival, each answer differing from the last in a line
/// the window never reaches.
struct Arrival {
    /// The fenced and the prose arm, where the pane was timed.
    timed: Option<(Samples, Samples)>,
    /// Lines of the block one screen parsed, against the rows it has.
    parsed: u64,
    rows: usize,
    /// Rows of the timed screen carrying a class the grammar gave them.
    coloured: usize,
}

fn arrival_on(name: &str, pane: Rect, timed: bool) -> Arrival {
    let scratch = Scratch::large_diff(name, FILES, LINES);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);
    // Past the plain first frame, so a read with no warmup still parses.
    let mut app = App::past_first_paint();
    let mut highlighter = Highlighter::eager();
    let mut history = History::new();
    let screen = layout_of(&app, pane, FILES);
    let theme = Theme::default();
    let mut buf = Buffer::empty(pane);

    app.apply(
        Action::Scroll(isize::try_from(LINES + 2).expect("a sane depth")),
        &mut frame,
        screen.diff,
    )
    .expect("scroll to the working-tree side");

    let block = generated(ARRIVING_LINES, "quoted");
    let answer = |fenced: bool, sample: usize| {
        if fenced {
            format!("swapped it for this:\n```rust\n{block}// sample {sample}\n```")
        } else {
            format!("swapped it for this:\n{block}sample {sample}")
        }
    };
    let (_, diff) = frame.diff(0).expect("diff");
    let (line, text) = diff.rows_on(Side::New)[0];
    let (path, text) = (diff.path.clone(), text.to_owned());
    let note = |fenced: bool, sample: usize| {
        vec![Note {
            id: "arriving".to_owned(),
            path: path.clone(),
            side: Side::New,
            line,
            text: text.clone(),
            first: None,
            body: "the reader's words".to_owned(),
            status: Status::Seen,
            reply: Some(answer(fenced, sample)),
            written: std::time::SystemTime::now(),
        }]
    };

    let mut edits = 0usize;
    // One highlighter for both arms: every sample is a fresh digest, so nothing
    // an arm keeps could serve the other.
    let mut next_frame = |frame: &mut Frame,
                          app: &mut App,
                          highlighter: &mut Highlighter,
                          history: &mut History,
                          fenced: bool| {
        scratch.edit_line(
            EDITED_PATH,
            0,
            &format!("fn edited_{edits}() {{ let value = {edits}; }}"),
        );
        edits += 1;
        app.set_notes(note(fenced, edits));
        time_cpu(|| {
            sample(history, scratch.root(), EDITED_PATH);
            shell_frame(frame, app, highlighter, history, &mut buf, &theme, screen);
        })
    };

    let samples = timed.then(|| {
        for _ in 0..WARMUP_FRAMES {
            for fenced in [true, false] {
                next_frame(&mut frame, &mut app, &mut highlighter, &mut history, fenced);
            }
        }
        let (mut fenced_frames, mut prose_frames) =
            (Samples::new(SAMPLED_FRAMES), Samples::new(SAMPLED_FRAMES));
        for _ in 0..SAMPLED_FRAMES {
            for fenced in [true, false] {
                let (wall, _) =
                    next_frame(&mut frame, &mut app, &mut highlighter, &mut history, fenced);
                if fenced {
                    fenced_frames.push(wall);
                } else {
                    prose_frames.push(wall);
                }
            }
        }
        (fenced_frames, prose_frames)
    });

    // One more arrival, read rather than timed: what it parsed and what it drew.
    let before = highlighter.stats().quoted_lines;
    app.set_notes(note(true, usize::MAX));
    let view = app
        .view(&mut frame, &mut highlighter, &history, screen)
        .expect("view");
    let parsed = highlighter.stats().quoted_lines - before;
    let coloured = coloured_note_rows(&view);
    Arrival {
        timed: samples,
        parsed,
        rows: screen.diff,
        coloured,
    }
}

/// I9 on the frame a long fenced answer arrives, timed on the ordinary pane and
/// read on the tall one: on either, the block is parsed no further than the
/// rows drawn. The tall pane's window is a hundred-odd lines of grammar on top
/// of its frame, a first touch the spec leaves outside the steady budget, so it
/// is recorded rather than budgeted.
#[test]
fn arrival_holds_the_budget() {
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();

    let ordinary = arrival_on("notes-arriving", area(), true);
    let tall = arrival_on("notes-arriving-tall", NOTED_PANE, false);
    let (fenced, prose) = ordinary
        .timed
        .as_ref()
        .expect("the ordinary pane was timed");
    let prose_p50 = prose.percentile(0.5).expect("a sampled frame");
    println!(
        "arriving on the ordinary {}x{} pane: frame p50 {:?} with a {ARRIVING_LINES}-line \
         answer fenced, {prose_p50:?} with the same bytes as prose",
        area().width,
        area().height,
        fenced.percentile(0.5).expect("a sampled frame"),
    );

    for (name, arrival) in [("ordinary", &ordinary), ("tall", &tall)] {
        println!(
            "the {name} pane parsed {} lines of the block for {} rows",
            arrival.parsed, arrival.rows
        );
        // Every line of the block is a `fn`, so every parsed line drew a class.
        assert!(
            arrival.coloured as u64 >= arrival.parsed,
            "{} rows on the {name} pane carry a class the grammar gave them for {} \
             lines parsed, so this gate read a screen whose answer was not highlighted",
            arrival.coloured,
            arrival.parsed
        );
        assert!(
            arrival.parsed >= 1,
            "the arrival on the {name} pane parsed nothing, so the block drew plain"
        );
        assert!(
            arrival.parsed <= arrival.rows as u64,
            "the arrival on the {name} pane parsed {} lines of a {ARRIVING_LINES}-line \
             block for a {}-row body, so the parse follows the block rather than the window",
            arrival.parsed,
            arrival.rows
        );
    }

    holds_p99_rounds(
        "I9: the frame a long fenced answer arrives on",
        budget(I9_FRAME),
        fenced,
        || format!("(prose p50 {prose_p50:?})"),
        // A second round is a second rig, built whole.
        || {
            let (fenced, _) = arrival_on("notes-arriving-again", area(), true)
                .timed
                .expect("the pane was timed");
            (fenced, None)
        },
    );
}

/// I9 with a changed image's pictures on screen: a settled frame repaints the
/// built panels and decodes nothing. Spec §11.1.
#[test]
fn pictures_frame_budget() {
    pictures_frame(ProtocolType::Halfblocks);
}

/// The same with Kitty placeholders, after the one frame that sends the images.
#[test]
fn pictures_frame_kitty() {
    pictures_frame(ProtocolType::Kitty);
}

/// The frame that first draws Kitty pictures, at the largest size
/// measured, a 300x100 pane at a high-DPI 20x40 cell, costs what the same
/// frame costs in half-blocks: the image bytes go on the writer's lane, not
/// into the frame. Interleaved, best of three each, so a loaded machine moves
/// both, and failed only when the thread's CPU agrees with the wall.
#[test]
fn pictures_first_draw_large() {
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let draw = |protocol| {
        pictures_frame_at(
            protocol,
            "a/screen.png",
            support::screen_png(10),
            support::screen_png(200),
            Rect::new(0, 0, 300, 100),
            Some((20, 40)),
            false,
        )
    };
    // The round with the least thread CPU, so wall and CPU are one frame's.
    let best = |was: (Duration, Duration), now: (Duration, Duration)| {
        if now.1 < was.1 { now } else { was }
    };
    let (mut kitty, mut halfblocks) = (
        (Duration::MAX, Duration::MAX),
        (Duration::MAX, Duration::MAX),
    );
    let mut sent = 0;
    for _ in 0..3 {
        let (bytes, first) = draw(ProtocolType::Kitty);
        sent = bytes;
        kitty = best(kitty, first);
        halfblocks = best(halfblocks, draw(ProtocolType::Halfblocks).1);
    }
    let over = |kitty: Duration, halfblocks: Duration| {
        kitty.as_secs_f64() > halfblocks.as_secs_f64() * 1.5 + 0.002
    };
    eprintln!(
        "note: first draw, Kitty {kitty:?} with {sent} bytes of uploads, half-blocks {halfblocks:?}"
    );
    assert!(
        sent > 1_000_000,
        "the Kitty pictures sent {sent} bytes, so this prices nothing"
    );
    if over(kitty.0, halfblocks.0) && !over(kitty.1, halfblocks.1) {
        eprintln!(
            "note: first draw over on the wall, {:?} against {:?}, and not in thread CPU, {:?} against {:?}: the host",
            kitty.0, halfblocks.0, kitty.1, halfblocks.1
        );
        return;
    }
    assert!(
        !over(kitty.0, halfblocks.0),
        "the frame that first draws Kitty pictures took {kitty:?} against half-blocks' {halfblocks:?} \
         (wall, thread CPU), so the image bytes are back on the frame"
    );
}

/// The settled frames after the first draw, at the largest size measured, in
/// Kitty and in half-blocks, against I9.
#[test]
#[ignore = "scheduled budget"]
fn pictures_settled_large() {
    for protocol in [ProtocolType::Kitty, ProtocolType::Halfblocks] {
        pictures_frame_at(
            protocol,
            "a/screen.png",
            support::screen_png(10),
            support::screen_png(200),
            Rect::new(0, 0, 300, 100),
            Some((20, 40)),
            true,
        );
    }
}

/// The first-draw table: run by hand with `--ignored --nocapture`.
#[test]
#[ignore = "a measurement for the record, not a gate"]
fn first_draw_table() {
    for (width, height) in [(120, 40), (240, 80), (300, 100)] {
        for (protocol, cell) in [
            (ProtocolType::Kitty, (10, 20)),
            (ProtocolType::Kitty, (20, 40)),
            (ProtocolType::Halfblocks, (20, 40)),
        ] {
            let (sent, first) = pictures_frame_at(
                protocol,
                "a/screen.png",
                support::screen_png(10),
                support::screen_png(200),
                Rect::new(0, 0, width, height),
                Some(cell),
                false,
            );
            eprintln!(
                "table: {protocol:?} {width}x{height} pane, {}x{} cell, {sent} bytes sent, first draw {first:?}",
                cell.0, cell.1
            );
        }
    }
}

/// The same with Sixel, which writes each panel's sequence into its first cell
/// on every frame.
#[test]
fn pictures_frame_sixel() {
    pictures_frame(ProtocolType::Sixel);
}

/// The same with iTerm2 images, one per panel row.
#[test]
fn pictures_frame_iterm2() {
    pictures_frame(ProtocolType::Iterm2);
}

fn pictures_frame(protocol: ProtocolType) {
    pictures_frame_of(
        protocol,
        "a/screen.png",
        support::screen_png(10),
        support::screen_png(200),
    );
}

/// [`support::icon_svg`] at 1024x1024.
fn large_svg(seed: u8) -> String {
    support::icon_svg(seed).replace(r#"width="24" height="24""#, r#"width="1024" height="1024""#)
}

/// The same with a changed SVG's pictures on screen.
#[test]
fn pictures_frame_svg() {
    pictures_frame_of(
        ProtocolType::Halfblocks,
        "a/icon.svg",
        // Drawn at its own size, so large enough to fill the pane as a
        // screenshot would.
        large_svg(1).into_bytes(),
        large_svg(2).into_bytes(),
    );
}

/// The same with a changed PDF's pictures on screen.
#[cfg(feature = "pdf")]
#[test]
fn pictures_frame_pdf() {
    pictures_frame_of(
        ProtocolType::Halfblocks,
        "a/doc.pdf",
        support::pdf(&[(1024, 1024, &support::icon_ops(1))]),
        support::pdf(&[(1024, 1024, &support::icon_ops(200))]),
    );
}

/// The worker draws a page of 20 MB of content within its bound: priced by
/// its length, it renders small. Measured 2026-10-19 on macOS, release:
/// 0.29 to 0.51 seconds from 3 to 20 MB, the longest at 20.
#[cfg(feature = "pdf")]
#[test]
fn pdf_stream_bound() {
    use vigia::pictures::{Inks, Pictures};

    let mut ops = support::icon_ops(200);
    ops.push(b'\n');
    while ops.len() < 10_000 {
        ops.extend_from_slice(b"0.5 0.5 0.5 rg 1 1 3 3 re f\n");
    }
    let heavy = support::pdf_doc(&[(24, 24, &ops)], "", 2_000, &[], "");
    let scratch = Scratch::new("pdf-stream-bound");
    scratch.write("a.pdf", support::icon_pdf(1));
    scratch.commit_all("baseline");
    scratch.write("a.pdf", &heavy);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let pane = Rect::new(0, 0, 120, 40);
    let mut app = App::new();
    app.draw_pictures(true);
    let layout = layout_of(&app, pane, frame.files().len());
    let history = History::new();
    let mut highlighter = Highlighter::eager();
    let view = app
        .view(&mut frame, &mut highlighter, &history, layout)
        .expect("view");
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();
    // Each in a cache of its own, so each builds the page from nothing.
    let build = || {
        let mut pictures = Pictures::new(
            Inks {
                canvas: (0x0d, 0x11, 0x17),
                changed: (0xf8, 0x51, 0x49),
            },
            ratatui_image::picker::Picker::halfblocks(),
            Box::new(|| {}),
        );
        let mut rows = view.rows.clone();
        let began = Instant::now();
        pictures.attach(&mut rows, &[], &frame);
        assert!(
            pictures.settle(support::ceiling(Duration::from_secs(60))),
            "the picture was not built"
        );
        began.elapsed()
    };
    let round = || {
        let mut builds = Samples::new(PDF_STREAM_BUILDS);
        for _ in 0..PDF_STREAM_BUILDS {
            builds.push(build());
        }
        builds
    };
    let first = round();
    // The build runs on the worker, which this thread's CPU clock cannot see,
    // so a breach is retried once and never attributed.
    holds_p99_rounds(
        "the worker builds a page of 20 MB of content within its bound",
        budget(Duration::from_millis(600)),
        &first,
        String::new,
        || (round(), None),
    );
}

/// A screenshot under a PDF that takes half a second is built without waiting
/// for it. Measured 2026-12-23 on macOS, release: 0.065 seconds, and 0.6 when
/// it waited.
#[cfg(feature = "pdf")]
#[test]
fn picture_beside_slow() {
    use vigia::pictures::{Inks, Pictures};

    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let mut ops = support::icon_ops(200);
    ops.push(b'\n');
    while ops.len() < 10_000 {
        ops.extend_from_slice(b"0.5 0.5 0.5 rg 1 1 3 3 re f\n");
    }
    let scratch = Scratch::new("picture-beside-slow");
    let slow = |repeat| support::pdf_doc(&[(24, 24, &ops)], "", repeat, &[], "");
    scratch.write("a.pdf", slow(1_900));
    scratch.write("b.png", support::screen_png(1));
    scratch.commit_all("baseline");
    scratch.write("a.pdf", slow(2_000));
    scratch.write("b.png", support::screen_png(2));
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut app = App::new();
    app.draw_pictures(true);
    let layout = layout_of(&app, Rect::new(0, 0, 120, 90), frame.files().len());
    let view = app
        .view(
            &mut frame,
            &mut Highlighter::eager(),
            &History::new(),
            layout,
        )
        .expect("view");
    let key = |path: &str| {
        view.rows
            .iter()
            .find_map(|row| match row {
                Row::Sized { key, .. } if key.path == path => Some(key.clone()),
                _ => None,
            })
            .expect("both pictures are on screen")
    };
    let (slow, quick) = (key("a.pdf"), key("b.png"));
    let _timed = exclusively_timed();
    let ready = || {
        let mut pictures = Pictures::new(
            Inks {
                canvas: (0x0d, 0x11, 0x17),
                changed: (0xf8, 0x51, 0x49),
            },
            ratatui_image::picker::Picker::halfblocks(),
            Box::new(|| {}),
        );
        let mut rows = view.rows.clone();
        let began = Instant::now();
        let limit = support::ceiling(Duration::from_secs(60));
        while pictures.get(&quick).is_none() {
            assert!(began.elapsed() < limit, "the screenshot was not built");
            pictures.attach(&mut rows, &[], &frame);
            std::thread::sleep(Duration::from_millis(1));
        }
        let took = began.elapsed();
        assert!(
            pictures.get(&slow).is_none(),
            "the PDF was built first, so nothing was waited for"
        );
        // Its build ends here rather than beside the next one.
        pictures.attach(&mut [], &[], &frame);
        assert!(pictures.settle(limit), "the PDF's build never ended");
        took
    };
    let round = || {
        let mut waits = Samples::new(PDF_STREAM_BUILDS);
        for _ in 0..PDF_STREAM_BUILDS {
            waits.push(ready());
        }
        waits
    };
    let first = round();
    holds_p99_rounds(
        "a screenshot under a slow PDF is built beside it",
        budget(Duration::from_millis(200)),
        &first,
        String::new,
        || (round(), None),
    );
}

/// I9 for a page down onto a changed screenshot, whose picture that one frame
/// has to draw. It took 0.113 seconds when nothing was built ahead.
#[test]
fn near_picture_ready() {
    use vigia::pictures::{Inks, Pictures};

    let _timed = exclusively_timed();
    let scratch = Scratch::new("i9-near-ready");
    scratch.write("a.txt", "");
    scratch.write("m.png", support::screen_png(1));
    scratch.write("z.txt", "");
    scratch.commit_all("baseline");
    scratch.write("a.txt", support::numbered_lines(40));
    scratch.write("m.png", support::screen_png(2));
    scratch.write("z.txt", support::numbered_lines(200));
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let pane = Rect::new(0, 0, 120, 40);
    let mut paged = || {
        let mut app = App::new();
        app.draw_pictures(true);
        let layout = layout_of(&app, pane, frame.files().len());
        let (mut highlighter, history) = (Highlighter::eager(), History::new());
        let inks = Inks {
            canvas: (0x0d, 0x11, 0x17),
            changed: (0xf8, 0x51, 0x49),
        };
        let picker = ratatui_image::picker::Picker::halfblocks();
        let mut pictures = Pictures::new(inks, picker, Box::new(|| {}));
        let mut draw = |app: &mut App, pictures: &mut Pictures, frame: &mut Frame| {
            let view = app.view(frame, &mut highlighter, &history, layout);
            let mut view = view.expect("view");
            pictures.attach(&mut view.rows, &view.near, frame);
            view
        };
        draw(&mut app, &mut pictures, &mut frame);
        draw(&mut app, &mut pictures, &mut frame);
        assert!(pictures.settle(support::ceiling(Duration::from_secs(60))));
        app.apply(Action::Page(1), &mut frame, layout.diff)
            .expect("a page");
        let (view, wall, cpu) = timed_cpu(|| draw(&mut app, &mut pictures, &mut frame));
        let mut hung = view.rows.iter().filter_map(|row| match row {
            vigia::Row::Picture { ready, .. } => Some(ready.is_some()),
            _ => None,
        });
        assert!(hung.next().is_some_and(|ready| ready) && hung.all(|ready| ready));
        (wall, cpu)
    };
    paged();
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let mut pages = Samples::new(NEAR_PAGES);
    for _ in 0..NEAR_PAGES {
        pages.push(paged().0);
    }
    holds_p99(
        "I9: the page down that draws a picture built ahead",
        budget(I9_FRAME),
        &pages,
        String::new,
        &mut paged,
    );
}

/// Page downs timed, each in a pane of its own.
const NEAR_PAGES: usize = 20;

/// Builds of the 20 MB page timed per round.
#[cfg(feature = "pdf")]
const PDF_STREAM_BUILDS: usize = 3;

/// A PDF of about 16 MiB, the most the frame path reads: an image's worth of
/// bytes it skips, and a content stream that inflates to 15 MiB, which it
/// measures.
#[cfg(feature = "pdf")]
fn heaviest_pdf(seed: u8) -> Vec<u8> {
    let image_bytes: Vec<u8> = (0..15u32 << 20).map(|n| (n as u8) ^ seed).collect();
    let mut image = format!(
        "<< /Type /XObject /Subtype /Image /Width 2048 /Height 2048 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
        image_bytes.len()
    )
    .into_bytes();
    image.extend_from_slice(&image_bytes);
    image.extend_from_slice(b"\nendstream");
    let zeros = support::zlib_zeros(15 << 20);
    let mut content = format!(
        "<< /Filter /FlateDecode /Length {} >>\nstream\n",
        zeros.len()
    )
    .into_bytes();
    content.extend_from_slice(&zeros);
    content.extend_from_slice(b"\nendstream");
    support::pdf_doc(
        &[(24, 24, &support::icon_ops(seed))],
        "/XObject << /Im1 5 0 R >>",
        1,
        &[&image, &content],
        "",
    )
}

/// I9 while five PDFs of about 16 MiB each are changed on screen: the frame
/// that first sees them reads their headers alone, and no frame after it
/// reads them at all.
#[cfg(feature = "pdf")]
#[test]
fn pdf_frame_read() {
    use vigia::pictures::{Inks, Pictures};

    // From the start: writing 80 MiB of PDFs is the heaviest fixture here, and
    // it must not run beside another gate's timed region.
    let _timed = exclusively_timed();

    let scratch = Scratch::new("i9-pdf-read");
    for n in 0..5 {
        scratch.write(&format!("a/doc_{n}.pdf"), heaviest_pdf(n));
    }
    scratch.commit_all("baseline");
    for n in 0..5 {
        scratch.write(&format!("a/doc_{n}.pdf"), heaviest_pdf(n + 100));
    }
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let pane = Rect::new(0, 0, 120, 40);
    let mut app = App::new();
    app.draw_pictures(true);
    let mut highlighter = Highlighter::eager();
    let history = History::new();
    let theme = Theme::dark();
    let mut buf = Buffer::empty(pane);
    let mut pictures = Pictures::new(
        Inks {
            canvas: (0x0d, 0x11, 0x17),
            changed: (0xf8, 0x51, 0x49),
        },
        ratatui_image::picker::Picker::halfblocks(),
        Box::new(|| {}),
    );
    let screen_layout = layout_of(&app, pane, frame.files().len());
    let mut paint = |frame: &mut Frame, app: &mut App, highlighter: &mut Highlighter| {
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
        let mut view = app
            .view(frame, highlighter, &history, screen_layout)
            .expect("view");
        pictures.attach(&mut view.rows, &view.near, frame);
        render(&mut buf, pane, &view, &theme, Glyphs::default(), &chrome);
        view
    };
    // The first paint a reader sees, cold, in a pane of its own.
    let (sized, read, cold_wall, cold_cpu) = pdf_cold_paint(&scratch, pane);
    assert_eq!(
        sized, 5,
        "not every PDF drew a size line, so this would time less"
    );
    eprintln!(
        "note: the first frame with {sized} changed 16 MiB PDFs on screen took {cold_cpu:?} \
         of thread CPU, {cold_wall:?} on the wall, and read {read} bytes"
    );
    // What the CPU gate cannot see: a frame that waited on reading them whole.
    assert!(
        read < 1024 * 1024,
        "the first frame read {read} bytes of five 16 MiB PDFs, more than their headers"
    );
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    // Each is sized on the worker, so the frame that first sees them reads
    // only their headers. Gated on thread CPU: a fresh runner's disk and
    // scanner can hold the wall clock on files written a moment ago.
    assert!(
        cold_cpu < budget(I9_FRAME),
        "I9: the first frame with five changed 16 MiB PDFs on screen took {cold_cpu:?} \
         of thread CPU ({cold_wall:?} on the wall)"
    );
    let mut cold = || {
        let (sized, read, wall, cpu) = pdf_cold_paint(&scratch, pane);
        assert_eq!(
            sized, 5,
            "a fresh pane drew {sized} of five PDFs, so it would time less"
        );
        assert!(
            read < 1024 * 1024,
            "a fresh pane read {read} bytes of five PDFs"
        );
        (wall, cpu)
    };
    let mut colds = Samples::new(COLD_PDF_FRAMES);
    for _ in 0..COLD_PDF_FRAMES {
        colds.push(cold().0);
    }
    holds_p99(
        "I9: the first frame of a fresh pane with five changed 16 MiB PDFs on screen",
        budget(I9_FRAME),
        &colds,
        String::new,
        &mut cold,
    );
    // The long-lived pane only now, so its worker's builds run beside none of
    // the cold samples.
    paint(&mut frame, &mut app, &mut highlighter);
    // Read once more when they settle, as every file read inside the margin is.
    settle(&mut frame);
    let mut timed = |frame: &mut Frame, app: &mut App, highlighter: &mut Highlighter| {
        time_cpu(|| {
            paint(frame, app, highlighter);
        })
    };
    for _ in 0..WARMUP_FRAMES {
        timed(&mut frame, &mut app, &mut highlighter);
    }
    let mut frames = Samples::new(SAMPLED_FRAMES);
    for _ in 0..SAMPLED_FRAMES {
        frames.push(timed(&mut frame, &mut app, &mut highlighter).0);
    }
    eprintln!(
        "note: frames with five 16 MiB PDFs on screen p50 {:?}, p99 {:?}",
        frames.percentile(0.5),
        frames.percentile(0.99)
    );
    holds_p99(
        "I9 over half: a frame with five changed 16 MiB PDFs on screen, after the one that read them",
        budget(I9_FRAME / 2),
        &frames,
        || format!("({sized} PDFs sized on screen)"),
        || timed(&mut frame, &mut app, &mut highlighter),
    );
}

/// Cold frames timed after the first, each in a pane of its own.
#[cfg(feature = "pdf")]
const COLD_PDF_FRAMES: usize = 20;

/// The first frame of a fresh pane over `scratch`'s changed PDFs: how many drew
/// a size line, the bytes it read, and its wall and thread CPU time.
#[cfg(feature = "pdf")]
fn pdf_cold_paint(scratch: &Scratch, pane: Rect) -> (usize, u64, Duration, Duration) {
    use vigia::pictures::{Inks, Pictures};

    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut app = App::new();
    app.draw_pictures(true);
    let mut highlighter = Highlighter::eager();
    let history = History::new();
    let mut buf = Buffer::empty(pane);
    let mut pictures = Pictures::new(
        Inks {
            canvas: (0x0d, 0x11, 0x17),
            changed: (0xf8, 0x51, 0x49),
        },
        ratatui_image::picker::Picker::halfblocks(),
        Box::new(|| {}),
    );
    let screen_layout = layout_of(&app, pane, frame.files().len());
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
    let (view, wall, cpu) = timed_cpu(|| {
        let mut view = app
            .view(&mut frame, &mut highlighter, &history, screen_layout)
            .expect("view");
        pictures.attach(&mut view.rows, &view.near, &frame);
        render(
            &mut buf,
            pane,
            &view,
            &Theme::dark(),
            Glyphs::default(),
            &chrome,
        );
        view
    });
    let sized = view
        .rows
        .iter()
        .filter(|row| matches!(row, Row::Sized { .. }))
        .count();
    // Nothing on screen, so the worker skips what it has queued; its job in
    // flight finishes here rather than beside the next timed frame.
    pictures.attach(&mut [], &[], &frame);
    assert!(
        pictures.settle(support::ceiling(Duration::from_secs(60))),
        "a fresh pane's worker did not finish"
    );
    let stats = frame.stats();
    (
        sized,
        stats.bytes + stats.measured_bytes + stats.paired_bytes,
        wall,
        cpu,
    )
}

fn pictures_frame_of(protocol: ProtocolType, path: &str, old: Vec<u8>, new: Vec<u8>) {
    pictures_frame_at(
        protocol,
        path,
        old,
        new,
        Rect::new(0, 0, 120, 40),
        None,
        true,
    );
}

/// [`pictures_frame_of`] on a pane of `pane`, at `cell` pixels a cell, or the
/// picker's own, its settled frames gated only when `settled`. The bytes the
/// first frame's uploads carry and that frame's wall and thread time.
fn pictures_frame_at(
    protocol: ProtocolType,
    path: &str,
    old: Vec<u8>,
    new: Vec<u8>,
    pane: Rect,
    cell: Option<vigia::pictures::Cell>,
    settled: bool,
) -> (usize, (Duration, Duration)) {
    use vigia::pictures::{self, Inks, Pictures};

    let scratch = Scratch::new(&format!("i9-pictures-{protocol:?}"));
    scratch.write(path, &old);
    for file in 0..20 {
        scratch.write(&format!("b/file_{file}.rs"), support::numbered_lines(200));
    }
    scratch.commit_all("baseline");
    scratch.write(path, &new);
    for file in 0..20 {
        scratch.edit_line(&format!("b/file_{file}.rs"), 5, "fn changed() {}");
    }
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    settle(&mut frame);

    let mut app = App::new();
    app.draw_pictures(true);
    let mut highlighter = Highlighter::eager();
    let history = History::new();
    let theme = Theme::dark();
    let mut buf = Buffer::empty(pane);
    let mut pictures = Pictures::new(
        Inks {
            canvas: (0x0d, 0x11, 0x17),
            changed: (0xf8, 0x51, 0x49),
        },
        {
            let mut picker = ratatui_image::picker::Picker::halfblocks();
            picker.set_protocol_type(protocol);
            cell.map_or(picker.clone(), |cell| pictures::picker_at(&picker, cell))
        },
        Box::new(|| {}),
    );
    let screen_layout = layout_of(&app, pane, frame.files().len());
    let sent = std::cell::Cell::new(0);
    let mut paint = |frame: &mut Frame,
                     app: &mut App,
                     highlighter: &mut Highlighter,
                     pictures: &mut Pictures| {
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
        let mut view = app
            .view(frame, highlighter, &history, screen_layout)
            .expect("view");
        pictures.attach(&mut view.rows, &view.near, frame);
        // What the shell's writer does with an upload, here at once: a Kitty
        // picture draws once the terminal holds it.
        let uploads = pictures.written_at_once();
        if !uploads.is_empty() {
            sent.set(
                sent.get()
                    + uploads
                        .iter()
                        .map(|upload| upload.data.len())
                        .sum::<usize>(),
            );
            pictures.attach(&mut view.rows, &view.near, frame);
        }
        render(&mut buf, pane, &view, &theme, Glyphs::default(), &chrome);
        view
    };
    paint(&mut frame, &mut app, &mut highlighter, &mut pictures);
    let building = Instant::now();
    assert!(
        pictures.settle(support::ceiling(Duration::from_secs(120))),
        "the pictures were not built"
    );
    eprintln!(
        "note: three pictures of a 1170x2532 pair built in {:?}, off the paint",
        building.elapsed()
    );
    // The frame that first draws them, once their uploads are written.
    let (view, first) = {
        // Alone on the machine, so a parallel test's work is not counted in
        // it.
        let _timed = exclusively_timed();
        let (view, wall, cpu) =
            timed_cpu(|| paint(&mut frame, &mut app, &mut highlighter, &mut pictures));
        (view, (wall, cpu))
    };
    eprintln!(
        "note: the first frame to draw them on a {}x{} pane took {:?}, {:?} of thread CPU, its uploads {} bytes",
        pane.width,
        pane.height,
        first.0,
        first.1,
        sent.get()
    );
    let built = view
        .rows
        .iter()
        .filter(|row| matches!(row, Row::Picture { ready: Some(_), .. }))
        .count();
    assert!(
        built > 10,
        "{built} rows of built pictures are on screen, so this would time a frame \
         without them"
    );

    let decoded = pictures.decodes();
    let mut timed = |frame: &mut Frame,
                     app: &mut App,
                     highlighter: &mut Highlighter,
                     pictures: &mut Pictures| {
        time_cpu(|| {
            paint(frame, app, highlighter, pictures);
        })
    };
    for _ in 0..WARMUP_FRAMES {
        timed(&mut frame, &mut app, &mut highlighter, &mut pictures);
    }
    assert_eq!(
        pictures.decodes(),
        decoded,
        "a settled frame decoded a picture again"
    );
    assert_eq!(
        pictures::decodes_off_worker(),
        0,
        "a picture was decoded on the thread that paints"
    );

    if !settled || !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return (sent.get(), first);
    }
    let _timed = exclusively_timed();
    let mut frames = Samples::new(SAMPLED_FRAMES);
    for _ in 0..SAMPLED_FRAMES {
        frames.push(timed(&mut frame, &mut app, &mut highlighter, &mut pictures).0);
    }
    eprintln!(
        "note: {protocol:?} frames p50 {:?}, p99 {:?}",
        frames.percentile(0.5),
        frames.percentile(0.99)
    );
    holds_p99(
        &format!(
            "I9: a settled frame repainting a changed image's three pictures in {protocol:?} \
             on a {}x{} pane",
            pane.width, pane.height
        ),
        budget(I9_FRAME),
        &frames,
        || format!("({built} picture rows on screen)"),
        || timed(&mut frame, &mut app, &mut highlighter, &mut pictures),
    );
    (sent.get(), first)
}

/// Linked worktrees beside the main one in [`arming_frame_wait`].
const ARMING_TREES: [usize; 2] = [12, 50];

/// How long the frame side keeps asking after the first arm, so the arms and
/// relists that follow it are inside the window.
const ARMING_TAIL: Duration = Duration::from_millis(1_500);

/// I9 while the other worktrees arm and are counted: what a frame asks `Others`
/// for waits behind no watch being changed and no count, and no watch is
/// changed under its lock.
#[test]
fn arming_frame_wait() {
    // Below launchd's 256, notify refuses most of the roots this arms.
    vigia::limits::raise_open_files();
    let timed = absolute_gates_apply("cargo test --release -p vigia --test budgets");
    for trees in ARMING_TREES {
        let scratch = Scratch::new(&format!("budget-arming-{trees}"));
        scratch.write("a.txt", "x\n");
        scratch.commit_all("first");
        for at in 0..trees {
            let name = format!("tree{at}");
            scratch.git(&["worktree", "add", "-q", "-b", &name, &name]);
        }
        let scratch = scratch.settled();
        let worktree = scratch.worktree();
        let before = Others::watched_under_lock();
        let _timed = exclusively_timed();
        let state = scratch.root().join(".state");
        let others = Others::start(
            worktree.workdir(),
            worktree.common_dir(),
            Some(state),
            |_| false,
            || {},
        );
        // Shown, so the session registries are armed and the worktrees counted.
        others.show(true);
        // The two longest: one preemption of this thread is not the lock.
        let mut longest = [Duration::ZERO; 2];
        let mut armed_at = None;
        let started = Instant::now();
        loop {
            let now = Instant::now();
            let asked = time(|| {
                std::hint::black_box((
                    others.any(),
                    others.cells(now),
                    others.due(now),
                    others.agents(worktree.workdir()),
                    others.tally(others.own_key()),
                    others.tally_reads(),
                    others.focus(Some(others.own_key())),
                    others.files(),
                ));
            });
            if asked > longest[0] {
                longest = [asked, longest[0]];
            } else if asked > longest[1] {
                longest[1] = asked;
            }
            if armed_at.is_none() && others.arms() > 0 {
                armed_at = Some(Instant::now());
            }
            if armed_at.is_some_and(|at| at.elapsed() > ARMING_TAIL) && others.tally_reads() > 0 {
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "{trees} worktrees never armed"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            Others::watched_under_lock(),
            before,
            "{trees} worktrees: a watch was changed while a lock a frame takes was held"
        );
        assert!(
            !timed || longest[1] <= budget(I9_FRAME),
            "{trees} worktrees: a frame's calls into Others waited {:?} twice while they armed, \
             against I9's {I9_FRAME:?}",
            longest[1]
        );
    }
}

/// A file far past the worker's threshold: every line rewritten costs a diff
/// several times I9's budget.
const HUGE_LINES: usize = 50_000;
const HUGE_FRAMES: usize = 40;

fn huge_body(tag: usize) -> String {
    (0..HUGE_LINES)
        .map(|n| format!("    let value_{n} = compute_{tag}({n}, \"x{n}\");\n"))
        .collect()
}

/// A burst that rewrites one large file before every frame. The frame that
/// asks, the ones that draw the old diff and the one the new diff lands on are
/// all inside the budget.
#[test]
fn large_rewrite_budget() {
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();
    let scratch = Scratch::new("shell-i9-large");
    scratch.write("huge.rs", huge_body(0));
    scratch.commit_all("base");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let (tx, wakes) = std::sync::mpsc::channel();
    frame.hand_to(vigia::rediff_in(scratch.root().to_path_buf(), move || {
        let _ = tx.send(());
    }));
    let mut app = App::past_first_paint();
    let mut highlighter = Highlighter::eager();
    let mut history = History::new();
    let screen = layout(&app, 1);
    let theme = Theme::default();
    let mut buf = Buffer::empty(area());

    let (mut round, mut landings) = (0, 0);
    // The writes are the agent's, so they are outside the clock.
    let mut next = |samples: &mut Samples, cpu: &mut Samples| {
        round += 1;
        scratch.write("huge.rs", huge_body(round));
        let computed = frame.stats().computed;
        let mut timed = |frame: &mut Frame, history: &mut History| {
            let (wall, spent) = time_cpu(|| {
                sample(history, scratch.root(), "huge.rs");
                shell_frame(
                    frame,
                    &mut app,
                    &mut highlighter,
                    history,
                    &mut buf,
                    &theme,
                    screen,
                );
            });
            samples.push(wall);
            cpu.push(spent);
        };
        timed(&mut frame, &mut history);
        // Every other rewrite is left to land, and the rest overtake it. A wake
        // may be an overtaken answer's, whose paint asks again.
        while round % 2 == 0 && frame.stats().computed == computed {
            wakes
                .recv_timeout(Duration::from_secs(30))
                .expect("the diff never landed");
            timed(&mut frame, &mut history);
        }
        landings += frame.stats().computed - computed;
    };
    let mut rounds = || {
        let (mut wall, mut cpu) = (Samples::new(HUGE_FRAMES * 4), Samples::new(HUGE_FRAMES * 4));
        for _ in 0..HUGE_FRAMES {
            next(&mut wall, &mut cpu);
        }
        (wall, cpu)
    };
    // The grammar and the first diff, which are not a steady frame's.
    drop(rounds());
    let (first, _) = rounds();
    holds_p99_rounds(
        &format!("I9: a burst that rewrites every line of a {HUGE_LINES}-line file"),
        budget(I9_FRAME),
        &first,
        || format!("({} samples)", first.len()),
        || {
            let (wall, cpu) = rounds();
            (wall, Some(cpu))
        },
    );

    // The same rewrite on the frame, or the gate above held nothing.
    let mut bare = worktree.frame();
    bare.advance().expect("advance");
    let here = time(|| {
        bare.diff(0).expect("diff");
    });
    assert!(
        here > I9_FRAME,
        "diffing the file takes {here:?} on this machine, so the worker was not \
         needed for the budget to hold"
    );
    assert!(
        landings > 0,
        "no diff ever landed, so every frame drew nothing"
    );
}

/// The sizes [`same_length_budget`] rewrites a file at, in lines, and the
/// rewrites at each.
const SAME_LENGTH: [(usize, usize); 2] = [(100_000, 12), (1_000_000, 8)];

/// A file rewritten at the length the index holds, before every other frame:
/// whether it changed takes reading it whole, and no frame waits for that.
#[test]
fn same_length_budget() {
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();
    for (lines, rewrites) in SAME_LENGTH {
        let scratch = Scratch::new(&format!("shell-i9-same-{lines}"));
        let mut body: Vec<u8> = (0..lines)
            .flat_map(|n| format!("    let value_{n:07} = compute({n:07});\n").into_bytes())
            .collect();
        scratch.write("huge.rs", &body);
        scratch.commit_all("base");
        scratch.wait_settled();
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        let (tx, wakes) = std::sync::mpsc::channel();
        frame.hand_to(vigia::rediff_in(scratch.root().to_path_buf(), move || {
            let _ = tx.send(());
        }));
        let mut app = App::past_first_paint();
        let mut highlighter = Highlighter::eager();
        let history = History::new();
        let screen = layout(&app, 1);
        let theme = Theme::default();
        let mut buf = Buffer::empty(area());
        // Capitals, so no rewrite is the committed body.
        let mut mark = b'A';
        let mut rounds = |rewrites: usize| {
            let (mut wall, mut cpu) = (Samples::new(4096), Samples::new(4096));
            for _ in 0..rewrites {
                mark = if mark == b'Z' { b'A' } else { mark + 1 };
                body[8] = mark;
                scratch.write("huge.rs", &body);
                let written = Instant::now();
                loop {
                    assert!(
                        written.elapsed() < Duration::from_secs(60),
                        "{lines} lines: the diff never landed"
                    );
                    let (took, spent) = time_cpu(|| {
                        shell_frame(
                            &mut frame,
                            &mut app,
                            &mut highlighter,
                            &history,
                            &mut buf,
                            &theme,
                            screen,
                        );
                    });
                    wall.push(took);
                    cpu.push(spent);
                    assert_eq!(frame.files().len(), 1, "{lines} lines: the edit was missed");
                    let drawn = frame.diff(0).expect("diff").1.freshness;
                    // Long enough for the read that says whether it changed.
                    let quiet = wakes.recv_timeout(Duration::from_millis(300)).is_err();
                    if quiet && drawn == vigia_core::Freshness::Current {
                        break;
                    }
                }
            }
            (wall, cpu)
        };
        // The grammar and the first diff, which are not a steady frame's.
        drop(rounds(2));
        let (first, _) = rounds(rewrites);
        holds_p99_rounds(
            &format!("I9: a {lines}-line file rewritten at one length"),
            budget(I9_FRAME),
            &first,
            || format!("({} samples)", first.len()),
            || {
                let (wall, cpu) = rounds(rewrites);
                (wall, Some(cpu))
            },
        );
        // A walk that reads the file spends no time on this thread, so the clock
        // above can take it for a busy machine.
        let read = frame.stats().compared;
        assert!(
            read >= rewrites as u64,
            "{lines} lines: the worker read {read} of {rewrites} versions, so the walk read them"
        );
    }
}

/// Changed images [`image_count_budget`] opens on, and their bytes past the
/// header.
const MANY_IMAGES: [(usize, usize); 2] = [(1000, 100_000), (100, 2_000_000)];

/// The first count of many changed images reads the first bytes of each and no
/// more, so opening on them stays inside the budget of a first paint.
#[test]
fn image_count_budget() {
    let timed = absolute_gates_apply("cargo test --release -p vigia --test budgets");
    let _timed = exclusively_timed();
    for (images, bytes) in MANY_IMAGES {
        let images = if timed { images } else { 40 };
        let scratch = Scratch::new(&format!("shell-images-{bytes}"));
        let write = |seed: u8| {
            for n in 0..images {
                // Not compressible, as an image is not.
                let mut state = (n as u64 + 1) * (u64::from(seed) * 7919 + 1);
                let mut image = support::png(60 + u32::from(seed), 40, seed);
                image.extend((0..bytes / 8).flat_map(|_| {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    state.to_le_bytes()
                }));
                scratch.write(&format!("img/{n:04}.png"), image);
            }
        };
        write(1);
        scratch.commit_all("base");
        write(2);
        let worktree = scratch.worktree();
        let mut best = Duration::MAX;
        for _ in 0..5 {
            let mut frame = worktree.frame();
            frame.hand_to(vigia::rediff_in(scratch.root().to_path_buf(), || {}));
            vigia::arm_frame(&mut frame, &vigia::Config::default());
            frame.advance().expect("advance");
            frame.open_window().expect("open");
            let counted = time(|| {
                frame.height(|_, _| 1).expect("height");
            });
            frame.close_window();
            best = best.min(counted);
            let read = frame.stats().measured_bytes;
            assert!(
                read <= (images * 8192) as u64,
                "{images} images of {bytes} bytes: the count read {read} bytes on the paint"
            );
        }
        eprintln!("{images} images of {bytes} bytes: first count {best:?}");
        if timed {
            assert!(
                best <= budget(I7_STARTUP),
                "{images} images of {bytes} bytes: the first count took {best:?} of I7's {I7_STARTUP:?}"
            );
        }
    }
}

/// What a first paint may take.
const I7_STARTUP: Duration = Duration::from_millis(50);

/// Lines of the file [`wrapped_scroll_budget`] scrolls, one in seven of which
/// takes several rows.
const WRAPPED_LINES: usize = 200_000;

/// A wrapped scroll through a large file among a hundred others, both ways and
/// several rows at once, with the pane resized as it goes: every frame counts
/// the whole diff's rows at its width.
#[test]
fn wrapped_scroll_budget() {
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();
    let scratch = Scratch::large_diff("shell-i9-wrapped", FILES, LINES);
    let long = "word ".repeat(30);
    let lines: String = (0..WRAPPED_LINES)
        .map(|n| format!("let v{n} = \"{}\";\n", if n % 7 == 3 { &long } else { "" }))
        .collect();
    // Plain text: a jump into the middle of a hunk colours it from its first line,
    // which is not what this times.
    scratch.write("src/huge.txt", lines);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    vigia::arm_frame(&mut frame, &vigia::Config::default());
    settle(&mut frame);
    let mut app = App::past_first_paint();
    let mut highlighter = Highlighter::eager();
    let history = History::new();
    let theme = Theme::default();
    let files = frame.files().len();
    let height = body(&app, files);
    app.apply(Action::ToggleWrap, &mut frame, height)
        .expect("wrap");

    let mut at = 0usize;
    let mut next = || {
        at += 1;
        // Each width is one the last frames were not laid out at.
        let pane = Rect {
            width: area().width - (at / 25 % 9) as u16,
            ..area()
        };
        let mut buf = Buffer::empty(pane);
        let screen = layout_of(&app, pane, files);
        let step = match at % 50 {
            0 => Action::DiffTo(vigia::TRACK_SCALE / 97 * (at / 50 % 97) as u32),
            1..=30 => Action::Scroll(1),
            31..=40 => Action::Scroll(-7),
            _ => Action::Page(1),
        };
        time_cpu(|| {
            app.apply(step, &mut frame, height).expect("step");
            frame_body(
                &mut frame,
                &mut app,
                &mut highlighter,
                &history,
                &mut buf,
                &theme,
                screen,
            );
        })
    };
    for _ in 0..WARMUP_FRAMES {
        next();
    }
    let mut first = Samples::new(SAMPLED_FRAMES);
    for _ in 0..SAMPLED_FRAMES {
        first.push(next().0);
    }
    holds_p99(
        "I9: a wrapped scroll over 250,000 rows",
        budget(I9_FRAME),
        &first,
        || format!("({} samples)", first.len()),
        next,
    );
}

/// Lines of the source file [`source_jump_budget`] jumps in, all of them new.
const JUMPED_LINES: usize = 100_000;

/// Landings [`source_jump_budget`] times, each about a thousand lines parsed.
const LANDINGS: usize = 12;

/// A jump anywhere in a large new source file, as a press or a drag on its bar
/// makes, then the frames that take what the thread parsed towards it.
#[test]
fn source_jump_budget() {
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();
    let scratch = Scratch::large_diff("shell-i9-jump", 1, 4);
    let lines: String = (0..JUMPED_LINES)
        .map(|n| format!("    let v{n} = compute({n}, \"text {n}\"); // note {n}\n"))
        .collect();
    scratch.write("src/a_large.rs", lines);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let (diffed, _diffs) = std::sync::mpsc::channel();
    frame.hand_to(vigia::rediff_in(scratch.root().to_path_buf(), move || {
        let _ = diffed.send(());
    }));
    settle(&mut frame);
    let mut app = App::past_first_paint();
    let mut highlighter = Highlighter::new();
    let warmed = highlighter
        .warm_ahead(
            scratch.root().to_path_buf(),
            vec!["src/a_large.rs".to_owned()],
            None,
        )
        .join()
        .expect("the warmer");
    assert_eq!(warmed.warmed, 1, "the grammar has to be compiled");
    let history = History::new();
    let theme = Theme::default();
    let screen = layout(&app, frame.files().len());

    // One frame as the shell makes it, what it hands off included. Beside its
    // times: how many of its lines are there, how many have colours, and the
    // lines parsed so far.
    let (tx, landed) = std::sync::mpsc::channel();
    let mut buf = Buffer::empty(area());
    let mut draw = |to: Option<u32>| {
        let (view, wall, cpu) = timed_cpu(|| {
            if let Some(to) = to {
                app.apply(Action::DiffTo(to), &mut frame, screen.diff)
                    .expect("jump");
            }
            let view = frame_body(
                &mut frame,
                &mut app,
                &mut highlighter,
                &history,
                &mut buf,
                &theme,
                screen,
            );
            let tx = tx.clone();
            highlighter.parse_ahead(Box::new(move || {
                let _ = tx.send(());
            }));
            view
        });
        let lines = view.rows.iter().filter_map(|row| match row {
            Row::Line { spans, .. } => Some(spans),
            _ => None,
        });
        let coloured = lines
            .clone()
            .filter(|spans| spans.iter().any(|span| span.class != Class::Plain))
            .count();
        let parsed = highlighter.stats().lines;
        ((wall, cpu), lines.count(), coloured, parsed)
    };

    // The first frame lays the bar out, so only later ones can jump along it.
    draw(None);
    let mut at = 0;
    let mut jump = || {
        at += 1;
        // All but the first few of a hundred places down the file.
        let (took, lines, ..) = draw(Some(vigia::TRACK_SCALE / 100 * (at * 37 % 90 + 10)));
        assert_eq!(lines, screen.diff, "jump {at} drew a part of the screen");
        took
    };
    for _ in 0..WARMUP_FRAMES {
        jump();
    }
    let mut first = Samples::new(SAMPLED_FRAMES);
    for _ in 0..SAMPLED_FRAMES {
        first.push(jump().0);
    }
    let claim = "I9: a jump in a source file of 100,000 new lines";
    holds_p99(claim, budget(I9_FRAME), &first, String::new, jump);

    let (_, _, coloured, mut parsed) = draw(Some(vigia::TRACK_SCALE / 100 * 97));
    assert_eq!(coloured, 0, "nothing can have parsed that far yet");
    let mut land = || {
        // The jumps above took some runs without waiting for their wake, so a
        // wake can be for one already taken.
        loop {
            landed.recv().expect("a run lands");
            let (took, _, _, now) = draw(None);
            if now > parsed {
                parsed = now;
                return took;
            }
        }
    };
    let mut first = Samples::new(LANDINGS);
    for _ in 0..LANDINGS {
        first.push(land().0);
    }
    let claim = "I9: a frame that takes a thousand parsed lines";
    holds_p99(claim, budget(I9_FRAME), &first, String::new, land);

    // And the colours were on their way: a place already passed has them at once.
    let (_, lines, coloured, _) = draw(Some(vigia::TRACK_SCALE / 100 * 2));
    assert_eq!(
        coloured, lines,
        "rows of parsed lines without their colours"
    );
}

/// Changed files the hot-set gates write, more than any pane here draws.
const HOT_FILES: usize = 60;
const HOT_FRAMES: usize = 60;

/// The frame while every file on the screen is rewritten before each paint, so
/// all of them are inside the settle margin and none can be reused. `drawn` is
/// how many files the pane has to draw for the gate to mean what it says, and
/// `large` puts one in front that takes the paint's whole wait for the worker.
fn hot_set(name: &str, pane: Rect, action: Action, drawn: usize, large: bool) {
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();
    let path = |file: usize| format!("src/hot_{file:02}.rs");
    let scratch = Scratch::new(name);
    let rewrite = |round: usize| {
        for file in 0..HOT_FILES {
            scratch.write(&path(file), swapped_lines(file, round));
        }
        if large {
            scratch.write("src/a_large.rs", huge_body(round));
        }
    };
    rewrite(0);
    scratch.commit_all("base");
    rewrite(1);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let (tx, wakes) = std::sync::mpsc::channel();
    frame.hand_to(vigia::rediff_in(scratch.root().to_path_buf(), move || {
        let _ = tx.send(());
    }));
    frame.advance().expect("advance");
    let files = frame.files().len();
    let mut app = App::past_first_paint();
    app.apply(action, &mut frame, 1).expect("lay the pane out");
    let screen = layout_of(&app, pane, files);
    let mut highlighter = Highlighter::eager();
    let mut history = History::new();
    let theme = Theme::default();
    let mut buf = Buffer::empty(pane);
    let paint = |frame: &mut Frame,
                 app: &mut App,
                 highlighter: &mut Highlighter,
                 history: &mut History,
                 buf: &mut Buffer| {
        time_cpu(|| {
            sample(history, scratch.root(), &path(0));
            shell_frame(frame, app, highlighter, history, buf, &theme, screen);
        })
    };

    let mut round = 1;
    let mut rounds = |frame: &mut Frame| {
        let (mut wall, mut cpu) = (Samples::new(HOT_FRAMES * 4), Samples::new(HOT_FRAMES * 4));
        for _ in 0..HOT_FRAMES {
            round += 1;
            rewrite(round);
            let computed = frame.stats().computed;
            let mut timed = |frame: &mut Frame| {
                let (w, c) = paint(frame, &mut app, &mut highlighter, &mut history, &mut buf);
                wall.push(w);
                cpu.push(c);
            };
            timed(frame);
            // Every other rewrite is left to land, and the rest overtake it. Each
            // drawn file is read at least once by then, here or by the worker.
            while round.is_multiple_of(2) && frame.stats().computed < computed + drawn as u64 {
                wakes
                    .recv_timeout(Duration::from_secs(30))
                    .expect("a drawn file never landed");
                timed(frame);
            }
        }
        (wall, cpu)
    };
    // The grammar and the first diffs, which are not a steady frame's.
    drop(rounds(&mut frame));
    let before = frame.stats();
    let (first, _) = rounds(&mut frame);
    let cost = delta(before, frame.stats());
    let frames = first.len() as f64;
    assert!(cost.handed > 0, "every file was read on the paint");
    holds_p99_rounds(
        &format!(
            "I9: {drawn} drawn files rewritten before every frame on a {}x{} pane",
            pane.width, pane.height
        ),
        budget(I9_FRAME),
        &first,
        || format!("({} samples)", first.len()),
        || {
            let (wall, cpu) = rounds(&mut frame);
            (wall, Some(cpu))
        },
    );
    eprintln!(
        "  a frame: {:.1} diffs landed or read, {:.1} handed over, {:.0} KiB",
        cost.computed as f64 / frames,
        cost.handed as f64 / frames,
        cost.bytes as f64 / frames / 1024.0
    );

    // The same frame with no worker and no large file, or the gate above held
    // nothing.
    if large {
        scratch.git(&["checkout", "--", "src/a_large.rs"]);
    }
    let mut bare = worktree.frame();
    let (mut app, mut highlighter) = (App::past_first_paint(), Highlighter::eager());
    app.apply(action, &mut bare, 1).expect("lay the pane out");
    let (whole, _) = paint(
        &mut bare,
        &mut app,
        &mut highlighter,
        &mut history,
        &mut buf,
    );
    let read = bare.stats().computed;
    assert!(
        read >= drawn as u64,
        "the pane draws {read} files, not the {drawn} this gate is named for"
    );
    assert!(
        whole > budget(I9_FRAME) * 2,
        "reading every drawn file on the paint takes {whole:?}, so nothing here \
         needed a bound"
    );
}

/// The most files a pane here draws, all of them hot.
#[test]
fn hot_set_budget() {
    let drawn = usize::from(OVERVIEW_PANE.height) - 6;
    hot_set(
        "shell-i9-hot",
        OVERVIEW_PANE,
        Action::ToggleOverview,
        drawn,
        false,
    );
}

/// A paint that spends its wait on a large file, its share on small ones, and
/// overruns it by the worst diff the share admits.
#[test]
fn hot_set_beside_large() {
    let drawn = usize::from(RAIL_PANE.height) - 6;
    hot_set(
        "shell-i9-hot-large",
        RAIL_PANE,
        Action::ToggleRail,
        drawn,
        true,
    );
}

const FIRST_ROUNDS: usize = 30;

struct Burst {
    name: &'static str,
    committed: bool,
    before: fn(usize) -> String,
    after: fn(usize) -> String,
}

fn edited_once(file: usize) -> String {
    let text = generated(100, &format!("mod_{file}"));
    text.replacen("let", "let mut", 1)
}

/// [`HOT_FILES`] files that were never drawn, written at once under an open pane:
/// the paint that finds them, and every paint their answers bring.
fn first_diffs(burst: &Burst, pane: Rect, actions: &[Action]) {
    let scratch = Scratch::new(&format!("shell-i9-first-{}", burst.name));
    let path = |file: usize| format!("src/first_{file:02}.rs");
    let each = |text: fn(usize) -> String| {
        for file in 0..HOT_FILES {
            scratch.write(&path(file), text(file));
        }
    };
    scratch.write("src/open.rs", "fn open() {}\n");
    if burst.committed {
        each(burst.before);
    }
    scratch.commit_all("base");
    scratch.write("src/open.rs", "fn opened() {}\n");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    let (tx, wakes) = std::sync::mpsc::channel();
    frame.hand_to(vigia::rediff_in(scratch.root().to_path_buf(), move || {
        let _ = tx.send(());
    }));
    frame.advance().expect("advance");
    let mut app = App::past_first_paint();
    for action in actions {
        app.apply(*action, &mut frame, 1).expect("lay the pane out");
    }
    let mut highlighter = Highlighter::eager();
    let history = History::new();
    let theme = Theme::default();
    let mut buf = Buffer::empty(pane);
    let mut paint = |frame: &mut Frame| {
        let screen = layout_of(&app, pane, frame.files().len());
        time_cpu(|| {
            shell_frame(
                frame,
                &mut app,
                &mut highlighter,
                &history,
                &mut buf,
                &theme,
                screen,
            );
        })
    };
    let mut read_here = 0;
    let mut rounds = |frame: &mut Frame| {
        let mut firsts = (Samples::new(FIRST_ROUNDS), Samples::new(FIRST_ROUNDS));
        let mut landings = (Samples::new(4096), Samples::new(4096));
        for _ in 0..FIRST_ROUNDS {
            if burst.committed {
                each(burst.before);
            } else {
                for file in 0..HOT_FILES {
                    std::fs::remove_file(scratch.root().join(path(file))).ok();
                }
            }
            paint(frame);
            assert_eq!(frame.files().len(), 1, "a file is still changed");
            each(burst.after);
            frame.advance().expect("advance");
            let before = frame.stats();
            let (wall, cpu) = paint(frame);
            let cost = delta(before, frame.stats());
            read_here = cost.computed;
            firsts.0.push(wall);
            firsts.1.push(cpu);
            while frame.churn().expect("churn").is_none() {
                wakes
                    .recv_timeout(Duration::from_secs(30))
                    .expect("a drawn file never landed");
                let (wall, cpu) = paint(frame);
                landings.0.push(wall);
                landings.1.push(cpu);
            }
        }
        (firsts, landings)
    };
    drop(rounds(&mut frame));
    let (firsts, landings) = rounds(&mut frame);
    let what = format!(
        "{} on {}x{} {actions:?}",
        burst.name, pane.width, pane.height
    );
    for (paints, (first, _)) in [("the first paint", firsts), ("a landing", landings)] {
        if first.is_empty() {
            continue;
        }
        holds_p99_rounds(
            &format!("I9: {paints} of {HOT_FILES} new diffs, {what}"),
            budget(I9_FRAME),
            &first,
            || format!("({} samples)", first.len()),
            || {
                let (firsts, landings) = rounds(&mut frame);
                let (wall, cpu) = if paints == "a landing" {
                    landings
                } else {
                    firsts
                };
                (wall, Some(cpu))
            },
        );
    }
    eprintln!("  the last first paint read {read_here} diffs itself");
}

#[test]
fn first_diffs_budget() {
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();
    let bursts = [
        Burst {
            name: "ordinary",
            committed: true,
            before: |file| generated(100, &format!("mod_{file}")),
            after: edited_once,
        },
        Burst {
            name: "worst",
            committed: true,
            before: |file| swapped_lines(file, 0),
            after: |file| swapped_lines(file, 1),
        },
        Burst {
            name: "untracked",
            committed: false,
            before: |_| String::new(),
            after: |file| generated(100, &format!("mod_{file}")),
        },
    ];
    for burst in &bursts {
        first_diffs(burst, OVERVIEW_PANE, &[Action::ToggleOverview]);
        first_diffs(burst, RAIL_PANE, &[Action::ToggleRail]);
        first_diffs(burst, RAIL_PANE, &[Action::ToggleRail, Action::ToggleWrap]);
    }
}

fn half_threshold(line: impl Fn(usize) -> String) -> String {
    let mut text = String::new();
    let mut at = 0;
    while text.len() < 8_000 {
        text.push_str(&line(at));
        at += 1;
    }
    text
}

/// The diff body reads its own first diffs, so what bounds them is how few rows a
/// dear one takes.
#[test]
fn first_body_budget() {
    if !absolute_gates_apply("cargo test --release -p vigia --test budgets") {
        return;
    }
    let _timed = exclusively_timed();
    let bursts = [
        Burst {
            name: "unique-lines",
            committed: true,
            before: |file| half_threshold(|at| format!("{at:04}{file:02}\n")),
            after: |file| half_threshold(|at| format!("{at:04}{file:02}\n")).replacen('0', "x", 1),
        },
        Burst {
            name: "repeated-lines",
            committed: true,
            before: |_| half_threshold(|at| format!("{:02}\n", at * at % 37)),
            after: |_| {
                let text = half_threshold(|at| format!("{:02}\n", at * at % 37));
                format!("first\n{text}last\n")
            },
        },
        Burst {
            name: "one-line",
            committed: true,
            before: |file| "word ".repeat(1_600) + &format!("{file}\n"),
            after: |file| "word ".repeat(1_600) + &format!("changed {file}\n"),
        },
    ];
    for burst in &bursts {
        first_diffs(burst, OVERVIEW_PANE, &[]);
    }
}

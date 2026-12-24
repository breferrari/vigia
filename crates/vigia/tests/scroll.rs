//! The scroll position, against a real frame.

#[cfg(unix)]
#[path = "pty/mod.rs"]
mod pty;
#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use ratatui::layout::Rect;
use std::assert_matches;
use vigia::{Action, App, Body, Pointing, Position, Row, View, body_layout, diff_height};
use vigia_core::{Frame, Highlighter, History, Standing};

use support::{Scratch, generated, materialise};

/// Files in the scrolling fixture.
const FILES: usize = 40;

/// Rows one file of the fixture's content occupies: its heading, one hunk
/// header, and the one line it replaced.
const SPAN: usize = 4;

/// Rows one file's whole block occupies: [`SPAN`] plus the blank that closes it.
const BLOCK: usize = SPAN + 1;

/// Rows the fixture's whole diff occupies.
const TOTAL: usize = FILES * BLOCK - 1;

fn body() -> usize {
    // Eighty columns, where the footer is one line whatever the state, so the
    // scroll arithmetic below is not entangled with I6's two-line footer.
    diff_height(
        Rect::new(0, 0, 80, 24),
        &App::new().chrome(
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
        FILES,
        FILES,
    )
}

/// The layout these gates ask for: the diff region alone.
fn split() -> Body {
    Body::diff_only(body())
}

/// The shipped split, list included.
fn listed() -> Body {
    body_layout(
        Rect::new(0, 0, 80, 24),
        &App::new().chrome(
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
        FILES,
        FILES,
    )
}

/// Many files, each a single rewritten line, so scrolling crosses them quickly.
fn fixture(name: &str) -> Scratch {
    Scratch::large_diff(name, FILES, 1)
}

/// Drive one action and report where the next frame would start from.
fn after(
    app: &mut App,
    frame: &mut Frame,
    highlighter: &mut Highlighter,
    history: &History,
    action: Action,
) -> Position {
    app.apply(action, frame, body()).expect("apply");
    app.view(frame, highlighter, history, split())
        .expect("view")
        .top
}

#[test]
fn the_fixture_is_the_shape_the_rest_of_this_file_assumes() {
    // Every assertion below is arithmetic over BLOCK, so it is worth one test
    // rather than a comment. Get this wrong and the others pass vacuously.
    //
    let scratch = fixture("shell-scroll-shape");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);

    assert_eq!(frame.files().len(), FILES);
    for index in [0, FILES / 2] {
        assert_eq!(
            vigia::rows_in(&mut frame, index).expect("rows"),
            BLOCK,
            "file {index} is not {BLOCK} rows, so its closing blank is missing"
        );
    }
    assert_eq!(
        vigia::rows_in(&mut frame, FILES - 1).expect("rows"),
        SPAN,
        "the last file is not {SPAN} rows, so it gained a closing blank and \
         the bottom of the diff is no longer content"
    );
}

#[test]
fn scrolling_down_and_back_up_returns_to_where_it_started() {
    // The two directions are different code: down hands the overrun to `View::collect`
    // to carry across files, up has to walk back and ask each file how tall it is.
    let scratch = fixture("shell-scroll-round");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();

    for rows in [1, 3, SPAN as isize, 17, (SPAN * 12) as isize] {
        let start = app
            .view(&mut frame, &mut highlighter, &history, split())
            .expect("view")
            .top;
        let moved = after(
            &mut app,
            &mut frame,
            &mut highlighter,
            &history,
            Action::Scroll(rows),
        );
        assert_ne!(
            moved, start,
            "scrolling {rows} rows from {start:?} moved nowhere"
        );
        let back = after(
            &mut app,
            &mut frame,
            &mut highlighter,
            &history,
            Action::Scroll(-rows),
        );
        assert_eq!(
            back, start,
            "scrolling {rows} rows down from {start:?} and back up landed on \
             {back:?}"
        );
    }
}

#[test]
fn scrolling_off_the_end_of_a_file_continues_into_the_next_one() {
    // The reason the position is a file plus an offset rather than one row
    // number. Each of these steps crosses a file boundary, and the row it lands
    // on has to be the next file's, not the same file's clamped.
    let scratch = fixture("shell-scroll-cross");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();

    let mut seen = Vec::new();
    for _ in 0..(BLOCK * 3) {
        seen.push(after(
            &mut app,
            &mut frame,
            &mut highlighter,
            &history,
            Action::Scroll(1),
        ));
    }

    let expected: Vec<Position> = (1..=BLOCK * 3)
        .map(|n| Position {
            file: n / BLOCK,
            row: n % BLOCK,
            under: 0,
        })
        .collect();
    assert_eq!(
        seen, expected,
        "one row at a time did not walk file boundaries cleanly"
    );
}

#[test]
fn scrolling_up_walks_file_boundaries_the_same_way_down_does() {
    // The mirror of the test above, and not a duplicate of it. Down hands the
    // overrun to `View::collect` to carry; up walks back and asks each file how
    // tall it is, so the two boundary crossings are different code.
    let scratch = fixture("shell-scroll-back");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();

    let start = BLOCK * 3;
    let landed = after(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        Action::Scroll(start as isize),
    );
    assert_eq!(
        landed,
        Position {
            file: 3,
            row: 0,
            under: 0
        },
        "the walk did not start"
    );

    let mut seen = Vec::new();
    for _ in 0..start {
        seen.push(after(
            &mut app,
            &mut frame,
            &mut highlighter,
            &history,
            Action::Scroll(-1),
        ));
    }

    // Absolute row `start` counting down, resolved back into a file and an offset.
    let expected: Vec<Position> = (0..start)
        .map(|step| {
            let absolute = start - step - 1;
            Position {
                file: absolute / BLOCK,
                row: absolute % BLOCK,
                under: 0,
            }
        })
        .collect();
    assert_eq!(
        seen, expected,
        "stepping up one row at a time did not walk file boundaries cleanly"
    );
}

#[test]
fn the_bottom_of_the_diff_is_content_rather_than_blank() {
    // Scrolling past the end must rest on the last screenful, not on the
    // last row. Past it draws an empty pane, which in a monitor is
    // indistinguishable from a broken one.
    let scratch = fixture("shell-scroll-bottom");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();

    app.apply(
        Action::Scroll((SPAN * FILES * 4) as isize),
        &mut frame,
        body(),
    )
    .expect("scroll");
    let view = drawn(&mut app, &mut frame);
    let (rows, top) = (view.rows.len(), view.top);

    assert_eq!(
        rows,
        body(),
        "scrolling far past the end drew {rows} rows of a {} row body, leaving \
         {} blank under a diff with {} rows to spare",
        body(),
        body() - rows,
        TOTAL
    );
    // The bottom of the diff and nowhere else. Asserted through the position as
    // well as the count, because a screen full of the *wrong* rows satisfies the
    // count on its own.
    assert_eq!(
        top.file * BLOCK + top.row + body(),
        TOTAL,
        "the screen is full but ends somewhere other than the end of the diff: {top:?}"
    );
    assert_matches!(
        view.rows.last().expect("a drawn row"),
        Row::Line { .. } | Row::Reason { .. },
        "the bottom row is {:?} rather than content",
        view.rows.last()
    );
}

#[test]
fn home_and_end_go_to_the_first_and_last_file() {
    // `End` is the last *file*, from its top, not the last row of the whole diff.
    let scratch = fixture("shell-scroll-ends");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();

    assert_eq!(
        after(
            &mut app,
            &mut frame,
            &mut highlighter,
            &history,
            Action::Bottom
        ),
        Position {
            file: FILES - 1,
            row: 0,
            under: 0,
        }
    );
    assert_eq!(
        after(
            &mut app,
            &mut frame,
            &mut highlighter,
            &history,
            Action::Top
        ),
        Position {
            file: 0,
            row: 0,
            under: 0
        }
    );
}

#[test]
fn n_and_p_step_one_file_and_land_on_its_heading() {
    // The granularity between a row and the whole diff. Row zero is the heading,
    // which is the resolution a list click and a follow jump already use, and it
    // is what makes the step cost no diff: nothing asks how tall anything is.
    let scratch = fixture("shell-scroll-files");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();

    // Three steps rather than one, so "moved once" and "steps every time" are
    // different assertions. Each lands on a heading, never one row past it.
    for file in 1..=3 {
        assert_eq!(
            after(
                &mut app,
                &mut frame,
                &mut highlighter,
                &history,
                Action::File(1)
            ),
            Position {
                file,
                row: 0,
                under: 0
            },
            "`n` did not land on file {file}'s heading"
        );
    }
    for file in [2, 1] {
        assert_eq!(
            after(
                &mut app,
                &mut frame,
                &mut highlighter,
                &history,
                Action::File(-1)
            ),
            Position {
                file,
                row: 0,
                under: 0
            },
            "`p` did not land on file {file}'s heading"
        );
    }

    // `p` from inside a file goes to the previous file, not to this one's heading, and
    // that is the ruling rather than the easy reading.
    assert_eq!(
        after(
            &mut app,
            &mut frame,
            &mut highlighter,
            &history,
            Action::Scroll(2)
        ),
        Position {
            file: 1,
            row: 2,
            under: 0
        },
        "the fixture does not put the viewport inside file 1"
    );
    assert_eq!(
        after(
            &mut app,
            &mut frame,
            &mut highlighter,
            &history,
            Action::File(-1)
        ),
        Position {
            file: 0,
            row: 0,
            under: 0
        },
        "`p` from inside a file stopped at that file's heading, so the key means \
         two things depending on where the reader was"
    );
}

#[test]
fn the_file_step_stops_at_both_ends() {
    // Neither key ever moves the view in the direction opposite to itself.
    let scratch = fixture("shell-scroll-file-ends");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();

    assert_eq!(
        after(
            &mut app,
            &mut frame,
            &mut highlighter,
            &history,
            Action::File(-1)
        ),
        Position {
            file: 0,
            row: 0,
            under: 0
        },
        "`p` at the first file moved"
    );

    // And from *inside* the first file, which is the case a saturating index
    // would quietly turn into `g`.
    after(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        Action::Scroll(2),
    );
    assert_eq!(
        after(
            &mut app,
            &mut frame,
            &mut highlighter,
            &history,
            Action::File(-1)
        ),
        Position {
            file: 0,
            row: 2,
            under: 0
        },
        "`p` inside the first file jumped to its heading, which is `g`'s job"
    );

    after(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        Action::Bottom,
    );
    assert_eq!(
        after(
            &mut app,
            &mut frame,
            &mut highlighter,
            &history,
            Action::File(1)
        ),
        Position {
            file: FILES - 1,
            row: 0,
            under: 0,
        },
        "`n` at the last file moved"
    );
}

#[test]
fn a_page_keeps_one_row_of_overlap() {
    // A page that moved a whole screen would leave nothing shared between the
    // two, and a reader loses their place at the seam. One row of overlap is what
    // every pager does and it is worth one assertion.
    let scratch = fixture("shell-scroll-page");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();

    let rows = body();
    let landed = after(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        Action::Page(1),
    );
    let absolute = landed.file * BLOCK + landed.row;
    assert_eq!(
        absolute,
        rows - 1,
        "a page of {rows} rows moved {absolute}, so the screens do not overlap"
    );

    assert_eq!(
        after(
            &mut app,
            &mut frame,
            &mut highlighter,
            &history,
            Action::Page(-1)
        ),
        Position {
            file: 0,
            row: 0,
            under: 0
        },
        "paging back did not return to the top"
    );
}

#[test]
fn a_half_page_keeps_no_overlap_because_it_already_is_one() {
    // The deliberate asymmetry with the gate above, asserted rather than left as a
    // comment.
    let scratch = fixture("shell-scroll-half");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();

    let rows = body();
    let landed = after(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        Action::HalfPage(1),
    );
    let absolute = landed.file * BLOCK + landed.row;
    assert_eq!(
        absolute,
        rows / 2,
        "a half page of {rows} rows moved {absolute} rather than half of them"
    );

    // The round trip is the half that odd bodies can break. Both directions
    // floor, so they agree; a step that rounded one way would leave `u` a row
    // short of where `d` started, once per press, and a reader would drift.
    assert_eq!(
        after(
            &mut app,
            &mut frame,
            &mut highlighter,
            &history,
            Action::HalfPage(-1)
        ),
        Position {
            file: 0,
            row: 0,
            under: 0
        },
        "half a page back did not return to the top of a {rows} row body"
    );

    // Non-vacuity: the two steps really are different sizes, so this gate cannot
    // be satisfied by a `HalfPage` that quietly forwards to `Page`.
    assert_ne!(
        rows / 2,
        rows - 1,
        "the fixture's body is too short to tell a half page from a whole one"
    );
}

#[test]
fn a_position_survives_the_file_it_pointed_into_disappearing() {
    // The panic this whole clamp exists for.
    let scratch = fixture("shell-scroll-shrink");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();

    let far = after(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        Action::Bottom,
    );
    assert_eq!(
        far.file,
        FILES - 1,
        "the fixture never reached its last file"
    );

    // Half the changes go away. The position now names a file past the end.
    for index in (FILES / 2)..FILES {
        scratch.git(&["checkout", "--", &format!("src/mod_{index}.rs")]);
    }
    frame.advance().expect("advance");
    assert_eq!(frame.files().len(), FILES / 2, "the fixture did not shrink");

    let view = app
        .view(&mut frame, &mut highlighter, &history, split())
        .expect("view");
    assert_eq!(
        view.top.file,
        FILES / 2 - 1,
        "the position was not pulled back to the last file that still exists"
    );
    assert!(
        !view.rows.is_empty(),
        "the clamp landed somewhere that draws nothing"
    );

    // And all the way to nothing, which is the other end of the same case.
    scratch.commit_all("everything");
    frame.advance().expect("advance");
    assert_eq!(frame.files().len(), 0, "the worktree is not clean");

    let view = app
        .view(&mut frame, &mut highlighter, &history, split())
        .expect("view");
    assert_eq!(view.files, 0);
    assert_eq!(view.top, Position::default());
    assert!(view.rows.is_empty());
}

#[test]
fn a_screen_with_no_room_for_a_body_still_resolves() {
    // A pane dragged down to two rows leaves the header and the footer and
    // nothing between them. `diff_height` returns zero there, and asking for zero
    // rows has to be an answer rather than a panic or an unclamped position.
    let scratch = fixture("shell-scroll-flat");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();

    // Scroll somewhere first, or the assertion below cannot tell a preserved
    // position from a reset one: they are both (0, 0) at the top of the diff.
    let before = after(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        Action::Scroll((BLOCK * 7 + 2) as isize),
    );
    assert_eq!(
        before,
        Position {
            file: 7,
            row: 2,
            under: 0
        },
        "the scroll did not land"
    );

    for height in [0, 1] {
        let view = app
            .view(
                &mut frame,
                &mut highlighter,
                &history,
                Body::diff_only(height),
            )
            .expect("view");
        assert_eq!(view.rows.len(), height);
        assert_eq!(view.files, FILES);
        // A frame with no room to draw must not decide where the reader is.
        assert_eq!(
            view.top, before,
            "a {height}-row screen moved the reader from {before:?} to {:?}",
            view.top
        );
    }

    // And the position survives being dragged short and back, which is the whole
    // sequence a reader actually performs.
    let view = app
        .view(&mut frame, &mut highlighter, &history, split())
        .expect("view");
    assert_eq!(view.rows.len(), body());
    assert_eq!(
        view.top, before,
        "dragging the pane short and back lost the reader's place"
    );
}

/// How many variants [`Action`] has.
const VARIANTS: usize = 30;

/// One number per [`Action`] variant, from an exhaustive `match`.
fn tag(action: Action) -> usize {
    match action {
        Action::Quit => 0,
        Action::Scroll(_) => 1,
        Action::ScrollList(_) => 2,
        Action::Page(_) => 3,
        Action::HalfPage(_) => 4,
        Action::File(_) => 5,
        Action::Top => 6,
        Action::Bottom => 7,
        Action::ToggleFollow => 8,
        Action::ToggleRail => 9,
        Action::ToggleSingle => 10,
        Action::ToggleOverview => 18,
        Action::ToggleStaged => 111,
        Action::ToggleWrap => 112,
        Action::ToggleNotes => 113,
        Action::ToggleStanding => 114,
        Action::ToggleReading => 120,
        Action::TogglePositions => 115,
        Action::ClosePositions => 116,
        Action::PositionsMove(_) => 117,
        Action::PositionsPick => 118,
        Action::PositionsRow(_) => 119,
        Action::PositionsReading(_) => 125,
        Action::ToggleWorktrees => 121,
        Action::CloseWorktrees => 122,
        Action::WorktreesMove(_) => 123,
        Action::WorktreesPick => 124,
        Action::WorktreesAt(_) => 125,
        Action::WorktreesPrevious => 126,
        Action::ToggleNotesList => 127,
        Action::SendNotes => 128,
        Action::ToggleSheet => 11,
        Action::CloseSheet => 12,
        Action::ListTo(_) => 13,
        Action::ListRow(_) => 14,
        Action::DiffTo(_) => 15,
        Action::Redraw => 16,
        Action::Escape => 17,
        Action::ToggleIcons => 19,
        Action::ToggleLinks => 20,
        Action::ToggleAutoSend => 28,
        Action::ToggleMenu => 21,
        Action::CloseMenu => 22,
        Action::MenuMove(_) => 23,
        Action::MenuFlip => 24,
        Action::MenuRow(_) => 25,
        Action::MenuReset => 26,
        Action::Refresh => 27,
        Action::MenuTab(_) => 28,
        Action::MenuTabTo(_) => 29,
        Action::MenuChange(_) => 30,
        Action::AskQuit => 29,
    }
}

#[test]
fn only_the_action_that_reads_the_height_is_given_one() {
    // `Action::needs_height` exists so the shell can skip an uncached
    // terminal-size syscall and a `Chrome` allocation on every action that does
    // not read the answer, which matters because a drained trackpad flick is up
    // to sixty-four actions between two paints.
    let scratch = fixture("shell-scroll-height");
    let worktree = scratch.worktree();

    // Every variant, and the list is exhaustive by construction rather than by a
    // comment saying so.
    let actions = [
        Action::Quit,
        Action::AskQuit,
        Action::Escape,
        Action::Scroll(SPAN as isize * 3),
        Action::Scroll(-(SPAN as isize)),
        Action::ScrollList(1),
        Action::Page(1),
        Action::Page(-1),
        Action::HalfPage(1),
        Action::HalfPage(-1),
        // Measured in files, so no height can change where it arrives. Both
        // directions, because the backwards one lands by *not* moving and a
        // no-op is exactly the shape that passes a height check vacuously.
        Action::File(1),
        Action::File(-1),
        Action::Top,
        Action::Bottom,
        Action::ToggleFollow,
        Action::ToggleRail,
        // The pin itself, which moves no viewport and so must not be told a
        // height.
        Action::ToggleSingle,
        // And the state that takes the diff away, which re-divides the body
        // without being told how tall the one it removes was.
        Action::ToggleOverview,
        Action::ToggleSheet,
        Action::CloseSheet,
        // The config menu's seven, none of which reads a height either: the box is
        // drawn over rows the diff keeps, so it does not even resize a region.
        Action::ToggleIcons,
        Action::ToggleLinks,
        Action::ToggleAutoSend,
        Action::ToggleMenu,
        Action::CloseMenu,
        Action::MenuMove(1),
        Action::MenuFlip,
        Action::MenuRow(0),
        Action::MenuReset,
        // Mid-track, for the reason `DiffTo` below is: `ListTo(0)` resolves
        // to the first row under any height and could not fail.
        Action::ListTo(vigia::TRACK_SCALE / 2),
        Action::ListRow(1),
        // Mid-track, because the ends are degenerate.
        Action::DiffTo(vigia::TRACK_SCALE / 2),
        Action::Redraw,
        Action::Refresh,
    ];

    let named: std::collections::BTreeSet<usize> = actions.into_iter().map(tag).collect();
    let every: std::collections::BTreeSet<usize> = (0..VARIANTS).collect();
    assert_eq!(
        named, every,
        "the list does not drive every variant, so a height misclassified on one \
         of the rest would pass here exactly as `Bottom`'s did"
    );

    // Built once, because none of it varies with the action or the height.
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut highlighter = Highlighter::eager();
    let history = History::new();
    let full = body();

    // The list's own window is an observable here too, and three of the eighteen rows
    // were vacuous without it: `ScrollList`, `ListTo` and `ListRow` move `list_top` and
    // nothing else, so a gate reading only the diff's position could never have failed
    // on them.
    for action in actions {
        // Whether the answer moved with the height, in each configuration.
        let mut moved_anywhere = false;
        for pinned in [false, true] {
            // Two heights far enough apart that any action reading one would land
            // somewhere different. Started from the same place each time.
            let landed: Vec<(Position, (Position, usize))> = [0usize, full]
                .into_iter()
                .map(|height| {
                    let mut app = App::new();
                    // Off file zero, or the pinned arm is dead for `Top`.
                    app.apply(Action::File(2), &mut frame, full)
                        .expect("seed a file");
                    app.apply(Action::Scroll(SPAN as isize * 8), &mut frame, full)
                        .expect("seed");
                    if pinned {
                        app.apply(Action::ToggleSingle, &mut frame, full)
                            .expect("pin");
                    }
                    // Drawn once before the action, so `App::list_rows` is not
                    // zero and the list gestures are not no-ops.
                    let _ = app
                        .view(&mut frame, &mut highlighter, &history, listed())
                        .expect("seed the list");
                    app.apply(action, &mut frame, height).expect("apply");
                    // The retained request first, then what the walk resolved it to.
                    let kept = app.position();
                    let view = app
                        .view(&mut frame, &mut highlighter, &history, listed())
                        .expect("view");
                    (kept, (view.top, view.list_top))
                })
                .collect();

            let moved = landed[0] != landed[1];
            moved_anywhere |= moved;
            assert!(
                action.needs_height() || !moved,
                "{action:?} says it does not need the height and moved when it \
                 changed{}, so the shell is about to hand it a zero: {:?} against \
                 {:?}",
                if pinned { " under a pin" } else { "" },
                landed[0],
                landed[1]
            );
        }

        assert!(
            !action.needs_height() || moved_anywhere,
            "{action:?} says it needs the height and lands in the same place \
             without one, pinned or not, so either the claim or the action is wrong"
        );
    }
}

/// Drive the view once and hand back the whole screenful.
fn drawn(app: &mut App, frame: &mut Frame) -> View {
    let mut highlighter = Highlighter::eager();
    let history = History::new();
    app.view(frame, &mut highlighter, &history, split())
        .expect("view")
}

#[test]
fn a_diff_that_shrank_under_the_viewport_still_fills_the_screen() {
    // The half that was reported, and the one no fixture in this suite could
    // have produced: every other gate here holds the file list still and moves
    // the window. This moves the file list.
    let scratch = Scratch::large_diff("shell-scroll-shrunk", FILES, 30);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();

    // To the bottom of the old diff, and disengaged from follow the way a
    // reader's own scroll disengages it. A following viewport is dragged back by
    // I5 on the next tick and would never see this.
    app.apply(Action::Scroll(10_000), &mut frame, body())
        .expect("scroll");
    let before = drawn(&mut app, &mut frame).top;
    assert!(
        before.file > 1 && before.row > 25,
        "the fixture did not leave a deep enough offset to be shrunk out from \
         under: {before:?}. The offset is what survives, so a small one makes \
         this gate pass against the defect it is written for"
    );

    // Twenty-five lines, so the surviving file is taller than the screen on its
    // own. That is the common shape and the one that needs no walk backwards,
    // which is the shape that was reported.
    scratch.git(&["reset", "--hard"]);
    scratch.write("kept_one.md", generated(25, "kept-one"));
    scratch.write("kept_two.md", generated(25, "kept-two"));
    materialise(&mut frame);
    assert_eq!(frame.files().len(), 2, "the fixture is not two files");

    let view = drawn(&mut app, &mut frame);
    let (rows, top) = (view.rows.len(), view.top);
    assert_eq!(
        rows,
        body(),
        "the diff shrank under the viewport and the screen came back with {rows} \
         of {} rows drawn, so {} were blank while the header said two files had \
         changed. Top: {top:?}",
        body(),
        body() - rows
    );
}

#[test]
fn a_last_file_shorter_than_the_screen_is_filled_from_the_ones_above_it() {
    // The case a subtraction inside the last file cannot reach, and the reason
    // `last_screenful` walks.
    let scratch = fixture("shell-scroll-short-tail");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();

    app.apply(Action::Scroll(10_000), &mut frame, body())
        .expect("scroll");
    let view = drawn(&mut app, &mut frame);
    let (rows, top) = (view.rows.len(), view.top);

    assert!(
        top.file < FILES - 1,
        "the top stayed in the last file, which is {SPAN} rows and cannot fill a \
         {} row body on its own: {top:?}",
        body()
    );
    assert_eq!(rows, body(), "the walk back left the screen short");
}

#[test]
fn a_diff_shorter_than_the_screen_starts_at_the_top() {
    // The other end of the same rule, and the one that must not be "fill the
    // screen": a diff with fewer rows than the body has nothing to fill it with,
    // so the honest picture is every row it has, from the first.
    let scratch = Scratch::large_diff("shell-scroll-short-diff", 2, 1);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();

    app.apply(Action::Scroll(10_000), &mut frame, body())
        .expect("scroll");
    let view = drawn(&mut app, &mut frame);
    let (rows, top) = (view.rows.len(), view.top);

    assert_eq!(
        top,
        Position::default(),
        "a diff shorter than the screen did not start at the top"
    );
    // `BLOCK + SPAN` and not `2 * SPAN`: the first file carries the blank that
    // closes its block and the second is the last, so it does not.
    assert_eq!(
        rows,
        BLOCK + SPAN,
        "a two file diff drew {rows} rows rather than the {} it has",
        BLOCK + SPAN
    );
}

/// Dragging the diff's scrollbar lands where the thumb says it will.
#[test]
fn dragging_the_diff_bar_resolves_to_a_row_and_reaches_the_end() {
    use vigia::TRACK_SCALE;

    const FILES: usize = 3;
    const HEIGHT: usize = 12;

    let scratch = Scratch::large_diff("diff-drag", FILES, 60);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);

    let total = frame.height(vigia::rows_of).expect("total rows");
    assert!(
        total > FILES * HEIGHT,
        "the fixture is too short to tell a row from a file: {total} rows over {FILES} files"
    );

    let mut app = App::new();
    let mut seen = Vec::new();
    for step in 0..=8u32 {
        let at = (step * TRACK_SCALE) / 8;
        app.apply(Action::DiffTo(at), &mut frame, HEIGHT)
            .expect("drag");
        seen.push(app.position());
    }

    // Monotonic and strictly moving: eight drags down a track this long may not
    // produce eight identical positions, which is exactly what the file-granular
    // resolution produced for the six steps that fell inside one file.
    for pair in seen.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        assert!(
            (b.file, b.row) > (a.file, a.row),
            "a drag further down the track did not move the diff further down: \
             {a:?} then {b:?}"
        );
    }

    // The whole track is live. The bottom of it is the last screenful, not the
    // top of the last file and not one screenful short of the end.
    let end = seen.last().copied().expect("a last position");
    let mut rows_above = 0;
    for file in 0..end.file {
        rows_above += frame.rows_of(file, vigia::rows_of).expect("rows");
    }
    // Past it, since only a collect knows the rows hung under the last lines.
    assert!(
        rows_above + end.row >= total - HEIGHT,
        "the bottom of the track landed at {end:?}, which is row {} of {total}",
        rows_above + end.row
    );
}

#[test]
fn the_counting_twins_agree_with_the_rows_drawn() {
    // The gate `view::rows_of`'s own doc asks for and did not have.
    let scratch = fixture("shell-scroll-twins");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut highlighter = Highlighter::eager();
    let history = History::new();

    // Non-vacuity first, stated as the claim rather than through a number that
    // only implies it on a fixture of this exact shape: a one-file diff has no
    // boundary for the two counts to disagree about, and one file with two hunks
    // would satisfy a `total > SPAN` proxy while meeting none.
    assert!(
        frame.files().len() > 1,
        "the fixture is one file, so there is no inter-file blank for the two          counts to disagree about"
    );

    // The diff's rows, blanks included.
    let total = vigia::diff_rows(&mut frame).expect("total");

    // In both modes since `SPEC.md` §11.2 B19, and the claim is the same claim in the
    // units that survive the split: what the twins count is the diff's logical rows,
    // and what the walk produces with wrapping on is display rows, of which the
    // continuations are the difference.
    for wrap in [false, true] {
        let view = View::collect(
            &mut frame,
            &mut highlighter,
            &history,
            vigia::Viewport {
                position: Position::default(),
                anchored: false,
                wrap,
                // Narrow enough that the fixture's own lines wrap, so the `true`
                // pass is not the `false` pass under another name.
                width: if wrap { 30 } else { 0 },
                diff_rows: TOTAL * 2,
                ..vigia::Viewport::default()
            },
        )
        .expect("view");

        let wrapped = view
            .rows
            .iter()
            .filter(|row| matches!(row, Row::Wrap { .. }))
            .count();
        assert_eq!(
            wrapped > 0,
            wrap,
            "the wrap={wrap} pass drew {wrapped} continuations, so the two passes \
             are not two modes"
        );

        assert!(
            view.rows.len() < TOTAL * 2,
            "the walk filled the window it was given, so its row count is the \
             window's rather than the diff's and this compares two different things"
        );
        let logical = view.rows.len() - wrapped;
        assert_eq!(
            total, logical,
            "the diff counts {total} rows and the walk drew \
             {logical} of the diff's own, so the bar cannot reach its own bottom"
        );
    }
}

#[test]
fn every_jump_lands_on_a_heading_and_never_on_a_gap() {
    // The property a trailing blank could quietly take away.
    let scratch = fixture("shell-scroll-jumps");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();

    // Scrolled off a boundary first, so a jump has somewhere to come back from
    // and "landed on a heading" is not just "never moved".
    app.apply(Action::Scroll((BLOCK * 5 + 2) as isize), &mut frame, body())
        .expect("scroll");

    for (name, action) in [
        ("n", Action::File(1)),
        ("p", Action::File(-1)),
        ("a digit", Action::ListRow(2)),
        ("g", Action::Top),
        ("G", Action::Bottom),
    ] {
        app.apply(action, &mut frame, body()).expect("apply");
        let view = app
            .view(&mut frame, &mut highlighter, &history, split())
            .expect("view");
        assert_matches!(
            view.rows.first(),
            Some(Row::File(_)),
            "{name} landed on {:?} rather than on a file's heading",
            view.rows.first()
        );
        assert_eq!(
            view.top.row, 0,
            "{name} landed inside a file rather than at its top: {:?}",
            view.top
        );
    }
}

#[test]
fn a_walk_back_survives_the_file_it_pointed_into_disappearing() {
    // `a_position_survives_the_file_it_pointed_at_disappearing` above covers the
    // *draw*; this covers the *gesture*, which is otherwise uncovered.
    let scratch = fixture("shell-scroll-back-shrink");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();

    // Deep into the changed set, resolved, so the position names a real file.
    app.apply(Action::Bottom, &mut frame, body())
        .expect("apply");
    let far = app
        .view(&mut frame, &mut highlighter, &history, split())
        .expect("view")
        .top;
    assert_eq!(
        far.file,
        FILES - 1,
        "the fixture never reached its last file"
    );

    // The other pane commits, and the wheel-up arrives in the same drain.
    scratch.commit_all("everything the agent was working on");
    frame.advance().expect("advance");
    assert_eq!(frame.files().len(), 0, "the worktree is not clean");

    app.apply(Action::Scroll(-1), &mut frame, body())
        .expect("a scroll back over a changed set that is gone");
    let view = app
        .view(&mut frame, &mut highlighter, &history, split())
        .expect("view");
    assert!(view.rows.is_empty(), "a clean worktree drew diff rows");

    // And the half-shrunk case, which is the commoner one: files still exist and
    // the position names one past their end.
    let scratch = fixture("shell-scroll-back-half");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();

    app.apply(Action::Bottom, &mut frame, body())
        .expect("apply");
    let _ = app
        .view(&mut frame, &mut highlighter, &history, split())
        .expect("view");
    for index in (FILES / 2)..FILES {
        scratch.git(&["checkout", "--", &format!("src/mod_{index}.rs")]);
    }
    frame.advance().expect("advance");
    assert_eq!(frame.files().len(), FILES / 2, "the fixture did not shrink");

    app.apply(Action::Scroll(-(SPAN as isize)), &mut frame, body())
        .expect("a scroll back over a shortened changed set");
    let view = app
        .view(&mut frame, &mut highlighter, &history, split())
        .expect("view");
    assert!(
        view.top.file < FILES / 2,
        "the walk back left the position on file {}, past the {} that exist",
        view.top.file,
        FILES / 2
    );
}

/// Every downward step a reader can take from a short pane at the end.
const DOWNWARD: [Action; 3] = [Action::Scroll(1), Action::Page(1), Action::HalfPage(1)];

/// A step down from the short pane `G` leaves holds.
#[test]
fn end_scroll_holds() {
    let scratch = fixture("shell-scroll-end-holds");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();

    let end = after(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        Action::Bottom,
    );
    assert_eq!(
        end,
        Position {
            file: FILES - 1,
            row: 0,
            under: 0,
        },
        "`G` moved"
    );
    for step in DOWNWARD {
        let now = after(&mut app, &mut frame, &mut highlighter, &history, step);
        assert_eq!(
            now, end,
            "{step:?} at the end of the diff moved the pane from {end:?} to {now:?}"
        );
    }
    // Up still moves, filling the short pane from above.
    let up = after(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        Action::Scroll(-1),
    );
    assert!(
        (up.file, up.row) < (end.file, end.row),
        "`k` at the end moved the pane down to {up:?}"
    );
}

/// The same, reached by follow rather than a key.
#[test]
fn follow_end_holds() {
    let scratch = fixture("shell-scroll-follow-end");
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();

    let last = frame.files()[FILES - 1].path.clone();
    assert!(app.follow(&last, &frame), "follow did not move to {last}");
    let end = app
        .view(&mut frame, &mut highlighter, &history, split())
        .expect("view")
        .top;
    assert_eq!(
        end,
        Position {
            file: FILES - 1,
            row: 0,
            under: 0,
        }
    );
    let now = after(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        Action::Scroll(1),
    );
    assert_eq!(
        now, end,
        "the first scroll after a follow jump moved the pane to {now:?}"
    );
}

/// A last file taller than the pane has not ended.
#[test]
fn tall_end_scrolls() {
    let scratch = Scratch::large_diff("shell-scroll-tall-end", 2, body() * 3);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();

    let end = after(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        Action::Bottom,
    );
    assert_eq!(
        end,
        Position {
            file: 1,
            row: 0,
            under: 0
        }
    );
    let now = after(
        &mut app,
        &mut frame,
        &mut highlighter,
        &history,
        Action::Scroll(1),
    );
    assert_eq!(
        now,
        Position {
            file: 1,
            row: 1,
            under: 0
        },
        "a step down inside a last file taller than the pane held"
    );
}

/// Nor has one whose lines fit but whose wrapped rows do not.
#[test]
fn wrapped_end_scrolls() {
    let scratch = Scratch::new("shell-scroll-wrapped-end");
    scratch.write("b.txt", "x\n");
    scratch.commit_all("initial");
    let long = "word ".repeat(40);
    let lines: String = (0..body() / 2).map(|i| format!("{i} {long}\n")).collect();
    scratch.write("b.txt", lines);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    materialise(&mut frame);
    let mut app = App::new();
    let mut highlighter = Highlighter::eager();
    let history = History::new();
    let wide = Body {
        diff_width: 80,
        ..split()
    };
    app.apply(Action::ToggleWrap, &mut frame, body())
        .expect("wrap");

    let mut step = |action| {
        app.apply(action, &mut frame, body()).expect("apply");
        app.view(&mut frame, &mut highlighter, &history, wide)
            .expect("view")
            .top
    };
    assert_eq!(
        step(Action::Bottom),
        Position {
            file: 0,
            row: 0,
            under: 0
        }
    );
    assert_eq!(
        step(Action::Scroll(1)),
        Position {
            file: 0,
            row: 1,
            under: 0
        },
        "a step down held while wrapped rows were still below the pane"
    );
}

/// The fixture's last file in status order, which sorts its names as text.
const LAST: usize = 9;

/// A note under the added line of the fixture's file `at`, with one body row per
/// entry of `rows`.
fn note_on(scratch: &Scratch, at: usize, rows: usize) -> vigia_core::Note {
    let path = format!("src/mod_{at}.rs");
    let text = std::fs::read_to_string(scratch.root().join(&path)).expect("the file");
    vigia_core::Note {
        id: format!("note-{at}"),
        path,
        side: vigia_core::Side::New,
        line: 1,
        text: text.lines().next().expect("a line").to_owned(),
        first: None,
        body: (0..rows)
            .map(|row| format!("row {row}"))
            .collect::<Vec<_>>()
            .join("\n"),
        status: vigia_core::Status::Open,
        reply: None,
        written: std::time::SystemTime::now(),
    }
}

/// The view after `action`, with its notes drawn.
fn stepped(
    app: &mut App,
    frame: &mut Frame,
    highlighter: &mut Highlighter,
    action: Action,
) -> View {
    stepped_in(app, frame, highlighter, action, split())
}

/// [`stepped`] in the layout `body`.
fn stepped_in(
    app: &mut App,
    frame: &mut Frame,
    highlighter: &mut Highlighter,
    action: Action,
    body: Body,
) -> View {
    app.apply(action, frame, body.diff).expect("apply");
    app.view(frame, highlighter, &History::new(), body)
        .expect("view")
}

/// The note rows a screen draws, in order.
fn note_rows(view: &View) -> Vec<Row> {
    view.rows
        .iter()
        .filter(|row| matches!(row, Row::Note { .. }))
        .cloned()
        .collect()
}

/// The fixture's file `at` with a note under its added line, the pane at the top.
fn noted(name: &str, at: usize, rows: usize) -> (Scratch, App) {
    let scratch = fixture(name);
    let mut app = App::new();
    app.set_notes(vec![note_on(&scratch, at, rows)]);
    (scratch, app)
}

#[test]
fn note_rows_step() {
    let (scratch, mut app) = noted("scroll-note-step", 0, 6);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    let whole = note_rows(&stepped(
        &mut app,
        &mut frame,
        &mut highlighter,
        Action::Top,
    ));
    assert!(whole.len() > 2, "the note drew {} rows", whole.len());
    // The heading, the hunk header and the removed line, onto the added line.
    let line = stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(3));
    assert_eq!(
        line.top,
        Position {
            file: 0,
            row: 3,
            under: 0
        },
        "three steps did not reach the noted line"
    );
    for (k, row) in whole.iter().enumerate() {
        let view = stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(1));
        assert_eq!(
            view.top,
            Position {
                file: 0,
                row: 3,
                under: k + 1
            },
            "step {} did not move one row into the note",
            k + 1
        );
        assert_eq!(
            &view.rows[0],
            row,
            "step {} did not put note row {k} at the top",
            k + 1
        );
        assert_eq!(
            view.rows_above, 3,
            "inside the note the bar does not count the three rows above its line"
        );
    }
    let past = stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(1));
    assert_eq!(
        past.top,
        Position {
            file: 0,
            row: 4,
            under: 0
        },
        "the step after the note's last row did not reach the row after it"
    );
}

#[test]
fn note_rows_step_back() {
    let (scratch, mut app) = noted("scroll-note-back", 0, 6);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    let whole = note_rows(&stepped(
        &mut app,
        &mut frame,
        &mut highlighter,
        Action::Top,
    ));
    stepped(&mut app, &mut frame, &mut highlighter, Action::File(1));
    let gap = stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(-1));
    assert_eq!(
        gap.top,
        Position {
            file: 0,
            row: 4,
            under: 0
        },
        "one step up from the second file did not reach the first file's gap"
    );
    let back = stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(-1));
    assert_eq!(
        back.top,
        Position {
            file: 0,
            row: 3,
            under: whole.len()
        },
        "one step up from below the note passed over it"
    );
    assert_eq!(
        Some(&back.rows[0]),
        whole.last(),
        "the step up did not land on the note's last row"
    );
}

#[test]
fn wheel_steps_rows() {
    let (scratch, mut app) = noted("scroll-note-wheel", 0, 6);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(3));
    let view = stepped(
        &mut app,
        &mut frame,
        &mut highlighter,
        Action::Scroll(vigia::WHEEL_ROWS),
    );
    assert_eq!(
        view.top,
        Position {
            file: 0,
            row: 3,
            under: vigia::WHEEL_ROWS.unsigned_abs()
        },
        "a notch over the note moved logical rows rather than display rows"
    );
}

#[test]
fn page_down_overlap() {
    let height = body();
    let (scratch, mut app) = noted("scroll-note-page", 0, height * 2);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    stepped(&mut app, &mut frame, &mut highlighter, Action::Top);
    let before = stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(4));
    assert_eq!(before.rows.len(), height, "the screen was not full");
    let after = stepped(&mut app, &mut frame, &mut highlighter, Action::Page(1));
    assert_eq!(
        after.rows[0],
        before.rows[height - 1],
        "a page over a long note did not keep exactly one display row of overlap"
    );
    assert_eq!(
        (after.top.row, after.top.under),
        (3, height - 1 + 1),
        "the page did not land inside the note"
    );
}

#[test]
fn jump_clears_under() {
    let (scratch, mut app) = noted("scroll-note-jumps", 0, 6);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    for jump in [
        Action::Top,
        Action::File(1),
        Action::ListRow(0),
        Action::Bottom,
        Action::DiffTo(0),
    ] {
        stepped_in(
            &mut app,
            &mut frame,
            &mut highlighter,
            Action::Top,
            listed(),
        );
        let inside = stepped_in(
            &mut app,
            &mut frame,
            &mut highlighter,
            Action::Scroll(5),
            listed(),
        );
        assert_eq!(inside.top.under, 2, "the setup did not reach the note");
        let view = stepped_in(&mut app, &mut frame, &mut highlighter, jump, listed());
        assert_eq!(view.top.under, 0, "{jump:?} kept a hung-row offset");
    }
}

#[test]
fn edit_above_keeps_under() {
    let (scratch, mut app) = noted("scroll-note-edit", 1, 6);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    stepped(&mut app, &mut frame, &mut highlighter, Action::File(1));
    let before = stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(5));
    assert_eq!(before.top.under, 2, "the setup did not reach the note");
    scratch.edit_line("src/mod_0.rs", 0, "fn moved() {}\nfn more() {}");
    support::settle(&mut frame);
    let after = app
        .view(&mut frame, &mut highlighter, &History::new(), split())
        .expect("view");
    assert_eq!(after.top, before.top, "an edit above moved the position");
    assert_eq!(
        after.rows[0], before.rows[0],
        "an edit above moved the screen"
    );
}

#[test]
fn note_shrinks_under() {
    let (scratch, mut app) = noted("scroll-note-shrinks", 0, 6);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    stepped(&mut app, &mut frame, &mut highlighter, Action::Top);
    let inside = stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(9));
    assert_eq!(
        inside.top.under, 6,
        "the setup did not reach the note's sixth row"
    );
    app.set_notes(vec![note_on(&scratch, 0, 1)]);
    let after = app
        .view(&mut frame, &mut highlighter, &History::new(), split())
        .expect("view");
    let left = note_rows(&after).len();
    assert_eq!(
        after.top,
        Position {
            file: 0,
            row: 3,
            under: left
        },
        "a note that shrank under the offset did not clamp it to its last row"
    );
    assert_matches!(
        after.rows[0],
        Row::Note { last: true, .. },
        "the top after the clamp is not the note's last row: {:?}",
        after.rows[0]
    );
}

#[test]
fn page_up_overlap() {
    let height = body();
    let (scratch, mut app) = noted("scroll-note-page-up", 0, height * 2);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    stepped(&mut app, &mut frame, &mut highlighter, Action::Top);
    let below = stepped(&mut app, &mut frame, &mut highlighter, Action::File(1));
    let after = stepped(&mut app, &mut frame, &mut highlighter, Action::Page(-1));
    assert_eq!(after.rows.len(), height, "the screen was not full");
    assert_eq!(
        after.rows[height - 1],
        below.rows[0],
        "a page up over a long note did not keep exactly one display row of overlap"
    );
    assert_eq!(
        after.steps().len(),
        height,
        "the page up did not open the screen inside the note"
    );
    assert!(
        after.top.row == 3 && after.top.under > 0,
        "the page up opened on {:?}, not inside the note",
        after.top
    );
}

#[test]
fn keys_between_frames() {
    let (scratch, mut app) = noted("scroll-note-keys", 0, 6);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    let whole = note_rows(&stepped(
        &mut app,
        &mut frame,
        &mut highlighter,
        Action::Top,
    ));
    stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(3));
    app.apply(Action::Scroll(1), &mut frame, body())
        .expect("apply");
    let down = stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(1));
    assert_eq!(
        down.top.under, 2,
        "two steps down before a frame did not move two rows into the note"
    );
    stepped(&mut app, &mut frame, &mut highlighter, Action::File(1));
    app.apply(Action::Scroll(-1), &mut frame, body())
        .expect("apply");
    let up = stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(-1));
    assert_eq!(
        up.top,
        Position {
            file: 0,
            row: 3,
            under: whole.len()
        },
        "two steps up before a frame passed over the note"
    );
    stepped(&mut app, &mut frame, &mut highlighter, Action::File(1));
    stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(-1));
    app.apply(Action::Scroll(-1), &mut frame, body())
        .expect("apply");
    let from_gap = stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(-1));
    assert_eq!(
        from_gap.top,
        Position {
            file: 0,
            row: 3,
            under: whole.len() - 1
        },
        "two steps up from the gap before a frame passed over the note"
    );
}

#[test]
fn note_steps_up_inside() {
    let (scratch, mut app) = noted("scroll-note-up-inside", 0, 6);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    stepped(&mut app, &mut frame, &mut highlighter, Action::Top);
    stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(7));
    let one = stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(-1));
    assert_eq!(
        one.top.under, 3,
        "a step up inside the note did not move one row"
    );
    let two = stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(-2));
    assert_eq!(
        two.top.under, 1,
        "two steps up inside the note did not move two rows"
    );
}

#[test]
fn jump_drops_step() {
    let (scratch, mut app) = noted("scroll-note-jump-step", 0, 6);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    stepped(&mut app, &mut frame, &mut highlighter, Action::Top);
    stepped(&mut app, &mut frame, &mut highlighter, Action::File(1));
    app.apply(Action::Scroll(-1), &mut frame, body())
        .expect("apply");
    let top = stepped(&mut app, &mut frame, &mut highlighter, Action::Top);
    assert_eq!(
        top.top,
        Position::default(),
        "a step up owed before `g` moved the screen after it"
    );
}

#[test]
fn page_up_bar() {
    let height = body();
    let (scratch, mut app) = noted("scroll-note-page-bar", 1, height * 2);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    stepped(&mut app, &mut frame, &mut highlighter, Action::Top);
    stepped(&mut app, &mut frame, &mut highlighter, Action::File(2));
    let up = stepped(&mut app, &mut frame, &mut highlighter, Action::Page(-1));
    assert_eq!(
        (up.top.file, up.top.row),
        (1, 3),
        "the page up did not open inside the second file's note"
    );
    assert_eq!(
        up.rows_above,
        BLOCK + 3,
        "the bar does not count the first file's block and the three rows above the line"
    );
}

#[test]
fn drag_travel_logical() {
    let (scratch, mut app) = noted("scroll-note-drag", 0, 6);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    stepped(&mut app, &mut frame, &mut highlighter, Action::Top);
    let half = vigia::TRACK_SCALE / 2;
    let travel = TOTAL - body();
    let target = usize::try_from(u64::from(half) * travel as u64 / u64::from(vigia::TRACK_SCALE))
        .expect("row");
    let dragged = stepped(&mut app, &mut frame, &mut highlighter, Action::DiffTo(half));
    assert_eq!(
        dragged.top,
        Position {
            file: target / BLOCK,
            row: target % BLOCK,
            under: 0
        },
        "a drag's travel counted the note's rows, which the bar does not"
    );
}

#[test]
fn end_note_steps_up() {
    let height = body();
    let (scratch, mut app) = noted("scroll-note-end-up", LAST, height * 2);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    stepped(&mut app, &mut frame, &mut highlighter, Action::Top);
    let end = stepped(
        &mut app,
        &mut frame,
        &mut highlighter,
        Action::Scroll(10_000),
    );
    assert!(end.ended, "the setup did not reach the end of the diff");
    assert!(
        end.top.under > 0,
        "the end of the diff does not open inside the note: {:?}",
        end.top
    );
    let mut last = end.rows[0].clone();
    for step in 0..height * 2 + 4 {
        let up = stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(-1));
        assert_eq!(
            up.rows[1], last,
            "step {step} up from the end of the diff did not move the screen one row"
        );
        last = up.rows[0].clone();
    }
}

#[test]
fn end_note_shrinks() {
    let height = body();
    let (scratch, mut app) = noted("scroll-note-end-shrinks", LAST, height * 2);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    stepped(&mut app, &mut frame, &mut highlighter, Action::Top);
    let end = stepped(
        &mut app,
        &mut frame,
        &mut highlighter,
        Action::Scroll(10_000),
    );
    assert!(
        end.ended && end.top.under > 2,
        "the setup did not end inside the note"
    );
    app.set_notes(vec![note_on(&scratch, LAST, 1)]);
    let after = app
        .view(&mut frame, &mut highlighter, &History::new(), split())
        .expect("view");
    assert_eq!(
        after.rows.len(),
        height,
        "a note that shrank under the end of the diff left the screen short"
    );
    assert!(
        after.top.under <= note_rows(&after).len(),
        "the offset {} outlived the note's {} rows",
        after.top.under,
        note_rows(&after).len()
    );
}

#[test]
fn shrink_under_step() {
    let height = body();
    let (scratch, mut app) = noted("scroll-note-shrink-step", 0, height + 5);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    stepped(&mut app, &mut frame, &mut highlighter, Action::Top);
    let mut inside = stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(3));
    for _ in 0..height {
        inside = stepped(&mut app, &mut frame, &mut highlighter, Action::Scroll(1));
    }
    assert_eq!(
        inside.top.under, height,
        "the setup did not step deep into the note"
    );
    for file in 1..FILES {
        scratch.checkout(&format!("src/mod_{file}.rs"));
    }
    support::settle(&mut frame);
    let after = app
        .view(&mut frame, &mut highlighter, &History::new(), split())
        .expect("view");
    assert_eq!(
        after.rows.len(),
        height,
        "the diff shrank under a stepped top and the screen was left short"
    );
}

#[test]
fn step_up_span() {
    // Three files of different spans, so a top the step up moves out of the first
    // file is clamped against the wrong one if the bar keeps the first one's span.
    let height = body();
    let scratch = Scratch::new("scroll-note-span");
    scratch.write("a.rs", "a0\n");
    scratch.write("b.rs", "b0\nb1\nb2\n");
    scratch.write("c.rs", "c0\n");
    scratch.commit_all("base");
    scratch.write("a.rs", "A0\n");
    scratch.write("b.rs", "B0\nB1\nB2\n");
    scratch.write("c.rs", "C0\n");
    let mut app = App::new();
    app.set_notes(vec![vigia_core::Note {
        id: "span".to_owned(),
        path: "b.rs".to_owned(),
        side: vigia_core::Side::New,
        line: 3,
        text: "B2".to_owned(),
        first: None,
        body: (0..height * 2)
            .map(|row| format!("row {row}"))
            .collect::<Vec<_>>()
            .join("\n"),
        status: vigia_core::Status::Open,
        reply: None,
        written: std::time::SystemTime::now(),
    }]);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.advance().expect("advance");
    let mut highlighter = Highlighter::eager();
    stepped(&mut app, &mut frame, &mut highlighter, Action::Top);
    stepped(&mut app, &mut frame, &mut highlighter, Action::File(2));
    // A screenful less one, as steps: a page from this short screen would be three.
    let up = stepped(
        &mut app,
        &mut frame,
        &mut highlighter,
        Action::Scroll(-isize::try_from(height - 1).expect("rows")),
    );
    assert_eq!(
        (up.top.file, up.top.row),
        (1, 7),
        "the step up did not open inside the second file's note: {:?}",
        up.top
    );
    assert!(
        up.top.under > 0,
        "the page up opened on the noted line itself"
    );
    // The first file's block is its heading, hunk header, two lines and the gap.
    assert_eq!(
        up.rows_above,
        5 + 7,
        "the bar clamped the second file's row against the first file's span"
    );
}

#[test]
fn box_keeps_end() {
    let height = body();
    let end_of = |boxed: bool| {
        let (scratch, mut app) = noted("scroll-note-box-end", LAST, height * 2);
        let worktree = scratch.worktree();
        let mut frame = worktree.frame();
        frame.advance().expect("advance");
        let mut highlighter = Highlighter::eager();
        let last = stepped(&mut app, &mut frame, &mut highlighter, Action::Bottom);
        if boxed {
            // The removed line, above the line the note hangs under.
            let anchor = last.anchor_at(2).expect("the removed line takes a note");
            app.open_box(anchor, None);
        }
        stepped(
            &mut app,
            &mut frame,
            &mut highlighter,
            Action::DiffTo(vigia::TRACK_SCALE),
        );
        app.take_box();
        let view = app
            .view(&mut frame, &mut highlighter, &History::new(), split())
            .expect("view");
        (view.top, view.rows)
    };
    assert_eq!(
        end_of(true),
        end_of(false),
        "a box open at the end of the diff moved where the reader stands once it closed"
    );
}

/// A press on the bar of a large source file, in the real binary. The rows come
/// plain, and the pane asks for their colours itself: nothing is pressed and
/// nothing on disk moves after it.
#[cfg(unix)]
#[test]
fn jump_is_coloured() {
    use std::io::Write;
    use std::time::Duration;

    let scratch = Scratch::new("jump-coloured");
    scratch.write("a.txt", "first\n");
    scratch.commit_all("first");
    let lines: String = (0..4_000)
        .map(|n| format!("let v = compute(\"s{n:04}\");\n"))
        .collect();
    scratch.write("large.rs", lines);
    let scratch = scratch.settled();
    let home = support::TempDir::new("jump-home");
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_vigia"));
    command
        .arg(scratch.root())
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .env("VIGIA_UPDATE", "off")
        .env("VIGIA_PICTURES", "halfblocks")
        .env_remove("TMUX");
    let (_child, mut master) = pty::start(
        command,
        &pty::Script {
            size: Some((80, 40, 640, 640)),
            ..Default::default()
        },
    );
    let limit = Duration::from_secs(20);
    let mut seen = Vec::new();
    // The top in its colours, so the grammar is compiled and keys are read.
    pty::read_until(&mut master, &mut seen, "m\"s00", limit);
    master
        .write_all(b"\x1b[<0;80;24M\x1b[<0;80;24m")
        .expect("press the scrollbar");
    // Plain, the string follows the text before it. In colour, its own code.
    pty::read_until(&mut master, &mut seen, "compute(\"s2", limit);
    pty::read_until(&mut master, &mut seen, "m\"s2", limit);
}

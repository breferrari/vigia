---
id: VIGIA-1
title: Split render.rs, view.rs and lib.rs into modules
status: To Do
assignee: []
created_date: '2026-12-24T17:13:35Z'
labels:
  - process
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/683
type: task
ordinal: 1000
workflow_history:
  - at: '2026-12-24T17:13:37Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Three files hold a quarter of the shipped code. Found by a Rust standards review, 2026-10-20. Measured at ee5b1a0: `crates/vigia/src/render.rs` is 6,596 lines, `view.rs` 4,132 and `lib.rs` 3,570, out of about 39,800 in `crates/*/src`.

## What happens

- `render.rs` mixes the frame's layout, the sheet, the picture panels and the bar, with 200 functions in one module. `lib.rs` holds `Shell` and its event loop beside unrelated helpers.
- A change to one area recompiles and re-reviews the whole file. Review agents read it in slices and miss cross-slice interactions, which is a cost already seen in this repository's reviews.
- Private helpers are visible to everything in the file, so a boundary that SPEC draws (what draws, what decides) is not one the compiler sees.

## Why it matters

Phase 13 is "testable by construction". Module boundaries are the construction. #441 (build a `Shell` in a test) and #515 (one `Option<Overlay>`) both get easier once the overlay, sheet and frame code each live in a module with a narrow surface.

## Constraints

- Pure moves first, one module per commit, with no behaviour change. `git diff --stat -M` shows renames, and the full suite and budgets stay green at every commit.
- Split along what the code already separates, named by what it draws or decides (for example `render/{frame,sheet,bar,pictures}.rs`, `view/{scroll,follow,position}.rs`), with `pub(super)` rather than `pub(crate)` where possible.
- No new abstraction in this issue. A seam that needs a trait goes to its own issue.
- Time-box per #676: one file per pass if needed. Say so in the plan.

## Done when

- No file in `crates/*/src` is over about 2,000 lines, or the plan states why one is kept whole.
- The visibility of moved items is the narrowest that compiles.
- The suite, budgets and mutation baseline are unchanged.

**From the roadmap** (Foundation, right after 1.2.0): Split render.rs, view.rs and lib.rs into modules **Found by the standards review, 2026-10-20** **Moved from Phase 13: render, then view, then lib**

**Comments on the issue**

*2026-10-20, breferrari:*

Pull-forward, 2026-10-20 (reader asked; ruled by the coordinator): taken right after 1.2.0 ships, ahead of Phase 11. Phase 11's #666, #665, #664 and #663 all rework the frame and paint path inside render.rs (6,597 lines), view.rs (4,132) and lib.rs (3,713). Splitting first means those PRs land on modules with narrow surfaces instead of growing the monoliths, and they don't conflict with a split later. Done as three passes, one file each (render.rs first), each a pure move with no behaviour change and each inside the 3-hour box. #685 (no stable API; narrow the pub items) goes with it, since narrowing visibility is the same work.

*2026-10-20, breferrari:*

Updated 2026-10-20 (reader: "too late down the production line; we would benefit best if it were early"): taken now rather than after 1.2.0. It starts once #701 merges, so #701 isn't rebased into the split, and goes ahead of #677. It does not gate the 1.2.0 release.

*2026-10-20, breferrari:*

Order corrected, 2026-10-20 (reader agreed): the plan and module map are written now, and the first split PR merges right after 1.2.0 is tagged, not before. Splitting about 14,000 lines of the binary hours before the release rehearsal adds release risk for about a day of gain. Phase 11 does not start until all three files are split. The post-tag lane: #683 (render.rs → view.rs → lib.rs), with #685 in the same passes, then #515, #441 and #682.

*2026-10-20, breferrari:*

## render.rs split: plan and module map (pass 1 of #683)

Measured on main at 5c0d3d1: `crates/vigia/src/render.rs` is 6,597 lines. About 3,650 of them are free functions, types and constants, 2,150 are the `Painter` impl (lines 3691-5835), and 410 are two test modules (`tests` at 6173, `sheet_tables` at 6384). The boundaries below come from the file's own sections, and each module is named by what it draws or decides.

`render.rs` becomes `render/mod.rs` plus these children. Each child keeps an `impl Painter<'_>` block for the methods that draw its part, since an impl block may sit in any module that sees the type.

| Module | What moves (by current line) | About |
|---|---|---|
| `mod.rs` | `render` (2342), `Mode`, `Chrome`, `Painter` and its put helpers (`text_area`, `put`, `put_marked`, `put_runs_marked`, `put_right`, `put_right_parts`, `status_line`, `put_linked`), `PaintStats`, `Gesture` and `kept_keyboard` | 700 |
| `text.rs` | width and elision: `TAB_STOP`, `UNPRINTABLE`, `ELIDED`, `CONTINUES`, `WRAPPED`, `width_of`, `detabbed`, `span`, `gutter_width`, `content_width`, `elide_head`, `Printed`, `walk_of`, `printable`, `split_at`, `breaks_of`, `indent_of`, `emit`, `walk_printable` (5890-6172) | 300 |
| `layout.rs` | how the pane divides: the margin, caret, bar and rail constants and `const fn`s (244-450), `notice_area`, `Body`, `Areas`, `Scroll`, `body_layout`, `diff_height`, `regions`, `content_cells`, `box_cells`, `NoteCells`, `note_cells` (1758-2341) | 750 |
| `header.rs` | the header's facts and rungs: `FRAME_*`, `FOLLOW*`, `NOTHING_*` (450-488), `position_of`, `state_rungs`, `position_rungs`, `frame_cell`, `fixed_width`, `memory_cell`, `diagnostic_rungs`, `Right`, `counts_edge`, `hidden_of`, `facts_of`, `header_left`, `position_token`, `token_in`, `token_of`, `chosen_rung`, `empty_state_with` (577-1006); `Painter::header`, `tint_readouts` | 600 |
| `footer.rs` | the hint bar and voice: `HINT_*`, `Footer`, `voice_style`, `footer_right`; `Painter::footer` | 250 |
| `list.rs` | the file list's row: `ROW_LAYOUTS`, the counts, churn, sparkline and heat code (`Half`, `Columns`, `Heat`, `Band`, `Slice`, `heat_at`, `Bucket`, `spark_of`, `fitting*`, `SPARK_*`, `HEAT_*`, `PULSE_RUNGS`, `MARK_RUNGS`, `mark_glyph`, `has_heat`, 1143-1612); `Painter::list`, `group_row` | 700 |
| `scrollbar.rs` | `Bar`, `bar_column`, `bar_for`, `planning_width`, `reserved`, `past`, `scrollable`, `STEP_*`, `MIN_TRACK`, `BAR_THUMB`, `BAR_TRACK`, `RULE` (1042-1142); `Painter::scrollbar`, `bar_cell`, `rule` | 300 |
| `overlay/menu.rs` | `menu_plan`, `MenuPlan`, `menu_cell`, `menu_drawn`, `menu_rows_of`, `overlay_counter`; `Painter::menu`, `menu_row`, `overlay_head` | 300 |
| `overlay/positions.rs` | `positions_title`, `positions_splice`, `positions_plan`, `PositionsPlan`, `overlay_target`, `positions_drawn`, `positions_rows_of`, `spelled_age`; `Painter::positions`, `position_row`, `position_facts` | 350 |
| `overlay/sheet.rs` | `fields_of`, every `sheet_*` plan fn, `Group`, `Line`, `column_lines`, `shown_of`, `sheet_plan`, `Fit` and its fits, `Shape`, `Column`, `SheetPlan` (2825-3650); `Painter::sheet` through `sheet_row`; the `sheet_tables` test module | 1,100 |
| `body.rs` | the diff: `Heading`, `Rows`, `Section` (1007, 2681-2824), `Painter::picture`, `body`, `file_row`, `content_runs`, `push_split`, `push_run`, `line_row` | 900 |
| `notes.rs` | the note box: `NOTE_ICON`, `RESOLVED_ICON`, `NOTE_BAR`, `DISMISS`, `WORD_INSET`, `word_tail`, `edge_width`, `Mark`, `NoteCount`, `count_cell`; `Painter::note_row`, `note_runs`, `box_row`, `corners`, `box_edge` | 450 |

Rules for the pass:
- A pure move. No item changes, every signature stays, and the crate-visible API (`crate::render::*`) is unchanged through `pub use` in `mod.rs`. Visibility narrows to `pub(super)` wherever that compiles (#685's narrowing for these items). Nothing new: no trait, no abstraction.
- `tests` stays in `mod.rs` or moves to `render/tests.rs`, unchanged. Each child's own tests move with it.
- Proof: `git diff -M --stat` shows moves. The full suite, the release budgets and `first_paint` pass on every commit. One commit per module, in the order above (leaves first, `text` and `layout`), so a bisect lands on one move.
- Reviews: /simplify, /two-axis-review and code-review through the Skill tool. One scoped mutation pass: about 5 existing gates whose fixed code moved (an elision gate, a scrollbar gate, a sheet-geometry gate, a note-box gate, a layout gate), each confirmed still to fail when its fix is removed.

Open question for whoever takes it: `Painter`'s fields go `pub(super)` so the child impl blocks can reach them. The fields are private to `render` today, so this widens nothing outside it.

*2026-12-15, breferrari:*

Plan, render.rs pass: updated module map

Measured on main at 2f51d3d. `crates/vigia/src/render.rs` is 8,098 lines, up from 6,597 when the first map was written. It now holds two overlays that map did not have: the history panel and the worktree menu. Every item was assigned to a module by script, and the assignment covers 8,092 of the 8,099 lines counted (the rest is the header and imports). This replaces the map of 2026-10-20.

## Modules

`render.rs` stays as the parent with a `render/` folder beside it, as `pictures.rs` and `git.rs` already do. The old map said `render/mod.rs`. Keeping the file keeps its blame, and the gates that name it by path keep reading it.

| Module | What it holds | Lines, about |
|---|---|---|
| `render.rs` | `render`, `Mode`, `Chrome`, `Beat`, `PaintStats`, `Painter` and its put helpers | 500 |
| `render/text.rs` | width, elision, wrapping, the fitting ladder, `widest`, `wrapped_two` | 360 |
| `render/layout.rs` | margins, caret, rail, `Body`, `Areas`, `Scroll`, `regions`, `box_cells`, `note_cells`, `notice_area` | 790 |
| `render/scrollbar.rs` | `Bar`, `bar_for`, `planning_width`, the steps and the thumb; the `tests` module, which tests only this | 440 |
| `render/header.rs` | the header's facts and rungs, the position and worktree tokens, the empty state | 680 |
| `render/footer.rs` | the hint bar, the voice, `Footer` | 220 |
| `render/list.rs` | the file list's row ladder, counts, heat and sparkline | 680 |
| `render/body.rs` | the diff, its headings and pictures | 850 |
| `render/notes.rs` | note rows, the note box, marks, `NoteCount` | 430 |
| `render/overlay.rs` | what the overlays share: the frame, the head, the close target, `age`, `row_ink`, `menu_pair` | 250 |
| `render/overlay/menu.rs` | the config menu | 480 |
| `render/overlay/worktrees.rs` | the worktree menu; the `menu_tests` module | 600 |
| `render/overlay/history.rs` | the history panel | 650 |
| `render/overlay/sheet.rs` | the gesture sheet; the `sheet_tables` module | 1,200 |

The largest is about 1,200 lines, under the issue's 2,000.

`Painter` stays in `render.rs`, and each module adds its own `impl Painter<'_>` block. A child module can read its parent's private fields, so `Painter`'s fields stay private. That answers the question the first map left open.

## Pull requests

Six, each based on main, one commit per module:

1. The gate changes below, then `text` and `scrollbar`. About 800 lines moved.
2. `layout` and `header`. About 1,470.
3. `footer` and `list`. About 900.
4. `body` and `notes`. About 1,280.
5. `overlay`, `menu` and `worktrees`. About 1,330.
6. `history` and `sheet`. About 1,850.

## Gates that read the file by path

Three gates would keep passing while covering less. The first commit changes them, before anything moves.

- `terminal.rs`, `SOURCES`: the scans for stray terminal writes and for exits that skip the destructors read a fixed list, and the list is checked only against the modules `lib.rs` declares. A file under `render/` would not be scanned. The check will also read the modules each listed file declares. `pictures/pdf.rs` is missed today for the same reason and is added.
- `register.rs`, `RATIO_CEILING`: the comment ceiling is per file, and a file not in the table has none. The `render.rs` entry will count `render.rs` and everything under `render/` together. The ceiling stays 3213; the ratio today is 2693.
- `bars_decided_once` counts calls of `bar_for(` in `render.rs`. It will count over all the render modules and still expect 2.

## Rules

- Pure moves. No behaviour, pixel, name or signature change. Snapshots are not touched.
- The paths other code uses (`render::Chrome`, `render::regions` and the rest) stay, through re-exports in `render.rs`.
- Moved items get the narrowest visibility that compiles: private, then `pub(super)`, then `pub(in crate::render)` for what an overlay gives its grandparent.
- No new trait or abstraction. #515 comes later.

## Proof

- `git diff -M --stat` cannot show these as renames, because one file becomes many. Instead, each pull request carries a check that the lines removed equal the lines added, apart from visibility, `use`, `mod`, `impl Painter` wrappers, module docs and formatting. Anything else is listed by hand in the body.
- The snapshot files are unchanged in the diff.
- Each commit builds, passes clippy, and passes the render, legibility, palette, rail and register tests locally. The full suite and the budgets run in CI.
- One mutation check per pull request on a gate whose code moved, plus one on each of the three changed gates: a forbidden call placed in a child module has to fail the scan.

## Not in this pass

`view.rs` and `lib.rs` follow as their own passes, each with its own map. `lib.rs` waits for #974.

*2026-12-15, breferrari:*

Plan, view.rs pass: module map

Measured on main at 66642f8. `crates/vigia/src/view.rs` is 4,218 lines: about 3,550 of code and a 655-line test module. Every item was assigned by script. No code moves until `render.rs` is fully merged.

## Modules

`view.rs` stays as the parent with a `view/` folder beside it, as with `render.rs`.

| Module | What it holds | Lines, about |
|---|---|---|
| `view.rs` | `View`, `Viewport`, `Row`, `FileEntry`, `Anchor` and the small queries on them; the `tests` module | 1,050 |
| `view/list.rs` | the pinned list: `ListRow`, `Slot`, `list_plan`, `last_top`, `following_top`, `file_at`, `take_list` | 270 |
| `view/heat.rs` | `HeatBucket`, `Scale`, `NoteMark`, `FileNotes`, and the projection of hunks and notes onto a file's length | 180 |
| `view/blocks.rs` | what one file's block costs in rows and where follow lands in it; the size line of a picture | 340 |
| `view/position.rs` | `Position`, and turning a place in the diff into a row and back | 140 |
| `view/notes.rs` | a note's rows, its answer, and the box it is typed in | 870 |
| `view/collect.rs` | building the rows of a frame: `collect` and the seven methods under it | 1,160 |
| `view/anchor.rs` | what a pointer or a selection is over: `anchor_at`, `offset_of`, `note_at`, `lines_in` | 200 |

## Two functions stay whole

`collect_rows` is 411 lines and `wrap_rows` is 383. They are most of `view/collect.rs`. Splitting a function is not a pure move, and this pass only moves, so they go as they are. If they should be broken up, that is its own issue.

## The tests stay together

The 655-line test module shares its fixtures (`line`, `diff`, `hunk`, `kinds`, `three_hunks`) between the heat tests and the landing tests. Dividing the tests would mean copying the fixtures or adding a module for them. They stay in `view.rs`, unchanged. A few functions that only the tests and one module use are `pub(super)` for that reason.

## Pull requests

Three, one commit per module:

1. `list`, `heat` and `position`. About 590 lines.
2. `blocks` and `notes`. About 1,210.
3. `collect` and `anchor`. About 1,360.

## Gates

The gate changes in #979 already cover `view/`: the terminal scans follow the modules each file declares, and the comment ceiling for `view.rs` counts the folder too. No other test reads `view.rs` by path.

The rules and the proof are the same as for `render.rs`: pure moves, no name or signature change, the same paths through re-exports, the narrowest visibility that compiles, and a line comparison in each pull request.

*2026-12-24, breferrari:*

`view.rs` is split (#995): it went from 4,844 to 1,152 lines, with seven modules beside it. `render.rs` was split in #994. `lib.rs` is still one file, so this issue stays open.
<!-- SECTION:DESCRIPTION:END -->

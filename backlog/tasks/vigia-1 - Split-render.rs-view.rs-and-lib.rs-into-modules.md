---
id: VIGIA-1
title: Split render.rs, view.rs and lib.rs into modules
status: Done
assignee:
  - '@breferrari'
created_date: '2026-12-24T17:13:35Z'
updated_date: '2026-12-25T08:33:01Z'
field_updated_at:
  status: '2026-12-25T08:33:01.100Z'
  assignee: '2026-12-25T06:51:00.673Z'
  content: '2026-12-25T08:33:01.100Z'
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
  - at: '2026-12-25T06:51:00Z'
    from: To Do
    status: In Progress
  - at: '2026-12-25T08:33:01Z'
    from: In Progress
    status: Done
    checked: {ac: [1, 2, 3, 4, 5, 6]}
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

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 lib.rs is split into shell.rs and shell/, and no file in the split is over 2,000 lines
- [x] #2 Moved items have the narrowest visibility that compiles, and Shell's fields stay private
- [x] #3 The lines removed equal the lines added, apart from the differences the PR lists
- [x] #4 Every test that was in lib.rs still exists and passes, and no snapshot changes
- [x] #5 A module that shell.rs declares cannot be left out of the source scans
- [x] #6 The budgets and first_paint pass in release
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
# Split of lib.rs

Base: main at 9fea5a8e. `render.rs` was split in #994 and `view.rs` in #995. `crates/vigia/src/lib.rs` is the last of the three: 6,329 lines, 4,585 shipped and 1,744 of tests. This pass moves code and changes no behaviour, name, signature, pixel or snapshot.

## Other long files

The first "Done when" line says no file in `crates/*/src` is over about 2,000 lines, or the plan states why one is kept whole. Besides `lib.rs`, eight files are over today:

| File | Total | Before its first test module |
|---|---|---|
| vigia-core/worktree.rs | 4,758 | 4,086 |
| vigia/pictures.rs | 4,093 | about 2,510 |
| vigia-core/others.rs | 3,285 | 2,657 |
| vigia/app.rs | 3,051 | 2,889 |
| vigia-core/frame.rs | 2,968 | 2,458 |
| vigia/mcp.rs | 2,890 | 2,806 |
| vigia-core/highlight.rs | 2,638 | 1,910 |
| vigia-core/watch.rs | 2,420 | 1,414 |

At ee5b1a0, where the task was measured, only two of these were over 2,000, and barely: pictures.rs 2,146 and worktree.rs 2,120. The title and the description name three files.

This task finishes with `lib.rs`. `highlight.rs` and `watch.rs` stay whole, because under 2,000 lines of each ship. The other six are VIGIA-80 to VIGIA-85, one file per pass: they hold about 17,000 shipped lines and do not fit one 3-hour pass. Ruled 2026-12-25, session. User-facing: none.

## What it rests on

- The task's constraints: pure moves, one module per commit, no new abstraction, narrowest visibility, one file per pass if needed.
- The maps and rules of the render and view passes, on the task and in PRs #994 and #995: the parent file stays beside a folder of the same name, and a line comparison proves each move.
- "`lib.rs` waits for #974": #974 closed 2026-12-15, so nothing holds it.
- Vault: `projects/vigia/notes/2026-12-15 Coordinator State — vigia.md` (the pass order: #683, then #685, #515, #441, #682), `projects/vigia/notes/2026-12-24-release-vigia-1100-and-split-viewrs.md` (`lib.rs` is what is left), `memories/2026/09/2026-09-04 A source-scan gate finds its own subject in places the code.md` (a source scan can match a comment, itself, or a window that slid), `memories/2026/09/2026-09-09 Scope a test run by the gates that watch the files, not by.md` (run `register` and `package` too). Nothing else recorded on how to divide `Shell`.
- Against it: 15 or more tests read `lib.rs` as text, because nothing can build a `Shell` (VIGIA-4). A move can leave such a test passing over less, or failing on spelling. The first commit deals with that before any code moves. It is not a reason to wait: VIGIA-3 and VIGIA-4 both edit `Shell` and come after this.

## Module map

`lib.rs` keeps the crate's front: module list, re-exports, `Failure`, `VERSION`, `Request`, `request_for`, `sweep_displaced`. The event loop goes to a private `mod shell`. That is a real gain over `lib.rs` as parent: a private field of a struct in the crate root is visible to the whole crate, and in `shell.rs` only to `shell` and its children. No field needs a wider visibility.

Every shipped item was assigned by script; none is left over. Lines are before headers and imports.

| Module | What it holds | Lines, about |
|---|---|---|
| `lib.rs` | the crate's front | 230 |
| `shell.rs` | `Shell`, its `Drop`, `run`, `started`, `arm_frame`, `hand_over`, `shown`, `sized`, `weigh`, `epoch_now`, `short_name` | 640 |
| `shell/wake.rs` | `Wake`, `TreeWakes`, `current`, `drain`, `DRAIN_CAP`, `writer_wakes`, `warmed`, `watch_others`, `spawn_watch`, `spawn_input` | 270 |
| `shell/visit.rs` | `visit` (the loop), `Leave`, `elsewhere_of`, `worth_warming`, `comes_home`, `arrival_line` | 640 |
| `shell/footer.rs` | the messages: alert words, `Waiting`, `Showing`, `Arrival`, `owed`, lingers, the arrival and departure effects; `say`, `show`, `show_next`, `begin_leaving`, `settle_leaving`, `settle_footer` | 340 |
| `shell/switch.rs` | changing worktree: `open_tree`, `enter_worktree`, `leave_worktree`, `arm_watches`, `watch_folders`, `follow_folder`, `opening`, `open_home` and their alerts | 340 |
| `shell/noting.rs` | the note box, the store, sending, and the sessions notes go to: `open_box` to `settle_send`, `sync_sessions`, `ask_claude`, `grant` | 800 |
| `shell/settings.rs` | the menu's changes and the config file: `flip_menu`, `save`, `watch_config`, `settle_config`, `adopt_file`, `use_protocol`, `ask_update` | 250 |
| `shell/gestures.rs` | `apply`, `stand`, `walk_failed`, selection and press handling, scroll marks, the history list's moves | 390 |
| `shell/paint.rs` | `draw`, `paint`, `chrome`, `relayout`, `patience`, the counts, warming, picture uploads, `SKIP_*`, `STALE`, `Overlays`, `MenuRead` | 690 |
| `shell/tests.rs` | the tests that read the shell's source, and the few that span modules | about 1,300 |

The `footer` tests go to `shell/footer.rs`, and the batch and `forced_at` tests to the module they test. `visit` (586 lines) and `run` (340) move whole: splitting a function is not a move. VIGIA-77 is the same call for `collect_rows` and `wrap_rows`. This plan files no task for them.

## Commits

1. `test:` the gate changes below, while `lib.rs` is still whole. All green, no code moved.
2. Move the event loop to `shell.rs` with its tests. `lib.rs` is the front from here.
3. to 10. `wake`, `footer`, `switch`, `noting`, `settings`, `gestures`, `paint`, `visit`, one each.
11. `shell/tests.rs`.

Then the task's closing edits. `crate::Wake` has two users (`signal.rs:7`, `terminal.rs:1645`); both change to `crate::shell::Wake`.

## Source gates

- **The scans in `lib.rs`'s tests** each do `include_str!("lib.rs")` and cut at `#[cfg(test)]`. One helper, `shipped() -> String`, joins the shipped part of each file from a list, `SHELL`, in the order `shell.rs`, `visit.rs`, then the rest. Negative scans ("`drift(` never runs on the loop thread") then still cover all of `Shell`. New test `shell_files_listed`, added in commit 2 when `shell.rs` exists: every `mod x;` that `shell.rs` declares is in `SHELL`, so a later module cannot be skipped.
- **Order needles.** Each was located by script. Every pair whose order is asserted lands in one module (`run` in `shell.rs`, the loop in `visit.rs`, the draw in `paint.rs`), so the order means what it did.
- **Three needles break on `pub(super)`** and are loosened in commit 1: `"\n    fn draw("` (two places), the bound `"\n    fn "` in `the_note_reaches_the_store_before_it_reaches_a_socket` (it must also stop at `pub(super) fn`), and `"fn flip_menu(&mut self, action: Action"` (rustfmt wraps the longer signature).
- **`tests/update.rs`** (2 tests), **`tests/standing.rs`** and **`tests/soak.rs`** include `lib.rs`. Each reads the module that holds its subject, in the commit that moves it. A missing subject fails them already, since each looks for text that must be there.
- **`terminal.rs`, `SOURCES`** gains the new files. The check on declared modules already forces this.
- **`register.rs`, `RATIO_CEILING`.** The front alone is about 45 comment lines per hundred of code, over the 34.69 ceiling, because it is mostly docs. Moving the row to `shell.rs` would leave `lib.rs` unbounded. So the `lib.rs` row counts `lib.rs`, `shell.rs` and `shell/` as one, as #994 did for `render`. The ceiling stays 3469.

## Prior art

**1. Can a child module's `impl Shell` block use `Shell`'s private fields?** Yes. Rust Reference at e88e8314, visibility-and-privacy.md: "If an item is private, it may be accessed by the current module and its descendants." And implementations.md: "A type can also have multiple inherent implementations. An implementing type must be defined within the same crate as the original type definition." https://github.com/rust-lang/reference/blob/e88e83147c199adbf35ebf3619278fb20d310037/src/visibility-and-privacy.md. Case against, probed on rustc 1.100.1: a private method in one child is refused in a sibling (E0624). So methods called across modules become `pub(super)`, and fields stay private. Confirms the map.

**2. Do the public paths survive a private `mod shell`?** Yes, same reference page: "Rust allows publicly re-exporting items through a `pub use` directive." `lib.rs` already does this for `app`, `input`, `render` and `view`. Case against: intra-doc links can break on a move. The docs build with `-D warnings` runs on every commit; #995 did the same.

**3. What does `include_str!` resolve against?** The including file: "The file is located relative to the current file (similarly to how modules are found)", rust 1.100.1, library/core/src/macros/mod.rs. https://github.com/rust-lang/rust/blob/1.100.1/library/core/src/macros/mod.rs. So paths change when tests move to `shell/tests.rs`, and a wrong path does not compile. Case against: a path that compiles can name a file without the subject, and then a check that a word is absent passes. So those checks read every shell file, and `shell_files_listed` holds the list.

**4. Can git prove the move?** Not by rename, since one file becomes many. git 2.50.0, blame-options: `-C` will "detect lines moved or copied from other files that were modified in the same commit", so blame still works with `git blame -C`. https://github.com/git/git/blob/v2.50.0/Documentation/blame-options.adoc. The proof stays the line comparison #994 and #995 used. Case against: comparing lines as a bag misses a reorder inside a body, so each moved item is also compared as a whole block, by name.

Searches of the rust-lang/rust and rust-lang/rustfmt issues for private fields in child impls, moved doc links, relative `include_str!` paths and signature wrapping returned no results at all, so the case against rests on the probe and the compiler, not on those searches.

**5. Does the split change the generated code?** *Unverified*: whether rustc divides one crate into codegen units by module was not looked up. The release budgets settle it, and nothing else in the plan depends on it.

## Premises

| Premise | Could be false if | Answer |
|---|---|---|
| Child modules reach `Shell`'s private fields | privacy were per file | measured: probe compiles with `unreachable_pub` denied |
| No other module reaches into `lib.rs`'s private items | something used `crate::x` | read in source: only `crate::Wake`, two places |
| Every item has a home | the map missed one | measured: script assigns 4,584 of 4,585 lines, none unassigned |
| No module passes 2,000 lines | headers and tests added too much | measured: largest is `shell/tests.rs`, about 1,300 |
| The terminal scans accept `shell/tests.rs` as shipped text | a test held a banned word such as `stdout()` or `print!(` | read in source: none does |
| No workflow, script or spec names a moved test or `lib.rs` | a filter used `tests::name` | read: none in `.config`, `.github`, `.claude/scripts`, `specs` |
| The names in `pub use shell::{...}` are all that outside code uses | a test used one not re-exported | the compiler checks it |

None is assumed.

## Checks on the record

- No invariant changes. I1's budget is *0 wakeups while idle*; the scans that hold the untimed receive and the timeout arm keep their asserts and read `visit.rs` and `paint.rs`.
- Frame budget: `AGENTS.md` records 2.4ms p50 of 16ms. Not remeasured here. All of this stays in one crate, so no call crosses a crate boundary. The coordinator runs the gates alone, before the merge: `cargo test --release --test budgets` and `cargo test --release --test first_paint`. They decide whether the split costs anything.
- No refusal is cited. "Pure moves" and "no new abstraction" are the task's words.
- No spec change.

## Promises

- New: `crates/vigia/src/shell.rs` and `crates/vigia/src/shell/{wake,visit,footer,switch,noting,settings,gestures,paint,tests}.rs`.
- Changed: `crates/vigia/src/lib.rs` (about 250 lines left), `signal.rs` and `terminal.rs` (paths, `SOURCES`), `crates/vigia/tests/{register,update,standing,soak}.rs`, the task file.
- Signatures: none changes except visibility. Public names stay at `vigia::`: `run`, `shown`, `sized`, `arm_frame`, `epoch_now`, `worth_warming`, `comes_home`, `arrival_line`, `arrival`, `departure`, `linger_for`, `SCROLL_LINGER`, `SKIP_CEILING`.
- New test: `shell_files_listed`, asserting every module `shell.rs` declares is scanned.
- Kept tests: every test function in `lib.rs` today exists after, with the same asserts. Checked by comparing `cargo nextest list` names, module path aside.
- No snapshot file in the diff.
- PR body: the line comparison, with every line that is not a move listed.

## Proof

- Each commit: clippy on all targets with warnings denied, docs with `-D warnings`, `-p vigia --lib`, `register`, `update`, `standing`.
- Last commit: the workspace suite, doctests, Windows clippy (this code has `cfg(windows)` parts).
- Mutations, about 8 in one run: a module dropped from `SHELL`; a `process::exit` in `shell/visit.rs`; `self.save(` added to `apply`; a `drift(` read added to `gestures.rs`; the post before the write in `commit_box`; `settle_pairs` removed before a paint; `watch_lost` removed; the overlays record removed from `draw`. Each must fail a test.

## Out of scope

Breaking up `visit` or `run`; one `Option<Overlay>` (VIGIA-3); a testable `Shell` (VIGIA-4); narrowing the public items (VIGIA-2); the eight other files.

## Size and review

About 6,200 lines added and 6,200 removed; under 200 are not moves. Class `full`. It moves the frame path and the loop, a core area, so the full sequence of step 6 runs, with briefs that point reviewers at the lines that are not moves. #995 carried `internal`, but step 7 now says any path under `crates/*/src/` is `release`, a refactor included. So: label `release`, title `fix: split the event loop out of lib.rs into modules`, `Release-note: The event loop's source is split into modules. Nothing the program does changes.`
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Other files: this task finishes with lib.rs. highlight.rs (2,638 lines) and watch.rs (2,420) stay whole, because under 2,000 lines of each ship (1,910 and 1,414) and the rest is tests. The six other files over 2,000 lines are VIGIA-80 to VIGIA-85. Ruled 2026-12-25, session. User-facing: none.

Deviation: the notes module is shell/noting.rs, not shell/notes.rs. The crate has a notes module already, and shell.rs uses both names.

Deviation: settle_send is in shell/footer.rs, elsewhere_of and worth_warming in shell/paint.rs, comes_home and started in shell/gestures.rs, and shown, sized and weigh in shell/visit.rs. Each sits beside its only caller, which narrows its visibility. Found in review.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
lib.rs went from 6,329 lines to 222. The event loop is in shell.rs and shell/{wake,visit,footer,switch,noting,settings,gestures,paint,tests}.rs, the largest 1,174 lines. PR #1170.

Evidence: 2,473 vigia tests pass on the head and no snapshot changed. Every old test name is there, plus shell_files_listed. Items and lines were compared before and after, and the PR lists the differences. Of eight mutations, seven fail a test and one no longer compiles. In release, vigia's budgets pass 49 of 49 and first_paint 11 of 11 on Linux, macOS and Windows. unpaired_text_budget in vigia-core fails on Windows, as it did on main the night before.
<!-- SECTION:FINAL_SUMMARY:END -->

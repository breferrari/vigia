---
id: VIGIA-77
title: Split collect_rows and wrap_rows into their stages
status: To Do
assignee: []
created_date: '2026-12-24T17:16:47Z'
labels: []
milestone: m-3
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/987
type: task
ordinal: 77000
workflow_history:
  - at: '2026-12-24T17:16:49Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Two functions in `crates/vigia/src/view.rs` are each longer than most modules: `View::collect_rows` is 411 lines and `View::wrap_rows` is 383. Both run on every frame that rebuilds the rows. Found while splitting `view.rs` for #683, which moves them whole into `view/collect.rs`, because breaking up a function is not a pure move.

## What each one does, in stages

`collect_rows` walks the changed files and gathers the logical rows of one screen:

1. Reads the viewport, drops history and notes when the pane shows a still picture, and opens the highlighter pass.
2. Groups the notes by path and finds which run or runs of the diff hold each path. Counts the notes that match nothing.
3. Where a path is both staged and unstaged, decides which run its notes and the open box belong to.
4. Walks files from the requested position until the screen is full: finds where the top lands, lands follow on a hunk, and collects each file's block.
5. If the walk ended short of a full screen, restarts it once from `last_screenful`.
6. Decides whether the screen is at the bottom, then calls `wrap_rows`, `take_list` and `measure`.

Stages 2 and 3 are the cleanest seam: they read the changed set and the notes and produce `by_path`, `runs_of`, `chosen` and `boxed_run`, which the rest only reads. Stages 4 and 5 share `view`, `walked`, `aim`, `skip` and `index`, and belong together.

`wrap_rows` turns those logical rows into display rows:

1. Finds the gutter and the content width, and where each row breaks.
2. Counts the rows that notes, pictures and the box add under each line.
3. Returns early when nothing wraps and nothing hangs under a row.
4. Works out how many display rows to drop off the front, and pulls the window to the caret when a box is open.
5. Builds the display rows that fit the window.
6. Carries the marks, the box, the ranged rows and the segments over to the new row numbers.

Stages 1 and 2 only measure, and stage 4 is arithmetic on what they return. `display_rows` already counts the same rows for another caller, so a shared measuring step may remove a second copy. That overlap has not been checked line by line.

## Constraints

- Length alone is not a reason to start. Take this when a change needs one of these stages on its own, or when a test needs to reach one.
- Measure before and after. Both are on the frame path, so the pull request carries the release frame budget on main and on the branch, run alternately.
- No behaviour change, and no snapshot changes.

## Done when

- The stages that are split out have names and can be tested on their own.
- The frame budget is no worse than on main.

**From the roadmap** (Phase 14 — the instruments): Split `collect_rows` and `wrap_rows` into their stages
<!-- SECTION:DESCRIPTION:END -->

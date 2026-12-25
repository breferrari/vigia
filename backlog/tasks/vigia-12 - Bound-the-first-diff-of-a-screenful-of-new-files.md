---
id: VIGIA-12
title: Bound the first diff of a screenful of new files
status: In Progress
assignee:
  - '@breferrari'
created_date: '2026-12-24T17:14:00Z'
updated_date: '2026-12-25T09:22:24Z'
field_updated_at:
  status: '2026-12-25T09:22:24.218Z'
  assignee: '2026-12-25T09:22:24.218Z'
  content: '2026-12-25T09:22:24.218Z'
labels:
  - performance
milestone: m-0
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/1079
type: task
ordinal: 12000
workflow_history:
  - at: '2026-12-24T17:14:02Z'
    status: To Do
  - at: '2026-12-25T09:22:24Z'
    from: To Do
    status: In Progress
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
A paint reads again, itself, the files it has read before for at most 2ms, and the worker reads the rest ([#73](https://github.com/breferrari/vigia/issues/73)). A small file that was never drawn is outside that bound. `Frame::hand` keeps it on the paint however much the paint has spent, because it has no older diff to stand in for it.

So when an agent writes a screenful of new or newly changed files at once, one paint takes the first diff of all of them.

[#1059](https://github.com/breferrari/vigia/issues/1059) does not cover this. It moves the first count of every changed file off the first paint. The first diff of the drawn ones is a separate read, in `Frame::diff`, and stays on the paint after it.

## What is known

- Read in the code on 2026-12-23. Found by the work on #73, whose pull request lists it as not bounded.
- The worst diff of a file just under the worker's 16 KiB threshold is 3.9ms on an M1 Max (#73). A pane of 80x60 draws 56 files. The product, about 220ms against I4's 16ms, is worked out and not measured. Ordinary edits are far cheaper.

## Constraint

A new file drawn without its diff is two rows, and the screen would move under the reader when the diff lands. The count can already know the height by then, so the rows could be kept.

## Done when

- The paint after a screenful of files is first written is measured, for ordinary edits and for the worst case.
- If it misses 16ms, that paint is inside it, nothing on the screen moves when a diff arrives, and a budget gate covers it.

**From the roadmap** (Phase 11 — off the paint): Bound the first diff of a screenful of new files **Found by [#73](https://github.com/breferrari/vigia/issues/73)**
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 The paint after a screenful of files is first written is measured, for ordinary edits and for the worst case
- [ ] #2 That paint holds 16ms p99 in the file list, with a rail, and with wrap on
- [ ] #3 Nothing on the screen moves when a diff handed over by the list arrives
- [ ] #4 The diff body holds 16ms p99 with as many first diffs as fit on it
- [ ] #5 Spec §6 states the rule with its measured numbers
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
A file-list row is one row high whatever its diff says, so the list may hand a first diff to the worker and nothing moves. The diff body keeps reading small files itself, because every file there takes rows and few fit.

1. `Frame::row_diff_with`: `diff_with` for a row of one height. Past `DRAWN_SHARE`, 2ms, a small file never read goes to the worker, and the paint waits for answers within `HANDED_WAIT` as it does now. `View::take_list` calls it. `diff` and `diff_with` keep their promise, also for a file the list queued on an earlier paint.
2. The opening paint uses its own 30ms clock in place of the 2ms, so an ordinary first frame is drawn whole.
3. A paint that hands over a first diff counts no other file for the first time: it has no total to show. The estimate of a short count takes in the diffs the paint read itself and the rows it handed over, so the header keeps its last total through a short burst.
4. With wrap on, or a note on the screen, the counts run before the list. The 8ms count clock then starts at the paint's first read of a never-read file, a body diff included, and a list that finds it spent hands its rows over and does not wait.
5. Spec §6: the 2ms paragraph, in its own commit.

Core tests: list_rows_handed, queued_row_read_in_body, handed_row_ends_counts, counted_row_keeps_total, counts_then_list, opening_rows_stay_here, dead_worker_reads_rows. Shell tests: list_landing_moves_nothing, handed_rows_hold_total. Budgets: first_diffs_budget, first_body_budget.

Out of scope: reserved rows for body files unless first_body_budget misses 16ms, files over 16 KiB, the 10,000-file landing, one repaint per landed answer.
<!-- SECTION:PLAN:END -->

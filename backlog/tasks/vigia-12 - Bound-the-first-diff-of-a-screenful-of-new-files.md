---
id: VIGIA-12
title: Bound the first diff of a screenful of new files
status: To Do
assignee: []
created_date: '2026-12-24T17:14:00Z'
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

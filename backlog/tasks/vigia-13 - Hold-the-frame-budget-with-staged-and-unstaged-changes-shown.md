---
id: VIGIA-13
title: Hold the frame budget with staged and unstaged changes shown
status: To Do
assignee: []
created_date: '2026-12-24T17:14:03Z'
labels:
  - performance
milestone: m-0
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/1076
type: task
ordinal: 13000
workflow_history:
  - at: '2026-12-24T17:14:05Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
With `a` on, a frame that redraws while an agent rewrites many files, some of them staged, takes 18.8ms at p50. I9 allows 16ms at p99.

## What happens

`budgets.rs::what_the_staged_run_costs_the_frame_it_is_drawn_in` prints this number and does not gate it. The fixture has 100 files of 500 lines, half of them staged, and rewrites all 100 before every frame.

| Build | Both runs, p50 | Unstaged alone, p50 |
|---|---|---|
| v1.7.0 | 18.7 to 18.9ms | 13.0 to 13.1ms |
| main with #736 | 18.8 to 18.9ms | 13.0 to 13.1ms |

Release, Apple M1 Max, quiet machine, 2026-12-23, two runs of each. So it is not a new cost.

## Who meets it

A reader who shows staged changes beside unstaged ones (`a`, or `staged = on`; the default is off) while a formatter, a branch switch or an agent rewrites about a hundred files that are partly staged. Each frame of the burst is late by about 3ms at the middle. A frame where few files changed is not this one. Slower machines were not measured.

## Not known yet

Where the 5.8ms of the second run goes: its own status walk, the second diff of each file, or the longer list. Measure that before choosing a fix.

## Done when

The frame holds I9 with both runs shown, and the test gates it.

Found while building #736.

**From the roadmap** (Phase 11 — off the paint): Hold the frame budget with staged and unstaged changes shown **Found by [#736](https://github.com/breferrari/vigia/issues/736)**
<!-- SECTION:DESCRIPTION:END -->

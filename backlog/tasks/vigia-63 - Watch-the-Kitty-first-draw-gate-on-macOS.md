---
id: VIGIA-63
title: Watch the Kitty first-draw gate on macOS
status: To Do
assignee: []
created_date: '2026-12-24T17:16:12Z'
labels:
  - internal
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/856
type: task
ordinal: 63000
workflow_history:
  - at: '2026-12-24T17:16:14Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
First sighting. `crates/vigia/tests/budgets.rs::pictures_first_draw_large` failed once on the macOS nightly runner, on run 49086940565 (a probe branch for #839 whose only changes were a vigia-core budgets probe and #854's test change).

## What the gate compares

It draws a picture's first frame on a 300x100 pane at a 20x40 cell, three rounds each, in Kitty and in half-blocks, interleaved. It keeps the round with the least thread CPU for each. It fails when Kitty is over `1.5 × half-blocks + 2 ms` in both wall time and thread CPU; over on the wall alone is put down to the host.

## The two macOS nights

| Run | Kitty (wall, thread CPU) | Half-blocks (wall, thread CPU) | Result |
|---|---|---|---|
| 49086940565 (probe) | 33.0 ms, 31.0 ms | 19.4 ms, 19.2 ms | failed: 31.0 ms is over the 30.8 ms limit |
| 49087229038 (#854's head) | 25.5 ms, 24.9 ms | 134.9 ms, 30.3 ms | passed |

The failure is by 0.2 ms of thread CPU. Thread CPU does not move with a busy neighbour the way wall time does, which is why this is recorded on one sighting. The two nights also disagree on half-blocks' own CPU (19.2 against 30.3 ms), so the base of the ratio moves by half between runs on the same runner image.

## Done when

A second sighting gets a diagnosis, or the next nights pass and this is closed with their numbers.

**From the roadmap** (Phase 13 — testable by construction): Watch the Kitty first-draw gate on macOS
<!-- SECTION:DESCRIPTION:END -->

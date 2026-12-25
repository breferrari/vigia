---
id: VIGIA-90
title: Drive the remaining Shell gates
status: To Do
assignee: []
created_date: '2026-12-25T08:45:11Z'
labels: []
milestone: m-2
dependencies:
  - VIGIA-4
type: task
ordinal: 4500
workflow_history:
  - at: '2026-12-25T08:45:13Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Sixteen tests in `crates/vigia/src/shell/tests.rs` still read the shell's source, because no test could build a `Shell` when they were written. `shell/tests/drive.rs` can build one and drive the real loop since VIGIA-4.

A source-text test passes when the text is there and says nothing about what the pane does. It also breaks when code moves.

Go through the sixteen. Replace each one a turn can reach with a test that drives the gesture, and watch it fail on the mutation the old one was for. Keep the ones about what a turn cannot reach (the opening in `run`, `Ctrl+L`, a resize, the watches), with the reason in one line.

Found by VIGIA-4, 2026-12-25. Not built there: its task names one of these tests, and its time box holds the harness.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 Each source-text test in shell/tests.rs is replaced by a driven one or keeps a one-line reason
- [ ] #2 Each replacement fails on the mutation the old test was for
<!-- AC:END -->

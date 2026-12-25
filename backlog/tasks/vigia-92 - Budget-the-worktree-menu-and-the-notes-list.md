---
id: VIGIA-92
title: Budget the worktree menu and the notes list
status: To Do
assignee: []
created_date: '2026-12-25T09:16:29Z'
labels:
  - internal
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/pull/1175
ordinal: 62500
workflow_history:
  - at: '2026-12-25T09:16:32Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
`crates/vigia/tests/budgets.rs` times a frame with nothing open, the keys sheet, the config menu and the history list. No budget times a frame with the worktree menu or the notes list open, so a slow one would pass every gate.

The worktree menu is the one to watch: it redraws while agents write, and its notch reads the header. No slow frame was measured. This is a gap in the gate, not a known cost.

Both need rows from the shell before they draw a full box, as the history list does in `frame_budget_on`.

Found by the review of VIGIA-3, 2026-12-25. Not built there: that task changed no cost it could measure, and a new gate needs its own fixture and headroom.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 A frame with the worktree menu open, its box full, holds I9 in a gate
- [ ] #2 A frame with the notes list open, its box full, holds I9 in a gate
- [ ] #3 Each gate fails in a debug run when its overlay draws no rows
<!-- AC:END -->

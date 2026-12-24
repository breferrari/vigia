---
id: VIGIA-64
title: Fail the suite when it writes the real config folder
status: To Do
assignee: []
created_date: '2026-12-24T17:16:15Z'
labels:
  - internal
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/879
type: task
ordinal: 64000
workflow_history:
  - at: '2026-12-24T17:16:16Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Nothing in the suite fails if a test writes the reader's own `~/.config/vigia`. Today no test does: the one write path, `Shell::save`, takes its path from `vigia::run`, only `main.rs` calls `run`, and every test that spawns the binary into a pane sets `HOME` to a temp folder. That holds by reading, not by a check. A test added later that spawns the binary without a temp `HOME` and presses a menu key would write the reader's file, and nothing would say so.

A gate could note the real config folder's modification time (or its absence) before the suite and fail if it changed after. Unscheduled.

**From the roadmap** (Phase 13 — testable by construction): Fail the suite when it writes the real config folder
<!-- SECTION:DESCRIPTION:END -->

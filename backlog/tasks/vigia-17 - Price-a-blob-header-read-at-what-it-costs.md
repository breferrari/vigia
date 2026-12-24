---
id: VIGIA-17
title: Price a blob header read at what it costs
status: To Do
assignee: []
created_date: '2026-12-24T17:14:13Z'
labels:
  - performance
milestone: m-0
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/808
type: task
ordinal: 17000
workflow_history:
  - at: '2026-12-24T17:14:15Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
A frame charges a blob header read 8 KiB of its 256 KiB rename budget, the same as opening a worktree file, so it sizes at most 32 removed files. The 8 KiB was set for what a small file read costs (SPEC §11.1, ruled 2026-10-20, session). A blob header comes from a repository already open, and for a packed object it may cost much less.

Measure what one header read costs inside a whole frame, packed and loose, on the three runners, and charge headers at that cost. If they are much cheaper, a frame sizes most removed files itself and the hand-off to the rename worker (#687) carries fewer of them.

Found by review of #806.

**From the roadmap** (Phase 11 — off the paint): Price a blob header read at what it costs
<!-- SECTION:DESCRIPTION:END -->

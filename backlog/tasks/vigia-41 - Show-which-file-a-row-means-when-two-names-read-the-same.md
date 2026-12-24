---
id: VIGIA-41
title: Show which file a row means when two names read the same
status: To Do
assignee: []
created_date: '2026-12-24T17:15:10Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/862
type: task
ordinal: 41000
workflow_history:
  - at: '2026-12-24T17:15:12Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Two files whose names differ only in bytes that are not valid UTF-8 (`a\xFF.rs` and `a\xFE.rs`, legal on Linux) both draw as `a�.rs`. Once #17 gives each its own diff, the two rows are still the same text, so a reader cannot tell which row is which file. git quotes such names with octal escapes (`"a\377.rs"`).

This is a display decision for the reader: draw the bytes escaped as git does, mark the row, or leave it. Filed from the #17 plan; nothing is built.

**From the roadmap** (Phase 12 — correct at the edges): Show which file a row means when two names read the same
<!-- SECTION:DESCRIPTION:END -->

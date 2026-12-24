---
id: VIGIA-42
title: Key notes, history and highlighting on the file's bytes
status: To Do
assignee: []
created_date: '2026-12-24T17:15:13Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/863
type: task
ordinal: 42000
workflow_history:
  - at: '2026-12-24T17:15:15Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
#17 keys the frame path's caches on a file's raw path bytes, so two files whose names differ only in bytes that are not valid UTF-8 keep separate diffs. Notes, the change history, the highlighter's per-file state and the MCP surface still key on the display string, which is the same for both files (`a�.rs`). So a note pinned to one of the two files also shows on the other, which is a wrong answer, even if rare.

## Done when

Each of those keys on the same identity the frame path uses, or this issue says why one cannot be wrong.

**From the roadmap** (Phase 12 — correct at the edges): Key notes, history and highlighting on the file's bytes
<!-- SECTION:DESCRIPTION:END -->

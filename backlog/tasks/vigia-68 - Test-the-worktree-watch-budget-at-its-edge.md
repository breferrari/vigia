---
id: VIGIA-68
title: Test the worktree watch budget at its edge
status: To Do
assignee: []
created_date: '2026-12-24T17:16:24Z'
labels: []
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/947
type: task
ordinal: 68000
workflow_history:
  - at: '2026-12-24T17:16:26Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
No test reaches the edge of the other worktrees' watch budget (SPEC §11.1). These are all untested on main:
- **Commits-only fallback:** a worktree past the budget is watched for commits alone.
- **Unwatched:** one is left unwatched when even its git dir and logs do not fit.
- **Holder count:** since #946, each folder holding a worktree takes one unit before any worktree is watched. A flip that drops the holders from the count survives the whole suite.

The budget is 64 roots on macOS and Windows and a tenth of `fs.inotify.max_user_watches` on Linux, so a test repository never comes near it. A test needs a way to set the budget, for example a test-only override of `budget()`. That is new structure and needs agreeing before it is built.

Release-note: none

**From the roadmap** (Phase 13 — testable by construction): Test the worktree watch budget at its edge
<!-- SECTION:DESCRIPTION:END -->

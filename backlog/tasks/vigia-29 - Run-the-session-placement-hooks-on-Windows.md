---
id: VIGIA-29
title: Run the session placement hooks on Windows
status: To Do
assignee: []
created_date: '2026-12-24T17:14:41Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/980
type: task
ordinal: 29000
workflow_history:
  - at: '2026-12-24T17:14:43Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
1.4.1 places a Claude Code session by its process on macOS and Linux. Windows has no supported read of another process's directory, so there it relies on two hooks running `vigia mcp register`: `CwdChanged`, and `PostToolUse` matched to `EnterWorktree|ExitWorktree` (`docs/NOTES.md`, `SPEC.md` §11.2 B21).

Those hooks were observed on macOS with Claude Code 2.1.347 and have not been run on Windows.

To do, in a scratch repository with a linked worktree on Windows:

- Enter and leave the worktree with Claude Code's own tools and check the worktree menu moves the session both ways, with no prompt between.
- Run a `cd` that Claude Code undoes and check the session stays.
- Name a worktree with the `worktree` tool and check a note pinned there is posted to the session.

Then take "It has not been tried on Windows yet" out of `docs/NOTES.md`, or fix what fails.

**From the roadmap** (Phase 12 — correct at the edges): Run the session placement hooks on Windows **Found while building #976**
<!-- SECTION:DESCRIPTION:END -->

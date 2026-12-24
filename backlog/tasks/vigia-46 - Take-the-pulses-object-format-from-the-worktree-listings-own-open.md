---
id: VIGIA-46
title: Take the pulse's object format from the worktree listing's own open
status: To Do
assignee: []
created_date: '2026-12-24T17:15:23Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/942
type: task
ordinal: 46000
workflow_history:
  - at: '2026-12-24T17:15:25Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
When the header's pulse arms its watches, `others.rs` asks `git::object_hash_at` for the repository's object format, in a call of its own. If that open fails, it answers SHA-1. For a SHA-256 repository that cannot be opened at that one call, every commits-only watch would then carry SHA-1. `IndexWatch::trailer` would read 20 bytes and `git::index_at` would fail, so `moved()` answers true on every index event, and that worktree's pulse fires on every index rewrite until the next re-arm. It never misses a write and never crashes.

**Unverified:** this is inferred from reading `IndexWatch::moved` and `git::index_at`. No test covers a SHA-256 repository here.

The fix: `git::worktrees_of` already opens the repository. It can return the object format from that same open, and `object_hash_at` and its fallback go away.

For the worktree release (#890).

**From the roadmap** (Phase 12 — correct at the edges): Take the pulse's object format from the worktree listing's own open
<!-- SECTION:DESCRIPTION:END -->

---
id: VIGIA-72
title: Return to the upstream crates when they release the forks' patches
status: To Do
assignee: []
created_date: '2026-12-24T17:16:34Z'
labels: []
milestone: m-3
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/758
type: task
ordinal: 72000
workflow_history:
  - at: '2026-12-24T17:16:36Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
vigia ships four crates.io forks so `cargo install` gets the same fixes as the release binaries:

- vigia-syntect 5.3.0: the backreference memo, 12x on fenced Markdown.
- vigia-hayro-syntax, vigia-hayro-interpret, vigia-hayro 0.8.0: decode limits on PDF streams and images.

Each one is a permanent name and a rebase per upstream release. When an upstream release carries the fix, drop that fork: depend on upstream again, remove `vendor/<crate>`, and yank the fork's versions.

Track per fork:
- syntect: no upstream report yet; it would conflict with the open 6.0 parser series.
- hayro: configurable limits are proposed in LaurenzV/hayro#1301, which is open.

Opening any upstream issue or PR waits for the maintainer's go.

**From the roadmap** (Phase 14 — the instruments): Return to the upstream crates when they release the forks' patches
<!-- SECTION:DESCRIPTION:END -->

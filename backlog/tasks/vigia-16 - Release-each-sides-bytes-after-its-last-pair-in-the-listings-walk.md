---
id: VIGIA-16
title: Release each side's bytes after its last pair in the listing's walk
status: To Do
assignee: []
created_date: '2026-12-24T17:14:10Z'
labels: []
milestone: m-0
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/792
type: task
ordinal: 16000
workflow_history:
  - at: '2026-12-24T17:14:12Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The agent's notes listing walks with no frame budget, so it reads each candidate side of a rename whole and holds the bytes and their chunk hashes until the walk ends (`crates/vigia-core/src/worktree.rs`, the `read` and `cut` caches in `paired`). Memory then grows with the sum of every candidate side, not with the largest pair. The cost is the same as `gix`'s own score in that walk before #750, and SPEC §11.1 states it.

## Evidence

- Reported by review on #750: 200 removed and 200 added files of 50 MB each, every pair within git's size ratio, hold about 20 GB for one `notes` call.
- One `notes` call on a 400 KiB edited move takes 4.2 ms, and on 5,000 deletions beside one addition 421 ms (release build, Apple M1 Max, measured once). Neither fixture holds much.

## Ask

Release a side's bytes once the walk has scored its last pair. A per-side count of the pairs still to score in `score_all` would do it in about fifteen lines. That bounds memory by the sides whose pairs are still pending in git's candidate order, which is not the largest pair. Bounding it by the largest pair would need scoring grouped by side, which changes the order git's four-candidate rule sees, so it is out of scope unless measured to matter.

## Done when

- A side's bytes and chunks are dropped after its last pair in the listing's walk, and the pane's walks are unchanged.
- A test counts the sides held at once on a fixture where each side is in one pair, and fails if they are all held together.

**From the roadmap** (Phase 11 — off the paint): Release each side's bytes after its last pair in the listing's walk
<!-- SECTION:DESCRIPTION:END -->

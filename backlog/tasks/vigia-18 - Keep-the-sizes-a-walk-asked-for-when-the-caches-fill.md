---
id: VIGIA-18
title: Keep the sizes a walk asked for when the caches fill
status: To Do
assignee: []
created_date: '2026-12-24T17:14:15Z'
labels:
  - performance
milestone: m-0
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/809
type: task
ordinal: 18000
workflow_history:
  - at: '2026-12-24T17:14:17Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The blob size cache and the LFS pointer cache hold 4,096 entries each and are cleared whole when full. Since #806, sizes the rename worker reads for a walk land in them, and when they will not fit the cache is cleared first. In a pane open for days the caches fill with sizes of files long gone, so an event's answer can clear sizes the same walk relied on. The next walk then reads 32 of them and hands the rest on again: one more walk and one more round trip than the "at most 3 walks" #806 gives a fresh pane.

Evict what no walk has asked for since the last clear, the way the pair record keeps only the scores the last frame asked about, instead of clearing whole.

Found by review of #806.

**From the roadmap** (Phase 11 — off the paint): Keep the sizes a walk asked for when the caches fill
<!-- SECTION:DESCRIPTION:END -->

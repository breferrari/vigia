---
id: VIGIA-9
title: Avoid a stat per new file on every tick
status: In Progress
assignee:
  - '@breferrari'
created_date: '2026-12-24T17:13:53Z'
updated_date: '2026-12-25T08:40:05Z'
field_updated_at:
  status: '2026-12-25T08:40:05.115Z'
  assignee: '2026-12-25T08:40:05.115Z'
  content: '2026-12-25T08:40:05.115Z'
labels: []
milestone: m-0
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/1094
type: task
ordinal: 9000
workflow_history:
  - at: '2026-12-24T17:13:55Z'
    status: To Do
  - at: '2026-12-25T08:40:05Z'
    from: To Do
    status: In Progress
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
A tick asks the disk about every new file, one `stat` each, to know whether its row count still holds. #19 removed that for edited files, by using the `stat` the status walk already takes. The walk does not `stat` a new file: it only lists its name and type.

Measured on main at a91aa76f before #19, release, nothing changed since the last tick, M1 Max: 2,000 new files cost 8.5ms a tick, 4.5 of it these `stat` calls. 10,000 cost 38.4ms, 22.2 of it. On a Windows runner on 2026-12-23, 2,000 new files cost 42.9ms, 33.7 of it, against a 16ms frame.

The one way found so far is to `stat` only the files the watcher named. A lost event would then leave an old count in the pane, so it needs an answer to that first. On Windows the folder listing already holds the length and the time of every file, but `gix` does not hand them on.

Done when a tick over 2,000 unchanged new files fits the 16ms frame on Windows, or it is shown that it cannot.

**From the roadmap** (Phase 11 — off the paint): Avoid a stat per new file on every tick **Found by [#19](https://github.com/breferrari/vigia/issues/19)**
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 An idle tick over new files takes a stat of 16 of them and no more on Windows
- [ ] #2 A write to a new file whose event was lost is counted on the next tick
- [ ] #3 The Windows runner prints a p99 of at most 16ms for a tick over 2,000 unchanged new files
- [ ] #4 Spec section 6 states the rule for new files and what gets weaker
- [ ] #5 The macOS and Linux cost at 10,000 new files has a task
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
On Windows, read each folder that holds new files once after the status walk, and take every file's length and modification time from the listing. Put them in FileChange::walked, the field an edited file already fills. The rules of #19 then apply unchanged: the listing only confirms a count, a file the watcher named gets its own stat, 16 files are looked at in turn, and a hard linked file is always asked.

A lost event leaves no old count, because the listing is read again on every tick.

Reading a folder stops after ENTRIES_EACH entries per wanted file. An unreadable folder leaves its files with a stat each. core.fsCache = false turns the listing off, as gix does for edited files.

Done means the Windows criterion: a tick over 2,000 unchanged new files within 16ms. macOS and Linux keep a stat per new file, tracked in a task of its own.
<!-- SECTION:PLAN:END -->

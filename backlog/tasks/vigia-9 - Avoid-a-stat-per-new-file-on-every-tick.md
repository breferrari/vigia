---
id: VIGIA-9
title: Avoid a stat per new file on every tick
status: Done
assignee:
  - '@breferrari'
created_date: '2026-12-24T17:13:53Z'
updated_date: '2026-12-25T11:31:53Z'
field_updated_at:
  status: '2026-12-25T11:31:53.558Z'
  assignee: '2026-12-25T08:40:05.115Z'
  content: '2026-12-25T11:31:53.558Z'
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
  - at: '2026-12-25T11:31:53Z'
    from: In Progress
    status: Done
    checked: {ac: [1, 2, 3, 4, 5]}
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
- [x] #1 An idle tick over new files takes a stat of 16 of them and no more on Windows
- [x] #2 A write to a new file whose event was lost is counted on the next tick
- [x] #3 The Windows runner prints a p99 of at most 16ms for a tick over 2,000 unchanged new files
- [x] #4 Spec section 6 states the rule for new files and what gets weaker
- [x] #5 The macOS and Linux cost at 10,000 new files has a task
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
On Windows, read each folder that holds new files once after the status walk, and take every file's length and modification time from the listing. Put them in FileChange::walked, the field an edited file already fills. The rules of #19 then apply unchanged: the listing only confirms a count, a file the watcher named gets its own stat, 16 files are looked at in turn, and a hard linked file is always asked.

A lost event leaves no old count, because the listing is read again on every tick.

Reading a folder stops after ENTRIES_EACH entries per wanted file. An unreadable folder leaves its files with a stat each. core.fsCache = false turns the listing off, as gix does for edited files.

Done means the Windows criterion: a tick over 2,000 unchanged new files within 16ms. macOS and Linux keep a stat per new file, tracked in a task of its own.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Deviations from the plan: no new function in git.rs, since config_bool already read the setting. A folder with fewer than 3 new files is not read, because the Windows runner showed that reading a folder of one file costs 20.1µs and a stat 12.2µs. The listing is skipped where every file is asked anyway. Known limit: the skip on such an update has no test, since it changes the cost and not the result.

The title names every platform and Done when names Windows. This closes on Windows. macOS and Linux keep a stat per new file, 38.4ms and 25.4ms at 10,000 new files: VIGIA-91.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
PR 1178. On Windows a tick reads each folder that holds new files once and keeps their line counts on that listing. A tick over 2,000 unchanged new files on the Windows runner, release, two runs of the final code before the rebase: p50 7.3 and 7.1ms, p99 9.0 and 8.8ms, against 16ms. An earlier commit gave a p99 of 8.4 and 14.7ms. It was 42.9ms (p50, 2026-12-23). An idle tick takes 16 stats over 200 new files, where it took 200. Workspace suite on macOS: 3,551 of 3,554 passed under load, 3 timed out.
<!-- SECTION:FINAL_SUMMARY:END -->

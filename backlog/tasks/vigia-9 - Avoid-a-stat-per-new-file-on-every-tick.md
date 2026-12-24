---
id: VIGIA-9
title: Avoid a stat per new file on every tick
status: To Do
assignee: []
created_date: '2026-12-24T17:13:53Z'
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
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
A tick asks the disk about every new file, one `stat` each, to know whether its row count still holds. #19 removed that for edited files, by using the `stat` the status walk already takes. The walk does not `stat` a new file: it only lists its name and type.

Measured on main at a91aa76f before #19, release, nothing changed since the last tick, M1 Max: 2,000 new files cost 8.5ms a tick, 4.5 of it these `stat` calls. 10,000 cost 38.4ms, 22.2 of it. On a Windows runner on 2026-12-23, 2,000 new files cost 42.9ms, 33.7 of it, against a 16ms frame.

The one way found so far is to `stat` only the files the watcher named. A lost event would then leave an old count in the pane, so it needs an answer to that first. On Windows the folder listing already holds the length and the time of every file, but `gix` does not hand them on.

Done when a tick over 2,000 unchanged new files fits the 16ms frame on Windows, or it is shown that it cannot.

**From the roadmap** (Phase 11 — off the paint): Avoid a stat per new file on every tick **Found by [#19](https://github.com/breferrari/vigia/issues/19)**
<!-- SECTION:DESCRIPTION:END -->

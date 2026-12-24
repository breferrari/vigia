---
id: VIGIA-19
title: Search for unreadable folders off the frame thread
status: To Do
assignee: []
created_date: '2026-12-24T17:14:18Z'
labels: []
milestone: m-0
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/896
type: task
ordinal: 19000
workflow_history:
  - at: '2026-12-24T17:14:20Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
When the walk counts a folder it could not list, the pane searches for it from the root. The search runs on the frame thread. It is bounded at 100,000 folders, which costs about one walk: about 3 s on a tree of 110,000 folders on an Apple M1 Max. On an ordinary repository it takes a few milliseconds.

A folder deleted while a walk runs is counted too. Each time that happens the search runs and finds nothing, so it reads up to the bound. A build that keeps creating and deleting folders on a very large tree could therefore stall the pane for a walk's length more than once.

Run the search on a worker and bring its result into the next frame, the way other slow work reaches the pane.

Raise the priority on a field report of the pane stalling on a large tree while a build runs.

**From the roadmap** (Phase 11 — off the paint): Search for unreadable folders off the frame thread
<!-- SECTION:DESCRIPTION:END -->

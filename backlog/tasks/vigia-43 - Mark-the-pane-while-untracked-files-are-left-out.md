---
id: VIGIA-43
title: Mark the pane while untracked files are left out
status: To Do
assignee: []
created_date: '2026-12-24T17:15:15Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/868
type: task
ordinal: 43000
workflow_history:
  - at: '2026-12-24T17:15:17Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
When the status walk cannot list untracked files (#861, #867), the pane lists the tracked changes and says `untracked files not listed:` and the reason once. The alert fades after a few seconds, as every alert does, while untracked files stay out until the cause goes. A reader who looked away sees a pane that seems complete.

Whether something should stay on screen for as long as untracked files are left out (a mark in the header, a footer word, or nothing) is a display decision for the reader. Nothing is built.

**From the roadmap** (Phase 12 — correct at the edges): Mark the pane while untracked files are left out
<!-- SECTION:DESCRIPTION:END -->

---
id: VIGIA-96
title: Find why unpaired_text_budget fails on the Windows nightly
status: To Do
assignee: []
created_date: '2026-12-25T09:41:02Z'
labels:
  - performance
milestone: m-3
dependencies: []
ordinal: 80000
workflow_history:
  - at: '2026-12-25T09:41:04Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Found 2026-12-25: `unpaired_text_budget` in `vigia-core`'s budgets fails on the Windows runner in the nightly workflow, on `main` on 2026-12-24 and 2026-12-25 and on task branches dispatched the same day. No task named it. A nightly that is already red hides a new breach on the same job.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 The cause is named with the runner's numbers
- [ ] #2 The Windows nightly budgets job is green on main, or the gate states why its limit moved
<!-- AC:END -->

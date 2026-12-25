---
id: VIGIA-97
title: Find why server_thread_aborts cannot start its child on macOS
status: To Do
assignee: []
created_date: '2026-12-25T09:41:07Z'
labels: []
milestone: m-2
dependencies: []
ordinal: 81000
workflow_history:
  - at: '2026-12-25T09:41:09Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Found 2026-12-25: `server_thread_aborts` failed once on the macOS job of #1177 with "Bad file descriptor" while it started the child process. That pull request changed one task file. The rerun passed. One failure is not a rate: measure it with the flake-rate workflow before a fix.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 The failure rate on macOS is measured
- [ ] #2 The cause is fixed, or the test states the limit it has
<!-- AC:END -->

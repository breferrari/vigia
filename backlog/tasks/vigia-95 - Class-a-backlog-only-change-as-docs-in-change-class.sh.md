---
id: VIGIA-95
title: Class a backlog-only change as docs in change-class.sh
status: To Do
assignee: []
created_date: '2026-12-25T09:40:57Z'
labels:
  - process
milestone: m-3
dependencies: []
ordinal: 79000
workflow_history:
  - at: '2026-12-25T09:41:00Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Found 2026-12-25 while VIGIA-1 was closed in #1177: `.github/scripts/change-class.sh` has no `backlog/` entry, so a pull request that only changes task files prints `full` and runs the whole platform matrix. The script's rule is that an unnamed path is code, and `backlog/` arrived after the list was written. The documents suites already read `backlog/`. Decide whether a test outside those suites reads it before the entry goes in.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 A diff under backlog/ alone prints docs
- [ ] #2 The documents job still runs every suite that reads backlog/
<!-- AC:END -->

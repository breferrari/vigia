---
id: VIGIA-98
title: Point task texts at shell/ where they name lib.rs
status: To Do
assignee: []
created_date: '2026-12-25T09:41:11Z'
labels:
  - process
milestone: m-2
dependencies: []
ordinal: 82000
workflow_history:
  - at: '2026-12-25T09:41:13Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Found 2026-12-25 after VIGIA-1 moved the event loop: open tasks still place `Shell` and its methods in `crates/vigia/src/lib.rs`, VIGIA-67 for one. The code is in `shell.rs` and `shell/*.rs`. A session that takes such a task reads a wrong path first.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 No open task names lib.rs for code that lives under shell/
<!-- AC:END -->

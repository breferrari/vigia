---
id: VIGIA-83
title: Split app.rs into modules
status: To Do
assignee: []
created_date: '2026-12-25T06:51:33Z'
updated_date: '2026-12-25T07:03:04Z'
field_updated_at:
  content: '2026-12-25T07:03:04.768Z'
labels:
  - process
milestone: m-2
dependencies: []
ordinal: 69400
workflow_history:
  - at: '2026-12-25T06:51:35Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Measured 2026-12-25 at 9fea5a8e: `crates/vigia/src/app.rs` is 3,051 lines, 2,889 of them before its tests. VIGIA-1 asks that no file in `crates/*/src` is over about 2,000 lines, and its three files are split. This one grew past the line after that task was measured. One task per file, one file per pass. Ruled 2026-12-25, session. User-facing: none.

VIGIA-3 changes the overlay fields of `App`. Take that first if it is still open, or the two conflict. `register.rs` holds a comment ceiling for this file.

## Constraints

The rules of VIGIA-1: pure moves, one module per commit, no change to behaviour, names or signatures, no new abstraction. The parent file stays beside a folder of the same name. Tests that read the file as text, the `SOURCES` list in `terminal.rs` and the row in `register.rs` are changed before the code moves.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 No file of the split is over about 2,000 lines
- [ ] #2 Moved items have the narrowest visibility that compiles
- [ ] #3 The lines removed equal the lines added, apart from listed differences
- [ ] #4 The suite and the budgets pass, and no snapshot changes
<!-- AC:END -->

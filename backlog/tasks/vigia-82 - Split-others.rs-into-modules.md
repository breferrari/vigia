---
id: VIGIA-82
title: Split others.rs into modules
status: To Do
assignee: []
created_date: '2026-12-25T06:51:27Z'
updated_date: '2026-12-25T07:03:01Z'
field_updated_at:
  content: '2026-12-25T07:03:01.597Z'
labels:
  - process
milestone: m-2
dependencies: []
ordinal: 69300
workflow_history:
  - at: '2026-12-25T06:51:29Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Measured 2026-12-25 at 9fea5a8e: `crates/vigia-core/src/others.rs` is 3,285 lines, 2,657 of them before its tests. VIGIA-1 asks that no file in `crates/*/src` is over about 2,000 lines, and its three files are split. This one grew past the line after that task was measured. One task per file, one file per pass. Ruled 2026-12-25, session. User-facing: none.

It holds the watch over the repository's other worktrees.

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

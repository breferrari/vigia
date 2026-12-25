---
id: VIGIA-80
title: Split worktree.rs into modules
status: To Do
assignee: []
created_date: '2026-12-25T06:51:17Z'
updated_date: '2026-12-25T07:02:53Z'
field_updated_at:
  content: '2026-12-25T07:02:53.987Z'
labels:
  - process
milestone: m-2
dependencies: []
ordinal: 69100
workflow_history:
  - at: '2026-12-25T06:51:18Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Measured 2026-12-25 at 9fea5a8e: `crates/vigia-core/src/worktree.rs` is 4,758 lines, 4,086 of them before its tests. VIGIA-1 asks that no file in `crates/*/src` is over about 2,000 lines, and its three files are split. This one grew past the line after that task was measured. One task per file, one file per pass. Ruled 2026-12-25, session. User-facing: none.

Its test module reads its own source with `include_str!`, so that scan has to follow the code.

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

---
id: VIGIA-85
title: Split mcp.rs into modules
status: To Do
assignee: []
created_date: '2026-12-25T06:51:44Z'
updated_date: '2026-12-25T07:03:11Z'
field_updated_at:
  content: '2026-12-25T07:03:11.291Z'
labels:
  - process
milestone: m-2
dependencies: []
ordinal: 69600
workflow_history:
  - at: '2026-12-25T06:51:46Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Measured 2026-12-25 at 9fea5a8e: `crates/vigia/src/mcp.rs` is 2,890 lines, 2,806 of them before its tests. VIGIA-1 asks that no file in `crates/*/src` is over about 2,000 lines, and its three files are split. This one grew past the line after that task was measured. One task per file, one file per pass. Ruled 2026-12-25, session. User-facing: none.

`no_stray_writes` in `terminal.rs` lets `mcp.rs` write to standard output by name. Its modules need the same rule, each named, and no wider one.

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

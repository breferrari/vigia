---
id: VIGIA-55
title: Derive sheet.rs's geometry from the table's own length
status: To Do
assignee: []
created_date: '2026-12-24T17:15:52Z'
labels:
  - process
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/393
type: task
ordinal: 55000
workflow_history:
  - at: '2026-12-24T17:15:54Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
`crates/vigia/tests/sheet.rs` restates the gestures sheet's geometry as about two dozen literals, each of which moves by one row whenever a gesture joins or leaves the table, and a missed one stays green. The renderer protects its own tables at compile time; the test file does not derive from them. Found by the audit on [#386](https://github.com/breferrari/vigia/issues/386), 2026-09-03; checked against main on 2026-10-19.

## What happens

- `crates/vigia/src/render.rs` holds the tables (`KEYBOARD: [Gesture; 19]` at `:2483`, `MOUSE: [Gesture; 12]` at `:2612`, `DROP_ORDER` at `:2598`, `SECTIONS` at `:2714`) and a `const` block asserts that `DROP_ORDER` is a permutation of `KEYBOARD`'s indices (`:2766-2774`) and that `SECTIONS` reaches the end of `KEYBOARD` with the mouse group named once (`:2741-2765`). A bad hand-edit is a build error with a sentence attached.
- `sheet.rs` restates the same geometry by hand: `WHOLE_TABLE = 37` (`:27`), `KEYBOARD_ROWS = 19` (`:30`), `GESTURES: [&str; 31]` (`:1415`) and its slice bounds, the page ladder's `(height, first page, pages)` table, the roomy and two-column rung sizes (`ROOMY_PANE` at `:284`), the centring list, the arrival heights, and the page-counter strings. The counter's total already reads `GESTURES.len()` (`:1406-1411`); its ranges do not.
- #386 removed one keyboard row and moved all of them by hand. Two were missed and stayed green: `the_two_column_rung_arrives_at_the_width_the_ruling_states` (`:2316`) and `the_two_column_rung_places_its_cells_where_the_plan_says` (`:2424`) each pinned a pane a row taller than the table then cost, with a comment explaining the extra row by naming the gesture that had just been deleted. They passed because a pane taller than the rung needs still draws it.

## Why it matters

A fixture that is no longer minimal asserts less than its name claims, and nothing can see that. The next session that adds or removes a gesture repeats #386's hand sweep and its misses.

Constraint: the suite restates the renderer on purpose, so only derivations from the test file's own tables (and the public counts it can reach) are safe; deriving an expected value from the code under test would make the test agree with any bug.

## Done when

- The row count is derived from the table's own length, the counter's ranges from `GESTURES.len()`, and the ladder's flat step from where the mouse heading falls.
- A literal that cannot be derived fails with a named reason rather than an opaque `left != right`.
- Removing one gesture from `KEYBOARD` and from `GESTURES` needs no other edit in `sheet.rs` for the derived values, and the two two-column-rung tests pin the minimal pane again.

## Background

- Related: [#312](https://github.com/breferrari/vigia/issues/312) is about the renderer's own tables being audited rather than derived from the keymap; this issue is about the test file restating those tables.
- `ROADMAP.md` carries a task row and a deferral-shelf row ("Test-only. The suite restates the renderer on purpose, so only derivations from its own tables are safe."); the Shelf milestone was retired on 2026-10-19 and this issue is now in Phase 13.

**From the roadmap** (Phase 13 — testable by construction): Derive sheet.rs's geometry from the table's own length / `sheet.rs` restates two dozen constants the table's own length implies. **Moved to Phase 13, 2026-10-19**
<!-- SECTION:DESCRIPTION:END -->

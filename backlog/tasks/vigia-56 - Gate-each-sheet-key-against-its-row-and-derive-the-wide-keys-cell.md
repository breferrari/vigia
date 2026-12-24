---
id: VIGIA-56
title: Gate each sheet key against its row and derive the wide keys cell
status: To Do
assignee: []
created_date: '2026-12-24T17:15:55Z'
labels:
  - process
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/312
type: task
ordinal: 56000
workflow_history:
  - at: '2026-12-24T17:15:56Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The gestures sheet's `KEYBOARD` and `MOUSE` tables are hand-written in `crates/vigia/src/render.rs` (`:2483`, `:2612`), so the sheet can drift from the keymap the next time `key_action` (`crates/vigia/src/input.rs:985`) changes without `render.rs`, and only a test run catches it. The tests audit the tables; nothing generates them. Found by [#288](https://github.com/breferrari/vigia/issues/288)'s `/simplify` round, 2026-08-25; checked against main on 2026-10-19.

## What happens

- #288 replaced the gate. The keyboard half is derived by sweeping `action_for` (`input.rs:972`) over `ALL_ACTIONS` (`crates/vigia/tests/sheet.rs:984`), so a key added to the map is covered with no test edit, and the mouse half is compiler-forced through exhaustive matches in `reach_of` (`sheet.rs:1045`). Another gate compares the sheet against `README.md`'s two tables (`sheet.rs:891`), which is the drift path #288 was filed for.
- What #288 did not prove is that a key sits on the row whose verb describes it. The sweep proves every bound key is named somewhere on the sheet, so a key listed under the wrong verb passes today.
- Each `Gesture` carries `keys: [&str; 2]` and `verb: [&str; 2]`, a wide and a tight spelling (`render.rs:474-479`). `Action` carries no strings, so the verb is irreducibly authored prose. The keys cell is half derivable: the tight spelling is an editorial decision about which aliases to drop, not a projection of the bound set. On main today:

| wide | tight |
|---|---|
| `q  Ctrl+C  Ctrl+D` | `q` |
| `g  Home  /  G  End` | `g  /  G` |
| `n  →  /  p  ←` | `n  /  p` |
| `J  K  Shift+↑  Shift+↓` | `J  K` |
| `Space  PgDn  PgUp` | `Space  PgDn` |
| `b  /  B  /  O` | `b  B  O` |

## Why it matters

A session that rebinds a key or adds an alias edits two files, and the sheet a reader opens with `?` is right only because a test run reminded someone.

## Ask

Not a full derivation. Two smaller things, either of which deletes a drift class rather than gating it:

- A per-row correspondence gate: extend `reach_of` to name the row each `Action` belongs on, so a key listed under the wrong verb fails. This is the cheaper half.
- Derive the wide spelling only, with the tight one still authored and a gate asserting the tight cell is a subset of the wide. That keeps the editorial decision where it belongs and makes the alias set mechanical.

Constraint: [#296](https://github.com/breferrari/vigia/issues/296)'s ruling that the arrows are named at the wide spelling and not the tight one stands. The tight keyboard field is eleven columns and an arrowed cell is thirteen, and spending two columns of pane on an alias was the wrong trade. The rung ladder's measured widths ride on these cells.

## Done when

- A test fails when a key bound to one `Action` appears in a row whose verb belongs to another.
- Either the wide keys cell is generated from the keymap and a test asserts each tight cell's keys are a subset of its wide cell's, or this issue records why the per-row gate alone is enough.

## Background

- The audit's claim at filing was that eleven of thirteen `KEYBOARD` rows mapped one to one onto a single `Action` discriminant, with only `Top` and `Bottom` merged into one authored row. `KEYBOARD` has since grown to 19 rows, and at least one more row now merges several actions: `b  /  B  /  O` covers `ToggleStanding`, `TogglePositions` and `ToggleReading`. The per-row count was not re-taken.
- At filing, the quit row's wide/tight pair was `q  Esc  Ctrl+C  Ctrl+D` / `q  Esc`; `Esc` is now named on the `Enter  Esc`, `m  Esc` and `?  Esc` rows instead.
- Why it was shelved: instrument-adjacent work on a table the product draws, and #288 was not blocked by it. That row shipped the two missing gestures and a gate that catches the reported drift path in both directions. This is the difference between auditing a hand-written table and not having one, and it is a refactor across `render.rs`'s tables with the rung ladder's measured widths riding on it, which is its own pass.
- Related: [#393](https://github.com/breferrari/vigia/issues/393), the test file restating the same tables' geometry.
- `ROADMAP.md` carries a task row and a deferral-shelf row; the Shelf milestone was retired on 2026-10-19 and this issue is now in Phase 13.

**From the roadmap** (Phase 13 — testable by construction): Gate each sheet key against its row and derive the wide keys cell / The sheet's tables are audited, not derived, so the keymap can still drift into them. **Moved to Phase 13, 2026-10-19**
<!-- SECTION:DESCRIPTION:END -->

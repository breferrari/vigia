---
id: VIGIA-62
title: Run the frame gates' other checks in the PR suite
status: To Do
assignee: []
created_date: '2026-12-24T17:16:10Z'
labels:
  - internal
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/855
type: task
ordinal: 62000
workflow_history:
  - at: '2026-12-24T17:16:12Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The frame gates in both `budgets.rs` files return before their timing in a debug build (`absolute_gates_apply`), and the checks that prove a gate measured what it names sit after that return. So those checks run only in the release nightly, and a change that makes one stale is caught at night instead of on its pull request. #854 moved the overlay check, which is how #829's menu rename turned the nightly red for hours with a green pull request.

## The checks that still run only at night

Found by the review on #854, after the gate in each case:

- `crates/vigia/tests/budgets.rs`:
  - `frame_budget_on`: `drew_a_full_screen` and the per-frame line bound.
  - The overview row counts.
  - The pinned note counts.
  - The box row and mark counts.
  - The coloured quoted-code row count.
  - The arrival's coloured and parsed counts.
- `crates/vigia-core/tests/budgets.rs`: the non-vacuity check in `a_real_frame_holds_the_frame_budget`.

## Done when

Each check above that tests the fixture or the layout, not the clock, runs on one untimed frame before the debug return, as #854 does for the overlay, or the issue says why one cannot.

**From the roadmap** (Phase 13 — testable by construction): Run the frame gates' other checks in the PR suite
<!-- SECTION:DESCRIPTION:END -->

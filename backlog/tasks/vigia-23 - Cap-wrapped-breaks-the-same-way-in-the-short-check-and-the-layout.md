---
id: VIGIA-23
title: Cap wrapped breaks the same way in the short check and the layout
status: To Do
assignee: []
created_date: '2026-12-24T17:14:27Z'
labels:
  - bug
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/661
type: bug
ordinal: 23000
workflow_history:
  - at: '2026-12-24T17:14:29Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The collect's short check and the layout cap a wrapped line's breaks at different limits: `View::display_rows` passes `height` to `breaks_of`, and `View::wrap_rows` passes `height + 1`. So for a single line taller than the pane, the two disagree by one display row. Found by review on [#657](https://github.com/breferrari/vigia/pull/657), 2026-10-19; checked against main the same day.

## What happens

- `crates/vigia/src/view.rs:2414` (`display_rows`): `1 + crate::render::breaks_of(text, content, height).len()`.
- `crates/vigia/src/view.rs:2457` (`wrap_rows`): `crate::render::breaks_of(text, content, height.saturating_add(1))`.
- `breaks_of` (`crates/vigia/src/render.rs:6042`) stops after `limit` cuts, so a line taller than the pane counts as `height + 1` display rows in the short check and lays out as up to `height + 2`.
- The short check is `view.display_rows(width, wrap, height, &walked, rows) < height` (`view.rs:2103`). When it is true, the collect restarts the walk to the last screenful for that frame.
- A third caller, `landing_of` (`view.rs:1582`), also caps at `height`.

The review read this as a full screen that the short check can call short. By reading the code (not run), that consequence looks unreachable for one tall line: capped at `height`, the line already counts `height + 1` rows, which is never `< height`. The mismatch is real; whether it can change the short check's answer is not shown.

## Why it matters

Two functions that answer "how many rows does this line take" give different answers for the same line. If the review's reading is right, a frame restarts its walk once for nothing; if the reading above is right, nothing visible changes and the risk is only that the next edit to either cap trusts the other.

## Done when

- `display_rows`, `wrap_rows` and `landing_of` take their break limit from one place, so the three cannot disagree.
- A test lays out a single wrapped line taller than the pane and asserts that `display_rows` equals the number of rows `wrap_rows` produced before its clamp, or the issue is closed with a test showing the short check cannot fire for that case.

## Background

- Deferred 2026-10-19 by the review on #657: one-frame restart, no visible defect.
- #657 ("fix: scroll through pictures and notes one row at a time") was open on 2026-10-19.
- No `ROADMAP.md` row names this issue yet; it is on the Phase 12 milestone.

**From the roadmap** (Phase 12 — correct at the edges): Cap wrapped breaks the same way in the short check and the layout / Short check caps wrapped breaks lower. **Moved to Phase 12, 2026-10-19**
<!-- SECTION:DESCRIPTION:END -->

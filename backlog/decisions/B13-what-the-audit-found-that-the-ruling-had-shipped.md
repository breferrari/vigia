---
id: decision-18
title: B13 — what the audit found that the ruling had shipped
date: '2026-12-24T20:33:13Z'
status: accepted
---
Both defects belong to B13. The change that made the sheet page introduced both, and the suite that shipped it could see neither.

**The close control advanced the sheet.** A click on `✕` returned `Action::ToggleSheet`, the action `?` sends. Once `?` meant *advance*, the control advanced too. On a six-page pane, leaving took six clicks, and a pointer has no `?` to fall back on. `SPEC.md` §11.1 and `Action::ToggleSheet`'s own docblock both said the opposite. That was the fourth false claim in this element's documentation in one pass.

The gate meant to catch it could not fail. `the_close_control_dismisses_and_the_sheet_swallows_the_rest` asserts that `action_for` on the control's cell returns the dismissing action, on an eighty by twenty-four pane. That pane is **one page**, so there is nothing to advance to and the two actions look the same. The test also asserts the action's **identity** and never applies it, so the effect on state is not checked. An identity is not an outcome.

**The last page's box moved.** `paged_fit` sized the frame from `take`, which is a remainder on the last page, and `sheet_plan` centres the box on its height. So the last page shrank by the remainder and slid down by half of it. The close control moved with it, and the row it left fell through to a scrollbar the reader could not see. The box is now `capacity + SHEET_FRAME` on every page, with the tail blank inside the frame.

`the_box_does_not_resize_between_pages` recorded `(left, width)`, the two edges that did not move. It now records all four. A second gate covers the tail's frame. `the_sheet_is_a_closed_box_at_every_rung` sweeps 3,400 panes but reads only **page one** on each, because its scaffold toggles once and paints, so it cannot reach the blank tail.

**Twenty mutations, twenty killed.** Four are the defects above and the gates for their fixes. The rest cover the ladder, the clamp, the counter, the drop order and the drain. Two survived their first run, and both were instrument failures, not gaps. One ran against a test binary that did not contain the test. The other patched a file that an earlier `git checkout` had already reverted. A mutation that never applied and a mutation the suite failed to kill report the same result, and they need opposite responses.

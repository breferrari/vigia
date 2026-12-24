---
id: decision-17
title: >-
  B13 — the sheet's height axis dropped gestures in silence, and the width axis
  still can
date: '2026-12-24T20:33:11Z'
status: accepted
---
The ruling is `SPEC.md` §11.2 B13, and the shell's behaviour is in §11.1. This entry holds the measurement the ruling rests on.

**Before, on `main` at 0.25.0.** Every width from 20 to 140 was swept against every height from 3 to 40. The sweep counted the gestures painted inside the sheet's own rect, not anywhere on the pane:

| pane width | most gestures reachable, at any height |
|---|---|
| 24 to 25 | 3 of 16 |
| 26 to 31 | 4 to 5 of 16 |
| 32 to 34 | 9 of 16 |
| 35 to 44 | 11 of 16 |
| 45 and up | 16 of 16 |

This table shows two things that [#286](https://github.com/breferrari/vigia/issues/286)'s own table did not. First, the height floor drew **4** of 16, not 3. `SHEET_KEEP` is a keep-count, and the floor rung had room for one more. Second, the loss came as much from **width** as from height. At 40 columns, the width I6 is named for, the ceiling was 11 at every height, and the five missing gestures were the whole mouse group. No height reached them. The tight one-column sheet with the mouse group was 43 columns wide, and a 40-column pane has 40.

**One string made it 43.** `MOUSE`'s longest tight verbs were `scroll what you point at` (24) and `one row, repeats held` (21). The keyboard group's longest was 18, and the longest key was `click a track` (13). So the wheel alone set the table's verb field. With those two verbs at 17 and 19, the field is 19 and the sheet is `13 + 2 + 19 + 4 = 38`, which fits 40 columns with two to spare.

**After.** Every pane of 38 columns and up reaches all sixteen, at every height that draws a sheet. 35 to 37 reach eleven, 32 to 34 reach eight, and 30 to 31 reach four. Below 30 nothing is drawn. The narrowest sheet went from 24 columns to 30, because every rung charges the page counter's widest spelling, so the ordinals never run into the close control.

**That is the second reason recorded for this charge, and the first was false.** The first reason was that the charge keeps a centred box the same size between pages. A mutation that removed the charge left `the_box_does_not_resize_between_pages` green and turned two width gates red, the opposite of what the claim predicted. `sheet_fields` measures over the whole row set, and every page of a pane shares that set, so the width never depended on the page.

**The two-column rung moved with the new verbs, and the plan did not predict it.** `sheet_beside` measures the same mouse cells, so the tight rung went from 76 to 71 columns and its arrival from 78 to 73. The change is additive: panes from 73 to 77 columns drew eleven gestures before, and draw all sixteen on one page after. (**B13's counts in this section are B13's own and are not current.** `r` and then `s` were added later and moved every one of them. The current counts are in `SPEC.md` §11.1.) This is recorded as a deviation and not folded in, because this ledger exists to catch an unpredicted number.

**A gate found what the counter cost.** The first `sheet_counter_floor` asked the formatter for `(16, 16)` and got the *short* spelling, ten columns instead of thirteen, because the range form never draws that pair. Every rung was then three columns narrower than the counter it had to fit, and the sheet drew at 27 where the ruling says 30. The fix takes the maximum over the pairs the planner can actually return, once per process. Deriving the width by arithmetic was rejected, because it repeats the same defect one layer over: two expressions that agree about a sum only by hand.

---
id: decision-19
title: B14 — the rail arrived on its own, and one number is the whole argument
date: '2026-12-24T20:33:16Z'
status: accepted
---
The ruling is `SPEC.md` §11.2 B14, and the shell's behaviour is in §11.1. This entry holds the trade. The reversal is narrow, and the part that was *not* reversed is the part most likely to be argued again.

**What was reversed.** Not the width. [#252](https://github.com/breferrari/vigia/issues/252) derived 134; it did not choose it, and the derivation stands. Both regions read one glance ladder, so splitting a pane costs each half the width the whole had. A split costs no rung only where both halves, and the undivided pane one column narrower, sit on the same plateau. The other plateau needs a 328-column pane, so 134 is the only answer. What was reversed is that **crossing 134 was automatic**.

**One number decides it, and §11.1 already stated it.** At 133 the diff plans against 129 columns. At 134 it plans against 60. Widening a terminal past a threshold nobody chose more than halved the region this tool exists to show. §11.1 called that "the feature rather than a defect". That is true *for a reader who asked*. For a reader who did not ask, the same sentence is why this reopened.

**Why opt-in, not opt-out.** Both need the same discovery path, because the gestures sheet names the key either way. So the only question is which default a reader who never opens the sheet gets. The answer is the default that changes nothing.

**The picture stopped being an exception.** `assets/preview.svg` was a 109-column render then. §5.1 could only say that the picture and the code "describe the same pane" by noting that the picture sits below the arrival width. With the rail asked for, they describe the same pane at every width.

**The cost fell on the sheet, not the pane.** A key is a row. The gestures table went from eleven keyboard rows to twelve, and every row count in §11.1 moved: the one-column rung to eighteen table lines in a twenty-row box, the two-column rung to `104 x 15` and `71 x 15`, and the roomy rung to `68 x 30`. (**Those numbers are B14's own.** §11.1 has the current ones.) **No width moved**, which kept this to one issue. The cells of `r` are `r` and `show or hide the left rail` (25 columns) or `the left rail` (13). Both fit inside the existing maxima: 22 and 28 wide, 13 and 18 tight. The plan predicted every one of these before the run, and every prediction held.

**The keep-set did not move, and the first reason written for that was false.** `r` is a fourth gesture a reader cannot guess, beside `f`, `m` and `?`. `SHEET_KEEP` keeps three, so one of the four goes first. `r` is given up at rank eight of `DROP_ORDER`, two before `f`, with `s` between them since B16.

The reason first recorded was that the drop order binds at 30 to 34 columns while a rail needs 134, so `r` cannot fire on the pane that drops it. **No such pane exists.** At 30 to 34 columns the rung is `from = 7`, and `r` is *kept*. This repository's `NARROW` table asserts that by name. The rank that drops `r` is `from >= 9`, which needs a width below thirty, and below thirty no sheet is drawn.

So the reorder is **unreachable on every pane that draws a sheet**. It is a defensive ordering of the tables, not an observable behaviour. `sheet_tables` asserts that the keep-set is `f`, `m` and `?`. Without the reorder, the original order would drop `f` instead. If a rung ever reaches that depth, `r` is the right one to lose, because it is the only one of the four that needs 134 columns. The audit found this. It is the fifth false claim in this element's documentation in two passes, and the second that could have been checked against a table in the same repository.

**An instrument note from the pass.** `cargo test --workspace` stops at the first failing binary. So a grep for `FAILED` over its output reports only that binary's failures, and it reads as green once that binary passes. Two counts in this pass were taken that way, and both were wrong. The first missed a *compile* failure, which prints no `FAILED` line. The second hid twenty-nine failures in later binaries. The flag is `--no-fail-fast`.

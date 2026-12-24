---
id: decision-31
title: §7 — how off-CPU time is counted
date: '2026-12-24T20:33:51Z'
status: accepted
---
**Per breaching frame on a fine clock, per round with a floor on a coarse one.** Ruled 2026-09-30, reader ([#270](https://github.com/breferrari/vigia/issues/270)). User-facing: none

Two failures acquitted a short tail of real work. Credit transfer let the off-CPU noise of many fast frames pay for a few slow ones. Quantisation read 20ms of work as one 15.625ms tick on Windows.

**Rejected: one floor of twenty Windows ticks on every platform.** It was the first version of this pass. It failed closed on any breach under 312.5ms of breaching wall time, so a real 3-frame host stall on Linux, which the nanosecond clock resolves, failed CI where it had been acquitted. It also missed the issue's criterion that the floor mean the same on a finer clock.

**Rejected: per-sample deficit everywhere, with a one-tick allowance per frame.** On Windows the tick is about the 16ms budget, so a genuine stall frame with a few milliseconds of work sits within one tick of its excess, and nearly every real stall would fail. The whole-round sum is what cancels the rounding there, because consecutive readings telescope and the error totals about two ticks, not one per frame.

**What remains.** On Windows a short real stall, under twenty ticks of breaching wall time, still fails closed. That is the one case the coarse clock cannot resolve.

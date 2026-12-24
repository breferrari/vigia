---
id: decision-12
title: I3 — why the scheduled soak is not twenty-four hours long
date: '2026-12-24T20:32:59Z'
status: accepted
---
> [!NOTE]
> **Why the scheduled soak is not twenty-four hours long**
>
> The budget is a claim about a day, and it stays one. The proof column changed, because its number could not be run: a **GitHub-hosted job is terminated at six hours** of execution time, and a self-hosted one gets five days. Verified against GitHub's published limits, 2026-07-31.
>
> So the scheduled run is 30 minutes a week on Linux, over the 20 x 200 fixture, which settles in about thirty seconds. *Ruled 2026-09-29, reader.* The four-hour daily run before it used 100 x 500, which settles in about eight hours, and 27 of 39 Linux runs failed on the climb, with no leak traced. The full 24h runs by `workflow_dispatch` on a runner with no cap. The sample **count** is fixed, so the statistic is computed the same way at any window.
>
> The warmup does not scale down. Every process climbs to an allocator plateau before it is flat. A window that is all warmup can only measure warmup, so the gate refuses to assert there. §7 carries that as a rule.

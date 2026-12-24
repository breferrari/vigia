---
id: decision-10
title: I2 — why it is two numbers
date: '2026-12-24T20:32:54Z'
status: accepted
---
> [!NOTE]
> **Why I2 is two numbers**
>
> I2 was written as one invariant, reading "re-highlighting is incremental". That merged two invariants with **different dependencies and different phases**. Incremental re-*diffing* needs only `gix` and is Phase 1. Incremental re-*highlighting* needs `syntect`, which Phase 1 does not include, so Phase 1 could not close while one number meant both. It was split on purpose, per the drift rule. The measurement that forced the split: re-diffing every changed file costs **18.58ms p99** on a 100k-line diff, against **3.27ms** for a single file. So I2a is load bearing, not an optimisation. Issues [#2](https://github.com/breferrari/vigia/issues/2) and [#4](https://github.com/breferrari/vigia/issues/4).

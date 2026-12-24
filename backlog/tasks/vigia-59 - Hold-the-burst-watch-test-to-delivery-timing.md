---
id: VIGIA-59
title: Hold the burst watch test to delivery timing
status: To Do
assignee: []
created_date: '2026-12-24T17:16:02Z'
labels: []
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/742
type: task
ordinal: 59000
workflow_history:
  - at: '2026-12-24T17:16:04Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
`crates/vigia-core/tests/watch.rs::a_burst_of_writes_becomes_one_tick` failed once in a full local `cargo test --workspace` run while the machine was loaded. The code it guards was unchanged.

## Evidence

- Local, macOS on an M1 Max, 2026-10-21, on branch `issue-664-lanes` (#739), which does not touch `vigia-core`. The panic was at `crates/vigia-core/tests/watch.rs:137` during the full workspace run. The same test then passed 5 of 5 run alone.
- Not yet seen on CI. #739's dispatched run 39542655034 was green on all three platforms.
- The test writes 30 files, then expects one tick within `SETTLE` with a 400 ms `quiet` window, and no second tick within `IDLE` (`watch.rs:120-140`). Under load, FSEvents can deliver the burst in two batches more than 400 ms apart, which would make two ticks.

## Ask

Make the test robust to delivery timing and keep what it asserts: a burst of writes is coalesced, and no tick follows once the burst is over.

Read `notify`'s FSEvents backend at the version in Cargo.lock before choosing a fix. Two options:
- Wait for every write to be seen before starting the clock.
- Assert on the number of ticks across the whole burst rather than on the first tick alone.

Do not widen the quiet window to pass. That changes the timing under test.

## Done when

- The test holds under load: 20 repetitions with an interleaved second workload.
- A scoped mutation that splits one burst into two ticks still fails it.

**From the roadmap** (Phase 13 — testable by construction): Hold the burst watch test to delivery timing
<!-- SECTION:DESCRIPTION:END -->

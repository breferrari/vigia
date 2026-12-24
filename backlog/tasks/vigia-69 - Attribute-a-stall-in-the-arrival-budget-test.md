---
id: VIGIA-69
title: Attribute a stall in the arrival budget test
status: To Do
assignee: []
created_date: '2026-12-24T17:16:26Z'
labels: []
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/1002
type: task
ordinal: 69000
workflow_history:
  - at: '2026-12-24T17:16:29Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
`arrival_holds_the_budget` in `crates/vigia/tests/budgets.rs` fails on a busy machine when the code is fine. A gate that fails by itself teaches people to rerun it.

## Measured

On an M-series Mac with other builds running, release build, the test run alone:

| Commit | Failed |
|---|---|
| 6f3bcbd (#994) | 2 of 10 |
| 2d06a28 (#995, which only moves code) | 4 of 10 |

The median frame was between 4.9ms and 6.5ms against the 16ms budget in every one of those runs. The failing ones had a p99 between 20ms and 61ms. No run was made on an idle machine.

## Cause

When a frame gate misses its budget twice, `holds_p99_ticked` looks at the thread's CPU time. If the process was off the CPU for long enough to explain the miss, the gate reports it and passes. This test has no CPU time to give: its second round returns `(fenced, None)`, so every miss is treated as ours. `pdf_stream_bound` in the same file passes `None` too, but on purpose: its work runs on a worker thread, which this thread's CPU clock cannot see. In the same runs, other frame gates missed the budget on wall clock too and passed for that reason.

## Options

1. **Record CPU time in the second round**, as the other gates do. `arrival_on` would have to sample it beside the wall time. This is the smallest change and keeps one rule for all frame gates.
2. **Count instructions instead of time.** On the same machine under the same load, the lowest of five runs was 42,300M on one commit and 42,335M on the other, 0.1% apart. That was measured from outside with `/usr/bin/time -l` on macOS, over the whole test rather than one frame. Whether Linux and Windows runners can give such a count has not been checked.

Option 1 looks like the place to start. Option 2 belongs with #754, which replaces absolute times with counts of work.

`sizing_a_whole_burst_does_not_change_the_frame_it_sits_in` also failed once in three full runs, at 10.1ms added against 8ms allowed. It compares two wall times and has no CPU check either, so look at it in the same change.

## Done when

- A stall while the process is off the CPU does not fail the test.
- A mutant that makes the frame do more work than the budget allows still does.

**From the roadmap** (Phase 13 — testable by construction): Attribute a stall in the arrival budget test
<!-- SECTION:DESCRIPTION:END -->

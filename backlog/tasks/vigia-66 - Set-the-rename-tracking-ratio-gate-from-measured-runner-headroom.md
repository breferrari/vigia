---
id: VIGIA-66
title: Set the rename-tracking ratio gate from measured runner headroom
status: To Do
assignee: []
created_date: '2026-12-24T17:16:19Z'
labels: []
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/935
type: task
ordinal: 66000
workflow_history:
  - at: '2026-12-24T17:16:21Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
`budgets.rs::rename_tracking_costs_nothing_when_nothing_was_deleted` failed on main at 6cb3d1d, on macOS only, in the debug lane (run 49236797184): with nothing deleted, the walk took 14.07ms with rename tracking and 4.67ms without. The gate allows 3x, so 14.00ms, and the run missed by 0.07ms. Every other test passed on every platform.

## Not a regression

Measured locally on an Apple silicon Mac, in the debug profile the CI lane uses, the two test binaries run alternately five times each, with one added line printing the pair:

| Commit | Ratio, 5 runs |
|---|---|
| v1.3.1 | 2.07, 2.06, 2.04, 2.04, 1.95 |
| 6cb3d1d (the red run) | 2.02, 2.05, 2.05, 2.05, 2.05 |

The ratio did not move across this morning's merges. No nightly run in the last 30 failed on this gate.

## The gate has no recorded headroom on CI

The limit was set in #539 to catch the old cost, 16x, when gix hashed every untracked file as a rename candidate. On a developer machine the ratio is about 2.05, 46% under the limit. On the macOS runner it read 3.02 in one run, and how close it usually runs there is unknown: the test prints the pair only when it fails, so no green log carries it.

A ratio gate that runs at its limit on one runner fails on noise, and a failure on noise stops merges as this one did.

## Proposal

1. Print the pair on every run, so each CI log records the ratio on each runner.
2. After a week of logs, set the limit from what the runners measure, with the headroom stated beside it in the test, as the absolute budgets do.
3. Meanwhile, take the minimum over more interleaved rounds than 7. One walk costs a few milliseconds, so 15 rounds adds well under a second.

Not proposed: raising the 3x by hand. The limit should come from measurements, and it should still fail on the 16x it was set to catch.

Also worth a look: with nothing deleted, tracking renames still costs about 2x the plain walk locally, where the design expects the two walks to cost about the same.

**From the roadmap** (Phase 13 — testable by construction): Set the rename-tracking ratio gate from measured runner headroom

**Comments on the issue**

*2026-12-14, breferrari:*

First ratios from CI, now that #936 prints them. Main at bc80796, run 49250137831, debug build, 15 rounds, median of each side:

| Runner | Tracking | Without | Ratio |
|---|---|---|---|
| macos-latest | 9.71 ms | 4.54 ms | 2.14 |
| ubuntu-latest | 10.73 ms | 5.44 ms | 1.97 |
| windows-latest | 16.70 ms | 11.69 ms | 1.43 |

The limit is 3.0. The red run on 6cb3d1d read 3.02 on macOS, so this one run puts macOS at about 29% below the limit. One run is one sample. The gate should be set from the spread of several runs per runner, and this issue stays open until there are enough.
<!-- SECTION:DESCRIPTION:END -->

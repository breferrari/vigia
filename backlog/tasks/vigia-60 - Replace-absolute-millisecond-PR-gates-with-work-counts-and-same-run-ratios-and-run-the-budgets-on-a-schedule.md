---
id: VIGIA-60
title: >-
  Replace absolute-millisecond PR gates with work counts and same-run ratios,
  and run the budgets on a schedule
status: To Do
assignee: []
created_date: '2026-12-24T17:16:05Z'
labels: []
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/754
type: task
ordinal: 60000
workflow_history:
  - at: '2026-12-24T17:16:07Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Timing gates that compare wall time against a fixed number of milliseconds keep failing on shared CI runners, which differ in speed and load. Ruled by the reader on 2026-10-21: "Those timing tests are annoying and I get the feeling we keep trying to make them tight. That just causes flakiness."

For 1.2.0 the absolute-ms gates were only marked `#[ignore = "scheduled budget"]`. This issue does the rest:

- Count the work (walks, reads, bytes written, scores) instead of milliseconds wherever the property allows it. Each conversion keeps what the old test caught, proved by a mutant.
- Where time must be measured, compare within the same run as an interleaved ratio. Ratios over sub-millisecond work go to the scheduled job too.
- A scheduled workflow (schedule and workflow_dispatch) runs the `scheduled budget` tests on all three OSes for several rounds and fails on a median breach, reporting per test.
- No `sleep` standing in for ordering: a test that needs A before B forces it (feed the event, step the lanes).
- Wall clock stays only as a generous hang guard.
- Put the remaining timing tests in a nextest test group with max-threads = 1.
- Keep nextest retries off on PRs: two flakes in the 1.2.0 cycle were real bugs.
- A `flaky` label and a weekly flake-rate sweep of the whole suite on all three OSes.

Folds in #730 and #742.

Done when: no PR job fails on an absolute millisecond figure, the scheduled job runs and reports, and CONTRIBUTING and SPEC state the rule.

**From the roadmap** (Phase 13 — testable by construction): Replace absolute-millisecond PR gates with work counts and same-run ratios, and run the budgets on a schedule

**Comments on the issue**

*2026-12-13, breferrari:*

A number for this issue's case. On #854's nightly (run 49087229038), the macOS runner's p99 for the overlay frame gates reached 47.3 ms against the nightly's 48 ms ceiling (16 ms × slack 3), with a 12x spread between p50 (4.0 ms) and max (68.2 ms). The same gate's p99 was 6.0 ms on ubuntu and 24.8 to 32.3 ms on Windows in the same run. The p50 says the frame is cheap; the p99 is the runner, and a gate that passes by 0.7 ms will flake. A same-run ratio or a work count would not read the runner's tail.
<!-- SECTION:DESCRIPTION:END -->

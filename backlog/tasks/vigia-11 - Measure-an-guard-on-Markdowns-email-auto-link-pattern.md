---
id: VIGIA-11
title: Measure an @ guard on Markdown's email auto-link pattern
status: To Do
assignee: []
created_date: '2026-12-24T17:13:58Z'
labels:
  - performance
milestone: m-0
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/265
type: task
ordinal: 11000
workflow_history:
  - at: '2026-12-24T17:14:00Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
After [#261](https://github.com/breferrari/vigia/issues/261)'s table guard, Markdown's remaining parse cost is spread over many patterns, and the largest single term measured is the email auto-link pattern at about 94µs a call. **This is not a breach on any platform measured**: this repository's worst 24-line screenful was `ROADMAP.md` at 10.03ms and `SPEC.md` at 8.81ms, both inside I9's 16ms, measured 2026-08-22 while fixing #261. I9: "Steady-state frame time holds 60fps under continuous edits." Budget **< 16ms** p99.

## Ask

Measure whether a presence guard on the email auto-link pattern saves anything at frame scale, then either land it or record why not.

- The email pattern can match only a line containing `@`, so it takes the same shape of guard #261 landed for the pipe: a zero-width `(?=[^@\n]*@)` presence test in front of it.
- The mechanism exists: `guard_markdown_tables` in `xtask/src/main.rs:201` rewrites the shipped dump and fails unless exactly one pattern was rewritten (`rewritten`, `xtask/src/main.rs:204`). Its fidelity and structural gates are in `crates/vigia-core/tests/coverage.rs`: `exactly_one_pattern_carries_the_table_guard_twice` (`coverage.rs:945`), `the_guarded_grammar_highlights_identically` (`coverage.rs:987`) and `the_repositorys_own_markdown_parses_identically_under_the_guard` (`coverage.rs:1074`).
- Behind the email pattern, a code-span negative lookahead measured about 36µs a call.

## Why it matters

Nothing a reader feels today. Headroom on a Markdown screenful is what keeps a slower machine or a denser document inside 16ms. It should not be taken ahead of anything a reader can feel.

## Constraints

- I9: **< 16ms** p99.
- A grammar rewrite must leave the highlighted op stream identical; the coverage gates above are what prove it.
- Every such rewrite bets that a cheap necessary condition dominates an expensive alternation, and has to be measured per pattern: a guard that never fails costs a scan of the line for nothing.

## Done when

- The per-call cost is turned into a per-frame number over real Markdown screenfuls (this repository's `ROADMAP.md`, `SPEC.md`, `RULINGS.md`, `README.md`), with and without the guard.
- Either the guard lands with a measured saving at frame scale, a rewrite count of exactly one for it in `xtask`, and the op-stream fidelity gate pointed at it, or the spec records the number and that the residual is not worth a second rewrite.

## Background

Found while fixing #261 and filed rather than fixed there, because it is the residual after that fix rather than part of it. With the table-detection blowup gone, no single pattern dominates; the cost is diffuse across many patterns on table rows carrying heavy inline markup.

The guard was **not attempted**, so 94µs a call is what it might save, not what it does. Two things a pass has to establish rather than assume:

- Whether 94µs a call is enough calls to matter at frame scale. #261's finding was that per-call and per-frame costs are different questions, and it was wrong in both directions before it was measured.
- Whether the guard is sound for this pattern as it was for the table branch. `xtask`'s exactly-one rewrite count (filed as `assert_eq!(changed, 1)`; now the `rewritten` count, `xtask/src/main.rs:204`) and the op-stream fidelity gate answer that, and they are cheap to point at a second pattern.

The pipe guard won by a factor of roughly 9000 on one real line (12.995ms to 0.0014ms).

The deferral row in `backlog/docs/Shelf.md`: "Not a breach on any platform measured, and shelved for that reason rather than for cost."

Related: [#264](https://github.com/breferrari/vigia/issues/264) (the fenced-block cost #261's guard does not reach).

**From the roadmap** (Phase 11 — off the paint): Measure an @ guard on Markdown's email auto-link pattern / The residual after #261 is a diffuse Markdown parse cost, largest single term an email auto-link at 94us a call. **Moved to Phase 11, 2026-10-19**
<!-- SECTION:DESCRIPTION:END -->

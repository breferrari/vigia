---
id: VIGIA-8
title: Measure the pane beside real agent sessions on other repositories
status: In Progress
assignee:
  - '@breferrari'
created_date: '2026-12-24T17:13:51Z'
updated_date: '2026-12-25T07:57:28Z'
field_updated_at:
  status: '2026-12-25T06:57:41.613Z'
  assignee: '2026-12-25T06:57:41.613Z'
  content: '2026-12-25T07:57:28.057Z'
labels:
  - process
milestone: m-0
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/72
type: task
ordinal: 8000
workflow_history:
  - at: '2026-12-24T17:13:53Z'
    status: To Do
  - at: '2026-12-25T06:57:41Z'
    from: To Do
    status: In Progress
  - at: '2026-12-25T07:57:28Z'
    checked: {ac: [1, 2]}
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
One working session of real use was recorded on 2026-08-07, on this repository beside an agent, and the instrument now costs a process start; what is still missing is more sessions, on other repositories and by other readers, and the human column of "what was reached for and not found". Spec §2 buys the product class on "correct while ignored, cheap for days, readable at a glance", and §10 asks the default-view question to be confirmed "against a week of real use". Spec §7: "**Every instrument above measures a fixture, so one of them measures a worktree instead, and it gates nothing.**"

## Ask

Run `vigia` beside a real agent session on a real repository, and record:

1. **Changed-file count over time**, as a histogram, not a maximum. Every deferred cost on the performance list is a function of it.
2. **Frame p99**, and whether a frame is ever over 16ms, and during what.
3. **RSS**, against the soak's plateau.
4. **Any disagreement with `git diff`**, the [#65](https://github.com/breferrari/vigia/issues/65) class.
5. **What was reached for and not found**, which is [#50](https://github.com/breferrari/vigia/issues/50)'s question and needs a person.

The instrument exists and asserts nothing about the product:

- `crates/vigia/tests/observe.rs::observe_a_working_session` (`#[ignore]`, `observe.rs:934-935`) drives the `vigia::run` pipeline over an existing worktree, with frame times in a fixed histogram that has 16000µs as an exact edge, the eight worst frames with their context, RSS and cache counters at 288 samples, and `WatchStats`.
- `observe_the_diff_against_git` (`observe.rs:973-974`) sweeps in its own process against `git diff --numstat -z` and `git status --porcelain -z`, in both directions.
- Configured by `VIGIA_OBSERVE_TREE`, `VIGIA_OBSERVE_SECS` and `VIGIA_OBSERVE_STOP` (`observe.rs:22-26`):

```sh
cargo test --release --test observe --no-run
cp target/release/deps/observe-*.exe /somewhere/outside/target/
VIGIA_OBSERVE_TREE=/path/to/worktree VIGIA_OBSERVE_SECS=7200 \
  VIGIA_OBSERVE_STOP=/somewhere/outside/target/stop \
  /somewhere/outside/target/observe.exe --ignored --nocapture observe_a_working_session
```

- Item 1 is taken by the sampler spec §11.2 B7 point 2 sanctions: `git status --porcelain --no-optional-locks`, counted, on a timer. B7 declined an observation log in the binary; this issue does not reopen it.

## Why it matters

Every budget is gated over a fixture, and the class argument rests on the condition the pane is actually left open in. The first session found a 591ms frame no fixture produced ([#129](https://github.com/breferrari/vigia/issues/129)) and a watch filtering 99.8% of 91,449 wakeups, which no fixture has a `target/` to show.

## Constraints

- Spec §11.1: "the monitor writes nothing". Everything an instrument writes lands outside the worktree.
- Spec §7: the oracle runs in a separate process, because diffing every changed file in the measured process is the materialise trap.
- No product code, flag, subcommand or environment variable the binary reads (B7).

## Done when

- At least one more recorded window on a repository other than this one, with items 1 to 4 in spec §10 beside the 2026-08-07 numbers and the window, tree size and agent stated.
- A window taken across one of the operations the performance issues name (`git reset --hard`, a rebase, a formatter or a generated-code sweep), so [#19](https://github.com/breferrari/vigia/issues/19), [#48](https://github.com/breferrari/vigia/issues/48) and [#73](https://github.com/breferrari/vigia/issues/73) get a number at the scale they are about.
- Item 5 has entries from at least one more reader, posted on #50.
- If nothing breaches, that is recorded as the result.

## Background

**Original framing.** Every performance number in this repository comes from a fixture. `crates/vigia-core/tests/budgets.rs` builds 100 files × 500 lines and rewrites them line for line; the soak drives the same shape; `examples/timings.rs` drives the core. None is a repository with an agent writing to it. Glance is gated by rendering tests and cheap-for-days by the soak; correct-and-cheap under continuous agent writes had no measurement. §10's "confirm against a week of real use" had no issue behind it, so #50 sat unresolvable, which is the hole [#34](https://github.com/breferrari/vigia/issues/34) added the fifth pre-flight comparison for. Several shelved entries were the same claim about a number nobody had: [#19](https://github.com/breferrari/vigia/issues/19) (36.71ms at 2000 files), [#16](https://github.com/breferrari/vigia/issues/16) (timestamp-preserving writes), [#48](https://github.com/breferrari/vigia/issues/48) (ten thousand files) and [#73](https://github.com/breferrari/vigia/issues/73) (the margin's recompute volume). "One session of real use converts four judgements into measurements." This is not a benchmark and should not become one. At filing, the status bar's frame p99 and RSS ([#41](https://github.com/breferrari/vigia/issues/41)) were named as the instrument.

Original exit criteria: a recorded session with the numbers above, in the repository (done, spec §10); #50 ruled on evidence (open); each shelf entry deferred on an unmeasured likelihood keeps its reason with a number or has it corrected (done on #19, #16, #48, #73); if nothing breaches, record that.

**Comment, outside reader, two things reached for and not found.** (1) **Other worktrees**: the reader expected to see the repository's worktrees and could not; that is the multi-worktree view §4 defers-not-rejects. (2) **Committed work**: files the reader committed disappeared and read as missing rather than as done. Correct for working-tree-vs-index, and #50's question arriving from outside. One reader, reported second-hand.

**Comment, the plan (branch `72-the-workload-gets-a-measurement`).** Premises settled: the session was the workload (93 tracked files, a 5.0 G `target/`); items 2 to 4 can be taken without a human because `crates/vigia/tests/soak.rs::drive` assembles the pipeline from the public API and `vigia::memory::resident()` is `pub`; the oracle cannot share a `Frame`; whether `notify`'s recursive watch survives 5.0 G of `target/` under builds was itself a measurement (`WatchStats.filtered`); a p99 over an unbounded stream needs a fixed histogram so the instrument does not drift; #50 cannot be ruled from one session. `mod statistic` in `observe.rs` is not ignored, so `cargo test` covers bucket placement, the budget edge, the percentile interval, retained-worst correctness, a binary numstat row, a renamed row, disagreement in both directions, and a positive control.

**Comment, instruments in flight.** B7 sampler from 2026-08-07 14:26 UTC; `observe_a_working_session`, 288 samples over a 4h window, and the oracle every 120s, both from 14:45 UTC, stopped by a sentinel. The measured process was the built test binary run directly, so it held no `target/` lock.

**Comment, the first window, recorded 2026-08-07.** Reference machine, release, this repository (93 tracked files, a 5.0 GiB `target/`), with an AI coding agent building, testing and writing. Four windows: 850s, 650s and 1000s on the first harness, 675s on the corrected one. The B7 sampler over the whole pass: 3,960 samples across 4,942 seconds. No frame failed.

- Item 1: max **3** changed files, mean 0.85, a **clean tree 41.3%** of the time. At most **one** file inside the settle margin at any sample, in **7.63%** of them. `tracked diffs max 3` in every window.
- Item 2: one frame at **591.74ms**, 54 frames into a settled session, one changed file, nine drawn rows, no key pressed; reproduced at **591.09ms**, frame 140 of 151. The tick had written the first Markdown the process drew. Filed as [#129](https://github.com/breferrari/vigia/issues/129), since closed.
- Item 3: RSS is set by which grammars have compiled, not the diff. Clean tree started at **8.96 MiB**, one dirty `.rs` at **23.08**, `.rs` and Markdown at **44.99**, peaks 21.98, 44.5, 47.69. The soak's plateau is 18.5 to 22.0 MiB over 20 x 200 and 30.4 over 100 x 500. No drift claimed.
- Item 4: **34 sweeps, zero disagreements**, on `core.autocrlf=true` with LF blobs and CRLF on disk, #65's configuration.
- I1: the watch took **91,449 wakeups and filtered 91,252 (99.8%) to produce 55 ticks**; for the first **530 seconds** there were zero frames.
- Item 5: unchanged, the two outside-reader entries above.
- Correction: the smoke run's "max 6.48ms, none at or over I9's budget" over 13 frames is withdrawn. That maximum was the first frame, and the harness then left `Shell::draw`'s repaint out; the corrected harness measures the same shape at **558.83ms**. Frame three onward is unaffected. The instrument found three defects in itself: a p99 quoted over 55 frames (the maximum below a hundred), a cadence line dividing by samples that arrived rather than planned, and the repaint.

At that point the issue moved from Phase 6 to the Shelf, because a week is a duration and no pass produces one.

**Comment, pane observation 2026-08-18, `glyph-ladder-159` worktree.** The churn band read as sparse noise at low write rates: six isolated bars across about a hundred columns. Specified behaviour per [#158](https://github.com/breferrari/vigia/issues/158). Since resolved: [#457](https://github.com/breferrari/vigia/issues/457) removed the element.

**Comment, pane observation 2026-08-18, during [#135](https://github.com/breferrari/vigia/issues/135).** Workload `vigil-mind`, 20 changed files, TypeScript, an agent writing; Windows Terminal on Windows 11. Readouts: **1.0ms frame, 40MiB, `2/20`, follow on.** Two scrollbars at the right edge, `vigia`'s and apparently Windows Terminal's. Discriminator: scroll with `j`; ours moves, the host's cannot. Same ambiguity as [#81](https://github.com/breferrari/vigia/issues/81) (closed), and [#98](https://github.com/breferrari/vigia/issues/98) if ours. Not resolved on this thread (not verified since).

**Comments, CI timing observations, 2026-08-26.** `crates/vigia-core/tests/watch.rs::git_object_churn_never_produces_a_tick` failed twice on `macos-latest` (runs 32914344184 and 32939437015, "git internal writes woke the monitor") on diffs that do not touch the watch; `budgets.rs::the_frame_budget_holds_through_a_bulk_rewrite` failed its fixture-validity guard on the musl leg (run 32916672962, "the bulk rewrite settled part-way through", reuse 1 vs 0). The I1 guard was to stay strict. [#337](https://github.com/breferrari/vigia/issues/337), "Timing-sensitive tests fail under CI load, on all three platforms", closed 2026-08-26, is the nearest later issue (not verified that it covers these runs).

**From the roadmap** (Phase 11 — off the paint): Measure the pane beside real agent sessions on other repositories / The thesis workload, measured from real use rather than a fixture. **Moved to Phase 11, 2026-10-19**

**Comments on the issue**

*2026-08-05, breferrari:*

First outside-reader use data, the kind item 5 says only a human produces — two things reached for and not found:

1. **Other worktrees.** The reader expected to see the repository's worktrees and could not. That is the multi-worktree view §4 defers-not-rejects and calls the strongest differentiator after glanceability; this is the first reach-for recorded from use rather than from the spec's own argument.
2. **Committed work.** Files the reader had committed disappeared from the pane and read as missing rather than as done. Correct behaviour for working-tree-vs-index, and exactly #50's question arriving from outside: the comparison the tool defaults to is not the comparison a newcomer's mental model expects. This is a datum for #50, not a verdict — one reader, reported second-hand — but it is the first entry in the column that issue has been waiting on.

*2026-08-07, breferrari:*

## Plan, before implementing

Branch `72-the-workload-gets-a-measurement`, worktree `vigia.a`. Instruments are already running and are named at the bottom.

### What the record gave me

- **Spec §7**: *"the soak is `vigia::run` with the terminal removed"*. The home for an instrument that measures this product is the test crate, not the product.
- **Spec §11.2 B7, ruled 2026-08-05**: the observation log is **declined**. Point 2 is the sanctioned instrument for item 1 (`git status --porcelain`, counted, on a timer). Point 5 is the sanctioned home for the rest. **This plan builds nothing into the binary and does not reopen B7.**
- **Spec §11.1**: *"the monitor writes nothing"*. Everything this pass writes lands outside the worktree.
- **Spec §7**: *"a gate whose setup materialises every unit has measured the cheapest cache population"*. That rule is what shapes the oracle below, and it is the one that cost this repo eleven green gates over an 18.36ms p99.

### Premises, and what settled each

| Must be true | Answer |
|---|---|
| This session is the workload #72 names | **Measured.** An agent writing Rust and markdown to a real checkout, running cargo builds and suites. `git ls-files` = 93 tracked files; `du -sh target` = **5.0 G**, which is what makes the event volume real rather than synthetic |
| Items 2 to 4 can be taken without a human reading a status bar | **False as this issue wrote it, true as §7 already rules.** `crates/vigia/tests/soak.rs::drive` assembles the whole `vigia::run` pipeline from the public API, and `vigia::memory::resident()` is `pub` |
| An oracle sweep can run without warming what is being measured | **It cannot share a `Frame`.** Diffing every changed file is §7's materialise trap exactly, so the sweep runs in its own process |
| `notify`'s recursive watch survives 5.0 G of `target/` under cargo builds | **Unknown, and this is one of the measurements.** `WatchStats.filtered` is the counter and the harness prints it |
| A p99 can be kept over an unbounded stream without the instrument itself drifting | **It cannot.** ~20 fps over three hours is ~216k samples, and a growing `Vec` is drift the instrument would then report as the product's. So a fixed histogram, p99 reported as the bucket interval containing the rank, exact max beside it |
| #50 can be ruled from one session | **No.** §10 asks for a week and one session is one datum. #50 stays open with the evidence attached |

### What ships

**`crates/vigia/tests/observe.rs`**, new. An instrument, not a gate: it reports and asserts nothing about the product.

- `observe_a_working_session` (`#[ignore]`): the measured loop over an existing worktree, mirroring `soak::drive` minus the synthetic writer and minus scripted input, because the workload is the agent. Frame times into a fixed histogram with **16000µs an exact edge**, so "ever over I9" is a count rather than an interpolation; the eight worst frames retained with their context (changed files, rows drawn, paths in the tick), which is item 2's *"and during what"*; RSS, changed-file count and all four retained-cache counters at a fixed 288 samples, so this report and the soak's are comparable; `WatchStats` for the filter question.
- `observe_the_diff_against_git` (`#[ignore]`): one oracle sweep in its own process against its own `Worktree`. `git diff --numstat -z` for the tracked side, `git status --porcelain` for the path set including untracked, and disagreements reported **in both directions**.
- `mod statistic`, not ignored, so `cargo test` carries them: bucket placement, the budget edge being a boundary, the percentile interval containing the true value, retained-worst correctness, a binary numstat row reading as binary rather than as `+0 -0`, a renamed row naming the new path, disagreement in both directions, and **a positive control** so the check is tested in the false-positive direction too. Each mutation tested before it is trusted.

No product code, no dependency, no flag, no subcommand, no env var the binary reads.

### Then

Spec §10 gets a new answered bullet carrying the session's numbers with the window beside each, in the shape the I3 bullet already uses, and the two open bullets naming #72 get their real-use half. Spec §7 gets one bullet naming the harness and the separate-process rule. The task is marked done. #19, #16, #48 and #73 each get the number their deferral reason rested on, or a correction.

### Out of scope, deliberately

No ruling on #50. Item 5 of this issue (*"what was reached for and not found"*) stays a human column and this pass adds nothing to it beyond the comment above.

### Instruments running now

- The B7 sampler, since **before this branch carried any edit**: `git status --porcelain --no-optional-locks` once a second over `vigia.a`, recording changed / tracked / untracked and how many are inside the two-second settle margin (which is #73's number). Output is outside the worktree, in this session's scratchpad.
- The harness and the oracle loop start once the harness exists, and run for the rest of the pass. Both are stoppable by a sentinel file so a run that is ended early still prints its report.

*2026-08-07, breferrari:*

## Instruments in flight, so the machine is not a surprise to anyone else

The reference machine is a shared resource for the length of this, and the last time a long run was recorded only in a commit message a parallel session called it unstarted and ran suites on top of it. So, plainly:

| Instrument | Started (UTC) | Ends |
|---|---|---|
| The B7 dirty-file sampler, 1s cadence | 2026-08-07 14:26 | with the pass |
| `observe_a_working_session`, 288 samples over a 4h window | 2026-08-07 14:45 | with the pass, via a stop sentinel |
| `observe_the_diff_against_git`, one sweep every 120s in its own process | 2026-08-07 14:45 | with the pass, via the same sentinel |

Output lands outside the worktree, in this session's scratchpad, and the numbers come back here. The measured process is the built test binary run directly rather than through `cargo test`, so it holds no `target/` lock and the session can keep building underneath it, which is the point.

**The workload is this pass.** `git ls-files` is 93 tracked files and `du -sh target` is 5.0 G, so the tracked set is small and the filesystem event volume under a build is not. `WatchStats.filtered` is the counter that says what the ignored subtree costs the watch, and no fixture in this repository has ever had a `target/` in it.

**A smoke run of 24 seconds against a scripted writer, before the real window opened**, to confirm the harness works end to end rather than to measure anything: 13 frames, 13 ticks, max 6.48ms, none at or over I9's budget, and the oracle agreed with git on every changed path. One number from it is already worth flagging and will be checked properly over the real window: RSS sat at **44.8 to 45.9 MiB** over a two-file worktree, against the soak's **30.4 MiB** plateau at 100 files of 500 lines. If that holds, the level is set by something other than the diff.

*2026-08-07, breferrari:*

## The first window is recorded, and this issue stays open on the Shelf

Re-housed from Phase 6 to the Shelf rather than closed, and the reason is the one this issue has always turned on: it asked for a **working session** and got one, but what [#50](https://github.com/breferrari/vigia/issues/50) waits on is a **column** of them, and a pass cannot produce a duration. Phase 6 closed with the five rows that had a number to take; holding it open until somebody has used the tool for a week would make the milestone a calendar rather than a queue.

**The next window costs a process start.** That is what changed, and it is the durable half of this.

```sh
cargo test --release --test observe --no-run
cp target/release/deps/observe-*.exe /somewhere/outside/target/
VIGIA_OBSERVE_TREE=/path/to/worktree VIGIA_OBSERVE_SECS=7200 \
  VIGIA_OBSERVE_STOP=/somewhere/outside/target/stop \
  /somewhere/outside/target/observe.exe --ignored --nocapture observe_a_working_session
```

Full numbers are in spec §10 beside the fixture ones. What follows is the session itself.

## What was run

Reference machine, release, this repository (93 tracked files, a 5.0 GiB `target/`), with an AI coding agent building, testing and writing to it. **Four windows**, quoted with their spans and their harness because they are not all the same claim: **850s** and **650s** and **1000s** on the harness as first written, and **675s** on the corrected one. Alongside them the sampler §11.2 B7 point 2 names, `git status --porcelain` at one second, over the whole pass: **3,960 samples across 4,942 seconds**. No frame failed in any window.

## Item 1, the changed-file count over time

> Max **3** changed files, mean 0.85, and a **clean tree 41.3%** of the time. At most **one** file inside the two-second settle margin at any sample, in **7.63%** of them. `tracked diffs max 3` in every window.

Four shelf entries were deferred on exactly this number and each now carries its re-reading: [#19](https://github.com/breferrari/vigia/issues/19), [#16](https://github.com/breferrari/vigia/issues/16), [#48](https://github.com/breferrari/vigia/issues/48), [#73](https://github.com/breferrari/vigia/issues/73). None of them closes on it. The operations that produce four figures are each one command away and none of them happened here, and this is one small repository.

## Item 2, frame time, and what breached

One frame at **591.74ms** against I9's 16ms, fifty-four frames into a settled session, on one changed file and nine drawn rows, **with no key pressed**. The corrected harness reproduced it at **591.09ms**, frame 140 of 151. The tick had written the first Markdown the process had drawn.

Spec §10 already knew that cost and lists the ways a reader meets it: `G`, a follow jump, scrolling up. Every one is a key the reader pressed. This is the route nobody wrote down, and it is the one this tool exists for. Filed as [#129](https://github.com/breferrari/vigia/issues/129), and re-housed to **Phase 8** rather than the shelf, because what is left of it is a hitch a reader feels rather than a likelihood nobody has measured.

## Item 3, RSS, and the answer is not the diff

Four starting levels settle it. A window that started on a **clean** tree began at **8.96 MiB**; one with a single dirty `.rs` at **23.08**; one with `.rs` and Markdown both dirty, so the warmer had both, at **44.99**. Each climbed as further grammars compiled, to peaks of 21.98, 44.5 and 47.69.

The soak's plateau over its own 20 x 200 fixture is 18.5 to 22.0 MiB and over 100 x 500 is 30.4. So a real repository sits **above** a fixture five times its size, and the term that separates them is **which grammars have compiled**, not the size of the diff. No drift is claimed from any window: all four are far under I3's, and the instrument prints levels and refuses verdicts.

## Item 4, disagreement with `git diff`

**34 sweeps, one every 120 seconds, zero disagreements.** Each in its own process against its own `Worktree` so it cannot warm what is being measured, comparing per-file `+N -M` against `git diff --numstat -z` and the changed path set against `git status --porcelain -z`, in **both directions**. The checkout is `core.autocrlf=true` with LF blobs and CRLF on disk, which is [#65](https://github.com/breferrari/vigia/issues/65)'s exact configuration and the one no fixture had.

## And I1, which was not on the list and is the most visible thing in the report

The watch took **91,449 wakeups and filtered 91,252 of them, 99.8%, to produce 55 ticks**. For the first **530 seconds** of that window there were **zero frames** while tens of thousands of events arrived and were discarded. That is a 5.0 GiB `target/` under a running build, and no fixture in this repository has one anywhere in it.

## Item 5 is unchanged, and it is the half that needs a person

*"What was reached for and not found"* has the two entries above from an outside reader and no harness adds a third.

## A correction to the start comment on this issue

That comment quoted a smoke run at *"max 6.48ms, none at or over I9's budget"* over 13 frames. **Withdrawn.** That maximum was the **first** frame, and the harness at the time left `Shell::draw`'s repaint out, so it timed the plain half of a frame the reader sees painted twice. The corrected harness measures the same shape at **558.83ms**. Everything at frame three or later is unaffected, which is where all four windows' headline figures sit; two second-frame figures (146.12ms, 53.01ms) sit exactly where a displaced first-frame debt would land and are not quoted anywhere. Spec §10 carries the same split, and §7 carries the mechanism and the gate that now holds it.

**The instrument found three defects in itself**, two on its first window and the third under review, which is the argument for running one rather than reading one: a p99 quoted over 55 frames where the arithmetic makes it the maximum below a hundred, a cadence line dividing by the samples that arrived rather than the ones planned, and the repaint above.

*2026-08-17, breferrari:*

Observation from a live pane, 2026-08-18, watching the `glyph-ladder-159` worktree while that work was being built.

**The churn band reads as sparse noise rather than as a graph at low write rates.** Six isolated single-column bars across roughly a hundred columns, with wide blank gaps between them. That is the specified behaviour: #158 ruled that an empty column of the band draws nothing, on the grounds that a full track of `_` across the pane "reads as a dashed rule" and the band has edges the sparkline does not. Nothing is wrong with the projection, and the picture is honest, since the worktree genuinely was written in bursts.

What the ruling did not anticipate is how it reads when the bursts are **few and far apart**. Between them the band is empty, so the element occupies four rows of pane and draws almost nothing, and the eye reads scattered ticks rather than a shape. That is the failure mode a track exists to prevent one element over, which is why this is worth recording rather than filing as a defect: the reasoning that removed the track is about a *dense* band, and a sparse one is a case it did not price.

It sits beside an already-open thread rather than starting a new one: the 2026-08-16 record lists the sparkline's own `_` track as "reported as looking bad alongside the band's", still unresolved and needing its own ruling because #78 is explicit.

No change made. Recorded here because the workload evidence is the accumulation rather than any single line.

**Session shape**: attended, reader at the keyboard with the pane open on the worktree being built. That is the arrangement this issue says has never been measured, and it produced this observation within the hour.

*2026-08-18, breferrari:*

### Pane observation, 2026-08-18

Reported from use during the [#135](https://github.com/breferrari/vigia/issues/135) pass. Workload: `vigil-mind`, 20 changed files, TypeScript, an agent writing into it. Windows Terminal on Windows 11. Readouts at the moment of the screenshot: **1.0ms frame, 40MiB, `2/20`, follow on.**

**Two scrollbars are visible at the right edge**, `vigia`'s and what appears to be Windows Terminal's own, side by side. The pair reads as broken whoever owns the outer one, because a reader sees two tracks and only one answers `j`.

Unresolved from a screenshot, and the two candidates want different fixes:

- **The outer bar is Windows Terminal's**, drawn over the alternate screen. Then this is a host quirk and the question is whether anything can be done about it from here, not a defect in the drawing. This is where [#81](https://github.com/breferrari/vigia/issues/81) landed on the same ambiguity: *"the wash stops where `with_bar` narrows the rect, and the mark in the report was the host terminal's own scrollbar."*
- **The outer bar is ours**, drawn brighter than intended. Then it is a colour question and neighbours [#98](https://github.com/breferrari/vigia/issues/98).

What supports the first: the diff's green row wash stops cleanly before that column, so `with_bar` is reserving the rect correctly. What does **not** support it, contrary to a first reading: the absence of `▲`/`▼` step buttons cannot be judged at this size, and `render.rs` draws them whenever `rows >= STEP_FLOOR`, which a pane this tall clears.

**The discriminator is one keystroke**: scroll with `j`. Ours moves, the host's cannot, because the alternate screen has no scrollback to move through. If both are inert, Windows Terminal is drawing a phantom bar over the altscreen.

Filed here rather than as its own issue because it is one line of workload evidence and the accumulation is the point, not any single line. The frame and memory readouts above are the same instrument: **1.0ms against the 16ms budget on a real 20-file worktree**, which is the thesis workload this issue exists to measure rather than a fixture.

*2026-08-26, breferrari:*

Workload evidence, 2026-08-26: crates/vigia-core/tests/watch.rs::git_object_churn_never_produces_a_tick failed once on macos-latest CI (run 32914344184) on a diff that cannot reach the watch (theme ramp interpolation), and passed on rerun. One occurrence, filed as a flake observation, not a diagnosis.

*2026-08-26, breferrari:*

Second CI timing observation today, different platform and different guard: budgets.rs::the_frame_budget_holds_through_a_bulk_rewrite failed its own fixture-validity guard on the musl leg (run 32916672962, 'the bulk rewrite settled part-way through', reuse 1 vs 0) on a chrome-only diff (#331) that touches neither the watch nor the settle margin. Filed as an observation; if these two accumulate, the settle margin on loaded CI runners becomes a real row.

*2026-08-26, breferrari:*

Third CI timing observation in one day, and the macOS one has now repeated: crates/vigia-core/tests/watch.rs::git_object_churn_never_produces_a_tick failed again on macos-latest (run 32939437015, 'git internal writes woke the monitor'), on the simplify pass whose diff touches no watch code. Same test, same platform, second occurrence today (first: run 32914344184). That is a pattern rather than noise now: FSEvents on a loaded runner appears to coalesce a git-internal write into the settle window. Worth its own row if it happens once more, and worth remembering that the invariant it guards (I1: git's own object churn must not wake the monitor) is real and worth keeping strict rather than loosening the test.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 The instrument's loop runs the diff worker, the background parse, grammar warming and the settle wake, each held by a test that failed before
- [x] #2 The git check agrees on untracked folders, staged files and moved files, each held by a test that failed before
- [ ] #3 Spec §10 has an agent window on another repository with items 1 to 4, and the window, tree size and agent
- [ ] #4 Spec §10 has a window across a reset, a rebase and a formatter sweep
- [ ] #5 Each breach has a task, or §10 says that nothing breached
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
Two PRs. Ruled 2026-12-25, session.

**Instrument repair.** `crates/vigia/tests/observe.rs` no longer does what `Shell` does. It has no diff worker, no background parse, no re-warming of grammars and no wake for the settle margin, and its clock starts after the status walk. Its git check reports false disagreements for untracked folders, staged files and moved files. The hand copy stays, because running the real pane needs a new `probe::Mark` in product code and is Unix only.

- The loop calls `arm_frame`, `rediff_in`, `warm_repository`, `parse_ahead`, `worth_warming` and `patience`, all public. It drains a batch and paints once.
- The git check uses `-uall --no-renames`, turns rename pairing off and skips rows that are only staged.
- Tests: `late_grammar_colours`, `settle_wakes_loop`, `large_file_leaves_frame`, `untracked_folder_agrees`, `staged_file_skipped`, `moved_file_agrees`.
- Spec §7 says which stages the instrument runs and which it leaves out.

**Measurement windows.** Run alone on a quiet machine. An agent works for 40 minutes in a scratch clone of `breferrari/shardmind`, nothing pushed. Then 15 minutes over a clone of `django/django`: a 300-commit reset, a rebase and a formatter sweep. The numbers go in §10 beside those of 2026-08-07, with the window, tree size and agent, and the statement that it was not the reader's own session. A breach becomes a task. No breach is recorded as the result.

Out of scope: product code, new budgets, fixing a breach, and entries from a second reader, which have their own task.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
The entries from a second reader are VIGIA-87, since they need a person. Ruled 2026-12-25, session.

Added past the plan, found in review: the loop also scores large renames with `Pictures`, because without it a bulk delete walks status again and again, which the pane does not do. It counts the staged run of a clean tree. More tests: `clean_tree_warms`, `deep_rows_colour`, `large_rename_pairs`, `clean_tree_counts_staged`, `burst_draws_once` and `svg_counts_agree`. The parsing of renamed rows is gone, since the git check asks for none.

The review added more: line counts are held to the git oracle's rule and not to an exact match, a path is reported only when two sweeps disagree on it, a nested repository compares by name, and a submodule has no line count.

Waiting on a quiet machine for the measurement windows, which are the second pull request. The instrument repair is done. Criteria 3 to 5 are open.
<!-- SECTION:NOTES:END -->

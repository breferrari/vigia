---
id: VIGIA-44
title: Find why a waiting watcher hangs on Windows CI
status: To Do
assignee: []
created_date: '2026-12-24T17:15:18Z'
labels:
  - internal
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/888
type: task
ordinal: 44000
workflow_history:
  - at: '2026-12-24T17:15:20Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
**The detail that matters:** in the latest run, with the step lines #849 added after #848, stderr ends at `step: next tick`. `tick_within`'s guard thread should print `step: stop` after 10 s and then call the stopper, and that `eprintln` never ran in the 110 s before nextest killed the test. So the whole test process looks stalled, not only the watcher.

Four watch tests have timed out at nextest's 120 s on `test (windows-latest)` in two days, each while waiting on the watcher:

| Run | Date | Branch | Test |
|---|---|---|---|
| 48981217934 | 2026-12-12 | dependabot (base 564b7a9) | `vigia-core::watch a_stopper_unblocks_a_waiting_watcher` |
| 49033321020 | 2026-12-12 | main (1756afe) | `vigia-core::relative a_worktree_discovered_by_a_relative_path_still_ticks` |
| 49077241752 | 2026-12-13 | PR #841 (9ca6c21) | `vigia-core::watch moving_a_linked_worktrees_head_produces_a_tick` (#848) |
| 49131726683 | 2026-12-13 | main (7876f8f) | `vigia-core::watch a_rename_is_followed_to_where_the_file_now_is` |

The first row is the test that exists to check that a stopper unblocks a waiting watcher.

Three of the four predate the pull requests merged on 2026-12-13 (the first, #867, merged at 12:14 UTC). The code at 7876f8f is the same as at 428f78f, whose main run passed, and 20 Windows test jobs passed between 2026-12-13 13:05 UTC and the failure. Retries are off by design (`.config/nextest.toml`), so a hang shows as a red main.

**No visible onset.** Of the last 300 CI runs, 273 are from 2026-12-12 and 2026-12-13, and only 27 from 2026-10-21 to 2026-12-11. Three hangs in about 250 Windows jobs is about 1%, so the earlier 27 runs would likely show none. The runner image (`windows-2025-vs2026` 20261129.326.1 on 12-08, 20261207.335.1 from 12-12) and the toolchain (Rust 1.100, #788) both changed before the burst, so neither can be told apart from the run count. No watcher code or `notify`, `crossbeam-channel` or `windows-sys` version changed between v1.2.3 and the first hang's base.

To find out: which thread is stuck (a dump at the nextest timeout on Windows), and whether `Stop` reaches a loop blocked inside the notify Windows backend.

Release-note: none

**From the roadmap** (Phase 12 — correct at the edges): Find why a waiting watcher hangs on Windows CI

**Comments on the issue**

*2026-12-13, breferrari:*

No hang in 96 loops on `windows-latest`.

A throwaway branch looped `cargo nextest run -p vigia-core --test watch --test relative --profile ci` for 45 minutes on `windows-latest` (run 49146305625, 2026-12-13 18:29 to 19:14 UTC). That is 96 loops of 63 tests, or 6,048 test runs. Each loop took 26.5 to 41.7 s, and no test reached nextest's timeout.

One test failed once, in loop 3: `a_continuous_writer_still_gets_a_tick_within_max_delay`, after 4.7 s. It is a timing budget missed on a loaded runner, the #263 family, and not a hang.

At about 1% per job, 96 loops without a stall does not rule the hang out. It means the hang is rare enough that a dump needs many more runs, or the conditions of a full CI job (all test binaries in parallel), which this loop did not reproduce.

The watchdog that was meant to dump the threads of a stalled test process had a bug: a PowerShell date subtraction (`op_Subtraction`) failed inside its background job, which surfaced only at the end. Since nothing stalled, no dump was missed. Anyone reusing that script must fix the age check first. The branch is deleted.

*2026-12-14, breferrari:*

Seen again in run [49225226562](https://github.com/breferrari/vigia/actions/runs/49225226562) (#930 at d1ce47d, windows-latest): `moving_a_linked_worktrees_head_produces_a_tick` terminated at 120 s. Same shape as before: the step lines reach `next tick` and `step: stop` never prints. The other 2348 tests passed. #930 moves `gix` calls in `watch.rs` behind `git.rs` without changing what they do; the hang predates it (#848 was first seen on #841, which does not touch `watch.rs`).
<!-- SECTION:DESCRIPTION:END -->

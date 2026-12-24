---
id: VIGIA-39
title: Find the hang in a linked worktree's HEAD watch on Windows
status: To Do
assignee: []
created_date: '2026-12-24T17:15:05Z'
labels:
  - bug
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/848
type: bug
ordinal: 39000
workflow_history:
  - at: '2026-12-24T17:15:07Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
**First sighting, no history.** This is one failure. It is not a known flake.

`vigia-core::watch::moving_a_linked_worktrees_head_produces_a_tick` hung on `windows-latest` in run [49077241752](https://github.com/breferrari/vigia/actions/runs/49077241752) (attempt 1, PR #841 at 9ca6c21). nextest reported SLOW at 30, 60 and 90 s and was terminated at 120 s. The other 2262 tests passed.

**History.** The last twenty `main` CI runs pass it on Windows in 0.64 to 1.29 s, with no timeout. #841's earlier run on the same commit (49075985147) passed it in 0.713 s. The nightly does not run it on Windows.

**Not #841.** The test's path is `Worktree::discover` → `Worktree::watch` → `watch::Watcher::new`, which arms notify through `watch.rs`'s own `arm`, not `filewatch::arm`. #841 does not change `watch.rs` or `worktree.rs`. nextest runs each test in its own process.

**This may be the product, not the test.** `tick_within` stops the watcher after `ceiling(SETTLE)`, 10 s plus CI slack. A 120 s hang means something blocked outside that bound. `Worktree::watch` and `next_tick` are what the pane runs on Windows, so a watch that blocks past its stopper is a pane that stops updating.

**Where it can block.** The log does not say which of these it was:

1. the `git symbolic-ref HEAD refs/heads/main` subprocess in the linked worktree;
2. `Worktree::discover` on the linked worktree;
3. `Worktree::watch`, while setting up the watch;
4. `next_tick` not returning after `stop()`, for example while busy inside a refresh.

**The cheapest way to tell next time.** The test writes one line to stderr before each of the four steps. nextest prints a test's captured output when it times out, so the last line names the step that blocked. A stack capture from nextest on timeout would show more, but costs setup on the Windows runner. This issue proposes the stderr lines. It does not build them.

Done when the step that blocks is known and either fixed or shown to be the test's own.

**From the roadmap** (Phase 12 — correct at the edges): Find the hang in a linked worktree's HEAD watch on Windows

**Comments on the issue**

*2026-12-13, breferrari:*

The same family is tracked in #888: four watch tests timed out at 120 s on Windows between 2026-12-12 and 2026-12-13. In the latest one (run 49131726683), the step lines #849 added show the test reached `next tick`. `tick_within`'s guard thread never printed `step: stop` in the 110 s that followed, so the stall is not only the watcher missing an event.

*2026-12-13, breferrari:*

The same family is tracked in #888: four watch tests timed out at 120 s on Windows between 2026-12-12 and 2026-12-13. In the latest one (run 49131726683), the step lines #849 added show the test reached `next tick`. `tick_within`'s guard thread never printed `step: stop` in the 110 s that followed, so the stall is not only the watcher missing an event.
<!-- SECTION:DESCRIPTION:END -->

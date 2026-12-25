---
id: VIGIA-10
title: Stop syntect recompiling a fence's closing regex on every search
status: In Progress
assignee:
  - '@breferrari'
created_date: '2026-12-24T17:13:56Z'
updated_date: '2026-12-25T08:56:04Z'
field_updated_at:
  status: '2026-12-25T08:44:04.222Z'
  assignee: '2026-12-25T08:44:04.222Z'
  content: '2026-12-25T08:56:04.795Z'
labels:
  - decision
  - performance
milestone: m-0
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/264
type: task
ordinal: 10000
workflow_history:
  - at: '2026-12-24T17:13:58Z'
    status: To Do
  - at: '2026-12-25T08:44:04Z'
    from: To Do
    status: In Progress
  - at: '2026-12-25T08:56:04Z'
    checked: {ac: [2, 5]}
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
A fenced code block inside Markdown costs 32 to 60ms of parse for 24 lines, because `syntect` builds a fresh regex on every search while the fence is open. Split out of [#261](https://github.com/breferrari/vigia/issues/261) on 2026-08-22; the workspace still locks `syntect` 5.3.0 unpatched (`Cargo.lock`, no `[patch]` section in `Cargo.toml`). I9: "Steady-state frame time holds 60fps under continuous edits." Budget **< 16ms** p99.

## What happens

Measured on Linux (rustc 1.98.0, release, 24 content lines, parse only, best of five fully warm), 2026-08-22:

| fenced fixture | contains a pipe | before #261 | after #261 |
|---|---|---|---|
| ```` ```sh ```` | no | 9.64ms | 9.51ms |
| ```` ```sh ```` | yes | 32.82ms | 32.96ms |
| ```` ```rust ```` | no | 37.99ms | 37.52ms |
| ```` ```rust ```` | yes | 60.45ms | 60.45ms |

On Windows the same content measured **118.49ms** p50 as a whole shell frame. Over I9 on both platforms measured.

The cause, in `syntect` 5.3.0's `ParseState::search` (`syntect-5.3.0/src/parsing/parser.rs:463-468`, checked 2026-10-19):

```rust
let (regex, can_cache) = match (match_pat.has_captures, captures) {
    (true, Some(captures)) => {
        let (region, s) = captures;
        (&match_pat.regex_with_refs(region, s), false)
    }
    _ => (match_pat.regex(), true),
};
```

`regex_with_refs` substitutes the captures and calls `Regex::new`, which compiles lazily behind a `OnceCell`, so a never-compiled regex is built on every call. `can_cache = false` means the search result is not memoised either, so it repeats at every position of every line. A fence's closing pattern uses `\1` to match the opening fence length, so this fires for as long as the fence is open.

#261's guard does not reach it: the ratio before and after is 1.0 in every row. That guard is on Markdown's block-start lookahead (`guard_markdown_tables`, `xtask/src/main.rs:201`), and the block start is not consulted inside a fence. A pipe changes the absolute cost a great deal and the ratio not at all.

## Why it matters

A reader watching a Markdown file with a fenced block in view gets frames of 30 to 120ms, a visible stall on every tick that touches it. READMEs, specs and agent-written docs are full of fences.

## Constraints

- I9: **< 16ms** p99.
- Spec §6: `regex-fancy` keeps `syntect` pure Rust; oniguruma (`regex-onig`) would bring `cc` into the graph and cost musl-static and Windows tier-1.
- A change to a dependency is a spec §6 stack decision: a fork to publish and rebase, or an upstream patch to wait on.

## Done when

- A ruling in spec §6 on whether this stack takes a patched `syntect`, and by what mechanism (a published fork, a `[patch]` on a git revision, or waiting for an upstream release).
- If taken: `a_frame_over_fenced_markdown_holds_the_frame_budget` in `crates/vigia/tests/budgets.rs`, absolute tier, with a grammarless control arm, watched failing first at the numbers above, and passing under 16ms p99 on Linux, macOS and Windows. The highlighted op stream is byte-identical before and after over the repository's own Markdown, the way `crates/vigia-core/tests/coverage.rs::the_repositorys_own_markdown_parses_identically_under_the_guard` holds #261's rewrite.
- If declined: a line in §6 saying so, and a recorded number for what a reader watching a fenced block pays.
- Either way, the finding is reported upstream to `syntect`: the patch is small and the behaviour affects every consumer using `regex-fancy`.

## Background

**The patch already tried.** Memoising the compiled regex by its substituted pattern string is about 25 lines and took a 24-line ```` ```sh ```` block from 22.04ms to **3.15ms**, verified byte-identical across roughly 105k `(offset, ScopeStackOp)` pairs over nine real files.

**Why it was deferred rather than folded into #261.** It is a change to a dependency, so a §6 decision with a maintenance surface. #261 needed neither and shipped without it. What changed since that deferral was written is its justification: the handover recorded the `syntect` work as optional headroom, on Windows numbers where `codegen-units = 1` inflated fenced content by roughly 13x and the profile fix recovered most of it. On Linux there is no such inflation, so the numbers above are what the fenced case costs, and it is a breach rather than headroom.

**Two traps in the same layer.**

- `syntect` exposes no way to configure `fancy-regex`'s backtrack limit.
- When that limit is hit, `fancy-regex` returns `Err(BacktrackLimitExceeded)` and `syntect` maps it to a plain non-match, so catastrophic backtracking is silent: `parse_line` returns `Ok`, and the `Err`-to-`plain` fallback in `Side::spans` (`crates/vigia-core/src/highlight.rs:209`) never fires.

The fenced gate is deliberately not in #261's PR, because it cannot pass there.

Related: [#265](https://github.com/breferrari/vigia/issues/265) (the residual Markdown cost after #261), [#51](https://github.com/breferrari/vigia/issues/51) (forward-only highlighting).

**From the roadmap** (Phase 11 — off the paint): Stop syntect recompiling a fence's closing regex on every search **Ruled 2026-10-20, reader: vendored patch plus upstream; the build is Phase 11's** / A fenced code block costs 32 to 60ms of parse, and #261's guard does not reach it. **Moved to Phase 11, 2026-10-19**

**Comments on the issue**

*2026-10-20, breferrari:*

**Ruled by the reader, 2026-10-20: vendor the patch and send it upstream.** Same mechanism as `vendor/hayro-syntax`: a vendored `syntect` under `vendor/` with a `PATCHES.md` holding the memoisation diff (the compiled regex memoised by its substituted pattern string, about 25 lines), wired by `[patch.crates-io]`. Release binaries and Homebrew get the fast path. A `cargo install` build from crates.io keeps the upstream behaviour until `syntect` releases the fix, because a published crate can't carry a path patch. That cost is stated in spec §6 and the README's install notes, the way the PDF feature's is. The fix goes upstream as a PR in the reader's name. The vendored copy is deleted when an upstream release carries it.

Taken in Phase 11 as ordered. Done when, unchanged: `a_frame_over_fenced_markdown_holds_the_frame_budget` (absolute tier, a grammarless control arm, seen failing first, under 16ms p99 on all three OSes); a byte-identical op stream over the repository's own Markdown; the §6 ruling. The silent `BacktrackLimitExceeded` trap gets one line in the PR's known limits.

*2026-10-20, breferrari:*

The done-when list is split across two PRs:

- #726 carries the fork and two gates: `vigia-core/tests/fork.rs` parses every tracked Markdown file with the fork and with upstream syntect 5.3.0 and fails on any difference in the ops (the byte-identical op stream). `vigia-core/tests/budgets.rs::fenced_markdown_budget` re-highlights a 24-line fenced Rust block against I9's 16ms beside a grammarless control. Seen failing first on upstream: p99 85.7ms, attributed to work done. On the fork: 7.9ms p99 (Apple M1 Max, release, 2026-10-21).
- A later PR carries the frame-level `a_frame_over_fenced_markdown_budget` in `crates/vigia/tests/budgets.rs`, after the picture redesign that edits that file lands.

This issue stays open until the second one merges.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 fenced_frame_budget fails against upstream syntect 5.3.0 and passes under 16ms p99 on the reference machine
- [x] #2 In a debug run the fence rows are coloured, every frame parses the fence, and the control parses nothing
- [ ] #3 Spec §6 names the gate, its number and where the 16ms is judged
- [ ] #4 The PR states the fence frame's p99 on hosted Linux, macOS and Windows
- [x] #5 VIGIA-72 records the state of the fix upstream
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
The fork, the §6 ruling, the identical-parse test and the parse gates shipped in #726 and #1118. What is left is a gate on the whole frame.

1. `fenced_frame_budget` in `crates/vigia/tests/budgets.rs`: a shell frame over an edited 24-line Rust fence on an 80x24 pane, beside the same bytes with no grammar. The fence opens on line 0 of a file committed empty, so every diff row is fence.
2. The timed loop of `prose_frame` moves to `edited_frame`, shared by both gates.
3. Spec §6 names the gate and its number. The 16ms is judged on the reference machine; hosted runners take slack 3.
4. VIGIA-72 records trishume/syntect#736. Nothing is posted upstream.

Measured on a quiet machine: failing first against upstream syntect 5.3.0, passing on the fork, and one nightly dispatch for the three systems.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
The Description is older than the work it asks for. The fork, the §6 ruling, the identical-parse test (`fork.rs::fork_parses_as_upstream`) and the parse gates (`fenced_markdown_budget`, `fence_edit_budget`) shipped in #726 and #1118. What was left is the gate on the whole frame, and the upstream PR, which waits on the reader (VIGIA-72).

Deviation from the plan as approved: `prose_frame` returns a run rather than an `Option`, and both gates run four frames in a debug build. That lets a pull request check that the fence is coloured and parsed on every frame, which the old shape skipped. `ProseRun` is `EditedRun`, not `FrameRun`, since it names what was timed.
<!-- SECTION:NOTES:END -->

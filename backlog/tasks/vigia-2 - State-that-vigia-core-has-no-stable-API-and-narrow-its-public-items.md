---
id: VIGIA-2
title: State that vigia-core has no stable API, and narrow its public items
status: Done
assignee:
  - '@breferrari'
created_date: '2026-12-24T17:13:38Z'
updated_date: '2026-12-25T08:31:09Z'
field_updated_at:
  status: '2026-12-25T08:31:09.102Z'
  assignee: '2026-12-25T07:10:35.460Z'
  content: '2026-12-25T08:31:09.102Z'
labels:
  - process
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/685
type: task
ordinal: 2000
workflow_history:
  - at: '2026-12-24T17:13:39Z'
    status: To Do
  - at: '2026-12-25T07:10:35Z'
    from: To Do
    status: In Progress
  - at: '2026-12-25T08:31:09Z'
    from: In Progress
    status: Done
    checked: {ac: [1, 2, 3, 4, 5]}
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
`vigia-core` is published at 1.1.0 and reads as a library, but the reader ruled on #684 (2026-10-20, option C) that it is internal: no stable API, versioned with `vigia`, until an outside consumer appears. Nothing in the crate says so yet, and about 233 items are `pub`. Read at ee5b1a0.

## What happens

- The crates.io page and the `vigia-core` docs present a public API with no stability statement. A reader of either takes 1.x to mean SemVer applies.
- Many `pub` items exist because `vigia` uses them, and others only because the module tree made them `pub` by default.

## Why it matters

Without the statement, every Phase 13 refactor (#683's splits, #441, #515) is formally a breaking change to a published 1.x crate. With it, those refactors are free, and the promise matches what the project actually offers.

## Constraints

- The ruling, recorded in `backlog/decisions/` and spec §9 with its date: internal crate, no stable API, versioned and published with `vigia` because the registry needs it. It becomes a library (with `cargo-semver-checks` before every publish) only when an outside consumer appears, and that is a new ruling.
- The statement goes in `crates/vigia-core/src/lib.rs`'s crate docs, first paragraph, and in the `description` in `crates/vigia-core/Cargo.toml` (the crates.io page shows both).
- Narrow visibility: every `pub` item that `vigia` does not use becomes `pub(crate)` or narrower. Measure first: list the `pub` items, and list the ones `crates/vigia` and `xtask` reference.
- Items the tests, benches or `xtask` need but `vigia` does not get `#[doc(hidden)]` with a one-line reason, or move behind a `cfg`. They are not left `pub` silently.
- `#![deny(missing_docs)]` stays. Narrowing reduces what it covers, and it does not get loosened.
- No behaviour change. The full suite, the budgets and the mutation baseline are unchanged.
- Time-box ≤3h. Split the narrowing by module if it does not fit, and say so in the plan.

## Done when

- The crate docs and `description` carry the statement, and the ruling is recorded.
- The `pub` count before and after is in the PR, and every remaining `pub` item is used by `vigia` or is `#[doc(hidden)]` with a reason.
- `cargo doc -p vigia-core` shows only what `vigia` uses.

**From the roadmap** (Foundation, right after 1.2.0): State that vigia-core has no stable API, and narrow its public items **Follows #684** **Moved from Phase 13: with #683**

**Comments on the issue**

*2026-10-20, breferrari:*

Pull-forward, 2026-10-20: taken alongside #683 right after 1.2.0, ahead of Phase 11. See #683.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 Spec section 9 and a decision record state the ruling
- [x] #2 The crate docs and the description say there is no stable API, held by a test
- [x] #3 Every documented item is used by vigia or is in the signature of one that is
- [x] #4 The pub counts before and after are in the PR
- [x] #5 unreachable_pub is denied in vigia-core
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. Record the ruling of 2026-10-20 (#684, option C) in spec section 9 and `backlog/decisions/`, and replace the `FrameStats` paragraph of section 6 with it.
2. State it in the first paragraph of the `vigia-core` crate docs and in its `description`. `package.rs::no_stable_api` holds both.
3. Measure use with the compiler: mark every `pub` item deprecated in a scratch copy, then read which crate each warning comes from.
4. Make an item nothing outside the crate uses `pub(crate)` or narrower, and delete it when nothing uses it at all.
5. Put `#[doc(hidden)]` on an item only tests, benches, examples or `xtask` use. The crate docs give the reason once; the attributes stay bare.
6. Turn on `#![deny(unreachable_pub)]` in `vigia-core`.

Prior art: uv 0.14.0 (`crates/uv-git/README.md`) and Ruff 0.17.8 (`crates/ruff_linter/Cargo.toml`) publish internal crates and say so in the same two places. rustdoc 1.100.1 (`re-exports.md`): a hidden item is not shown through a re-export. cargo-semver-checks #578 treats a hidden item as outside the public API. rustc 1.100.1 `unreachable_pub` fires on `pub` items other crates cannot reach.

Out of scope: merging test seams, the public items of `vigia`, `cargo-semver-checks`.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Deviations, 2026-12-25:

- `FrameStats` stays in the docs with its `walks` field, and only its other fields are hidden. The plan said that no shell source reads the struct, and `pictures.rs` reads `walks`.
- `Breadths::is_empty` stays `pub` and hidden although nothing calls it. Clippy `len_without_is_empty` asks for it beside the public `len`.
- The attributes are used rather than a `cfg`: an integration test builds the library without `cfg(test)`, so a `cfg` would need a feature that the shell could also turn on.
- `Tick::dropped`, `Pass::stats` and two one-line helpers were deleted rather than narrowed, because narrowing left them with no use of their own.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
PR #1169. `vigia-core` says in its docs and its description that it has no stable API, and `package.rs::no_stable_api` holds both. Spec section 9 and decision-35 hold the ruling.

Measured with the compiler on macOS, with and without `pdf`: 697 `pub` items became 654, and 641 items in the docs became 482. `vigia` uses 472 of those, and the other 10 are types in their signatures.

3522 of 3522 tests passed. The core budgets passed 36 of 36: a real frame over 100 files took 2.9ms at p50 and 10.5ms at p99, of 16ms. Five of five mutants were killed, and `unreachable_pub` refused a sixth at compile time.
<!-- SECTION:FINAL_SUMMARY:END -->

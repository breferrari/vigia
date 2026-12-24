---
id: VIGIA-2
title: State that vigia-core has no stable API, and narrow its public items
status: To Do
assignee: []
created_date: '2026-12-24T17:13:38Z'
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

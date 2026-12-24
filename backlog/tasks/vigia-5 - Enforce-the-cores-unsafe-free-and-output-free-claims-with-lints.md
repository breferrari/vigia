---
id: VIGIA-5
title: Enforce the core's unsafe-free and output-free claims with lints
status: To Do
assignee: []
created_date: '2026-12-24T17:13:44Z'
labels:
  - process
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/682
type: task
ordinal: 5000
workflow_history:
  - at: '2026-12-24T17:13:46Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The workspace lint table covers documentation and nothing else, so the compiler never enforces the properties the code already keeps by convention. Found by a Rust standards review, 2026-10-20. Read at ee5b1a0: `[workspace.lints.clippy]` sets five documentation lints, and there is no `[workspace.lints.rust]` table.

## What happens

- `vigia-core` has no `unsafe` outside its tests (0 sites in `crates/vigia-core/src`), but nothing stops one being added. `#![forbid(unsafe_code)]` makes that a guarantee rather than an observation.
- In `crates/vigia`, `unsafe` is confined to FFI in `memory.rs`, `terminal.rs` and `signal.rs`. Nothing keeps it confined.
- `dbg!`, `todo!`, `unimplemented!` and stray `println!` in the core reach a commit unless a reviewer sees them.
- The rationale already in `Cargo.toml` (warn here, `-D warnings` in CI, so a new stable cannot redden `main` locally) still holds and is kept.

## Why it matters

Each of these is a property the project already claims (a core with no terminal I/O, `unsafe` only at the OS boundary). A lint turns the claim into a build failure, which is this repository's own standard for claims (SPEC §7's gates).

## Constraints

- `vigia-core`: `#![forbid(unsafe_code)]` in `lib.rs`.
- `vigia`: `unsafe_code = "deny"` at crate level, with `#[allow(unsafe_code)]` only on the three FFI modules, each with its `// SAFETY:` comments (already required by `undocumented_unsafe_blocks`).
- Workspace clippy: add `dbg_macro`, `todo`, `unimplemented` and `print_stdout`/`print_stderr` for the core, plus a measured pedantic subset:
  - Run `cargo clippy -- -W clippy::pedantic` once, count per lint, and take only those whose findings are real defects.
  - Record the count and the rejected lints with one reason each in `Cargo.toml`, as the existing comment does for `too_many_lines`.
  - Not pedantic wholesale: clippy's own README advises against it.
- `unwrap_used`/`expect_used` are measured the same way and decided from the count (non-test sites only). Not adopted blind.
- Every new finding is fixed in this PR, not `allow`ed in bulk.
- Time-box per #676. If the fixes exceed one pass, split by lint and say so.

## Done when

- The lint tables carry the above, CI is green under `-D warnings`, and the measured counts and rejections are recorded in `Cargo.toml`.

## Background

- Linebender's canonical lint set, a measured precedent: https://linebender.org/wiki/canonical-lints
- Clippy lint groups: https://doc.rust-lang.org/clippy/

**From the roadmap** (Foundation, right after 1.2.0): Enforce the core's unsafe-free and output-free claims with lints **Found by the standards review, 2026-10-20** **Moved from Phase 13**

**Comments on the issue**

*2026-12-13, breferrari:*

The core's lint has one exception now. The Windows half of #16 reads a file's change time with two `GetFileInformationByHandleEx` calls in `crates/vigia-core/src/frame/stat.rs`, on a handle `std` opens and closes. SPEC.md §6 names it, ruled by the reader on 2026-12-13.

So the core takes `unsafe_code = "deny"`, not `#![forbid(unsafe_code)]`: `forbid` cannot be overridden. `#[allow(unsafe_code)]` goes on the one function in that file that makes the call, which already carries a `// SAFETY:` comment listing each invariant. Everything else in the core stays free of `unsafe`.
<!-- SECTION:DESCRIPTION:END -->

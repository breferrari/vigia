---
id: VIGIA-5
title: Enforce the core's unsafe-free and output-free claims with lints
status: Done
assignee:
  - '@breferrari'
created_date: '2026-12-24T17:13:44Z'
updated_date: '2026-12-25T08:34:47Z'
field_updated_at:
  status: '2026-12-25T08:34:47.875Z'
  assignee: '2026-12-25T07:23:16.522Z'
  content: '2026-12-25T08:34:47.875Z'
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
  - at: '2026-12-25T07:10:45Z'
    from: To Do
    status: In Progress
  - at: '2026-12-25T08:34:47Z'
    from: In Progress
    status: Done
    checked: {ac: [1, 2, 3, 4]}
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

Each of these is a property the project already claims (a core with no terminal I/O, `unsafe` only at the OS boundary). A lint turns the claim into a build failure, which is this repository's own standard for claims (spec §7's gates).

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

The core's lint has one exception now. The Windows half of #16 reads a file's change time with two `GetFileInformationByHandleEx` calls in `crates/vigia-core/src/frame/stat.rs`, on a handle `std` opens and closes. Spec §6 names it, ruled by the reader on 2026-12-13.

So the core takes `unsafe_code = "deny"`, not `#![forbid(unsafe_code)]`: `forbid` cannot be overridden. `#[allow(unsafe_code)]` goes on the one function in that file that makes the call, which already carries a `// SAFETY:` comment listing each invariant. Everything else in the core stays free of `unsafe`.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 A print, dbg!, todo!, unimplemented! or unwrap in the core's shipped code fails clippy under denied warnings
- [x] #2 Clippy passes under denied warnings on macOS, Linux and Windows
- [x] #3 The measured counts and the rejected lints are recorded in backlog/decisions
- [x] #4 An unsafe block in either crate's src outside the seven named files fails the build
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
### What it rests on

- Spec §6: `vigia-core` has "**No terminal I/O, no ratatui**" and "**No `unsafe`, except one `unsafe fn` that reads a file's attributes on Windows and its two calls** (`frame/stat.rs`)". Ruled 2026-12-13, reader. Its reason, that stable `std` does not expose the change time, is stated in the `stat.rs` header; not re-checked, since this plan keeps the exemption.
- The task's comment of 2026-12-13, breferrari: the core takes `deny`, not `forbid`. It replaces the task's earlier `#![forbid(unsafe_code)]` line.
- The comment puts the exemption on "the one function". Two functions need it: `info`, and `read`, which holds the two calls the spec names.
- `Cargo.toml` above `[workspace.lints.clippy]`: `warn` locally, denied in CI by `CARGO_BUILD_WARNINGS: deny`. Kept.
- `crates/vigia/Cargo.toml`: this crate does not inherit the workspace table, so that it skips the C-FAILURE doc lints. Kept, so shared lints are written in both tables.
- Vigil, `memories/2026/12/2026-12-24 CI on the stable Rust toolchain can turn red on a Rust.md` and `memories/2026/09/2026-09-04 Raising a Rust MSRV turns on MSRV-gated clippy lints, so it.md`: a new stable can add findings. That argues for few lints. `projects/vigia/notes/2026-08-29-b9-reversed-...md` (#376): host clippy misses `cfg(windows)` code, so all three platforms were probed. No recorded decision on `unsafe_code` or a pedantic subset was found.

Against the approach: a lint can be exempted again in any file. The `unsafe_sites` test answers that.

### Prior art

| Question | Answer and source | Effect |
|---|---|---|
| Table or crate root for `unsafe` and print lints? | bat uses `#![deny(unsafe_code)]` in `src/lib.rs` and `src/bin/bat/main.rs` (v0.25.0). Linebender's set (Cargo.toml v9, lib.rs v5, https://linebender.org/wiki/canonical-lints) puts the print lints in `lib.rs`: "These lints shouldn't apply to examples." | Confirms crate roots |
| Case against the table? | Integration tests use `unsafe` for libc and Win32 calls (9 files) and print skip notes; `examples/timings.rs` prints. | Kills the table for these |
| Does `deny` cover an `unsafe fn` as well as a block? | Yes: `check_fn` reports a declared `unsafe` function (`compiler/rustc_lint/src/builtin.rs`, tag 1.100.0). | `info` and `on_ctrl` need the exemption |
| Pedantic as a group? | Clippy: "you may want to cherry-pick lints out of the pedantic group" (https://doc.rust-lang.org/stable/clippy/lints.html). Case against picking: ruff 0.9.0 enables the group and allows 14 lints beside it. Here one lint out of 47 with findings is worth taking, so the exceptions would outnumber the rule. | Confirms picking |
| Which precedents for `dbg_macro`, `todo`, `unimplemented`? | Linebender and cargo 0.86.0 take `dbg_macro`; bottom 0.10.2 denies `todo` and `unimplemented`. | Confirms |
| Does `#[expect(unsafe_code)]` misfire? | Searched rust-lang/rust issues for "expect unsafe_code unfulfilled": only the closed tracking issue 54503. Probed: clean on macOS and Windows, and an unused one is an error under CI's setting. | Confirms `expect` over `allow` |

### Premises

All *measured* on a scratch copy of 9fea5a8e, clippy 0.1.100, unless marked.

- `dbg_macro`, `todo`, `unimplemented`: 0 findings, all targets, macOS and Windows; 0 in lib and bins on Linux.
- Core prints: 0 in shipped code on all three. On Windows one `eprintln!` in a unit test (`stat.rs:145`), so the attribute is under `cfg_attr(not(test))`.
- `unwrap_used`: 0 in shipped `vigia-core` and `vigia` on all three. Adopted there.
- `expect_used`: 59 (11 core, 14 vigia, 34 xtask). Rejected: the messages state a condition already met, or stop a maintainer command or a test process. With `unwrap_used` on, every panic of this kind has to state its reason.
- `match_wildcard_for_single_variants`: 2 shipped, 1 in a test. Adopted: a new variant would silently take the `_` arm.
- The final attributes and tables pass `CARGO_BUILD_WARNINGS=deny cargo clippy --workspace --all-targets` on macOS. A planted violation of each adopted restriction lint, of `unsafe`, and an unused `expect` each failed it.
- Windows ran with the print attribute before the `not(test)` change. Linux ran on 1.99.1 (`--ignore-rust-version`), lib and bins only, because that is the toolchain with the target. Part 2 reruns Windows; CI covers Linux tests.

The pedantic counts and the reason for each rejected lint are in the decision record this branch adds.

### Checks on the record

No invariant changes and no budget is spent: lints do not reach the binary, and the three match arms compile to the same behaviour. The spec text stays true, so there is no spec edit.

### Promises you can diff

- `Cargo.toml` `[workspace.lints.clippy]`, and `crates/vigia/Cargo.toml` `[lints.clippy]`: add `dbg_macro`, `todo`, `unimplemented`, `match_wildcard_for_single_variants`, all `warn`. The counts and the rejected lints go in `backlog/decisions/`, by the plan approval of 2026-12-25.
- `crates/vigia-core/src/lib.rs`: `#![deny(unsafe_code)]` and `#![cfg_attr(not(test), warn(clippy::print_stdout, clippy::print_stderr, clippy::unwrap_used))]`.
- `crates/vigia/src/lib.rs` and `main.rs`: `#![deny(unsafe_code)]` and `#![cfg_attr(not(test), warn(clippy::unwrap_used))]`. No print lint: 12 shipped prints are the command line and the MCP server.
- `#[expect(unsafe_code, reason = "...")]` on 13 items: `stat.rs` 2, `memory.rs` 2, `limits.rs` 2, `process.rs` 1, `signal.rs` 3 (one a test), `terminal.rs` 2 (Windows test helpers), `pictures.rs` 1.
- Exhaustive arms: `git/filter.rs` `read_converted` (`ToGitOutcome::Process`), `render/overlay/notes_list.rs` `lead_words` (its guard tests for `Lead::Connect`), `vigia-core/tests/frame.rs` `lines_of` (`LineKind::Context`).
- One new test, `crates/vigia/tests/register.rs::unsafe_sites`: each crate root carries `deny(unsafe_code)`, and the files under `crates/*/src` that exempt it are exactly the seven above. Red today, since neither exists. The lints themselves are gated by CI's clippy step on three platforms.

Deviations from the task: item exemptions in six modules, not three module ones; `expect` in place of `allow`; `unsafe_code`, print and unwrap lints at the crate roots, not in a table, because a table also covers tests and examples.

Part 2 also runs clippy for Windows and `cargo clippy -p vigia -p vigia-core --all-targets --no-default-features`, which only the nightly run does.

Out of scope: `std::io::stdout().write` in the core, which the print lints do not see (0 uses of `io::stdout` or `io::stderr` in `vigia-core/src` today); `expect_used`; the vendored forks.

Size: about 110 lines in 16 files plus the task file. Label `release`, because `crates/*/src` changes. Title: `fix: deny unsafe code and debug output at build time`. Review: `frame/stat.rs` and `git/filter.rs` are core areas, and the diff is over 3 files, so the full sequence.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Deviation: the unsafe_code exemption is on each function that needs it, in six modules of vigia, not on three modules. limits.rs, process.rs and pictures.rs hold unsafe too, spec section 6 names each, and a function is a narrower exemption than a module. Approved 2026-12-25, session.

Deviation: expect in place of allow, so an exemption nothing needs any more fails the build.

Deviation: unsafe_code, the print lints and unwrap_used are set at the crate roots, not in a lint table, because a table also covers tests and examples, which use all of them.

Deviation: the counts and rejections are in backlog/decisions, not in Cargo.toml, to keep the manifest short. Ruled 2026-12-25, session.

Deviation: unsafe_sites is in register.rs, not package.rs, because the source walk it needs is there. lead_words tests for Lead::Connect in place of a named arm, because the arm could not run.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
PR 1174, code at a6777af6. unsafe_code is denied in vigia-core and vigia, with 13 functions in 7 files exempt; the core's shipped code cannot use the print macros; unwrap is refused in the shipped code of both; dbg, todo, unimplemented and match_wildcard_for_single_variants are in both lint tables. Evidence: register.rs::unsafe_sites seen red then green. CI run 51752131005 green on Linux, macOS and Windows, clippy on all targets included. Locally 3521 of 3522 tests passed; vigia-core::fork timed out under load and passed alone in 113 s. Doctests green. Mutation: 10 of 10 caught, 2 of them as compile errors. Known limit: a direct write to std::io::stdout() in the core is not seen; there are none today.
<!-- SECTION:FINAL_SUMMARY:END -->

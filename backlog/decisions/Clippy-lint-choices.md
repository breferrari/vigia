---
updated_date: '2026-12-25T07:42:21Z'
title: Clippy lint choices
id: decision-36
date: '2026-12-25T07:17:24Z'
status: accepted
---
## Context

<!-- SECTION:CONTEXT:BEGIN -->
The lint tables covered documentation only. Every pedantic lint, `unwrap_used` and `expect_used` were counted on commit 9fea5a8e with clippy 0.1.100 on macOS: `cargo clippy --workspace --lib --bins -- -W clippy::pedantic -W clippy::unwrap_used -W clippy::expect_used`. The lints taken were then set in the source and run with `cargo clippy --all-targets` on macOS and for Windows, and on library and binary code for Linux. A lint is taken when its findings are real defects, or when it has none and holds a claim the code makes. Clippy's own book advises picking lints from the pedantic group over enabling it whole.
<!-- SECTION:CONTEXT:END -->

## Decision

<!-- SECTION:DECISION:BEGIN -->
Ruled 2026-12-25, session. User-facing: the build refuses `unsafe` code outside the functions that name it, and leftover debug output.

Taken: `match_wildcard_for_single_variants` (2 findings in shipped code, 1 in a test), because a new variant would take the `_` arm in silence. `unwrap_used` (0 findings in `vigia-core` and `vigia` on the three platforms), for shipped code only, so each panic of this kind states its reason. `dbg_macro`, `todo` and `unimplemented` (0 findings). `print_stdout` and `print_stderr` for the core's shipped code only (0 findings there, and one skip note in a unit test on Windows).
<!-- SECTION:DECISION:END -->

## Consequences

<!-- SECTION:CONSEQUENCES:BEGIN -->
A lint is added here only with its count and its findings read. The print lints see the macros, not a direct write to `std::io::stdout()`.
<!-- SECTION:CONSEQUENCES:END -->

## Alternatives

<!-- SECTION:ALTERNATIVES:BEGIN -->
`expect_used` is rejected: 59 findings, 11 in `vigia-core`, 14 in `vigia` and 34 in `xtask`. In `vigia-core`, and in 6 of the 14 in `vigia`, the message states a condition the code has already met. The other 8 in `vigia` are entry points for a test's child process, and `xtask` is maintainer commands, where a failure should stop the run.

`unsafe_code` in a lint table is rejected: a table also covers integration tests, and 9 of their files use `unsafe`.

| Rejected lints (core/vigia/xtask) | Reason |
|---|---|
| `must_use_candidate` 72/132/0, `return_self_not_must_use` 0/3/0, `missing_errors_doc` 0/14/0, `missing_panics_doc` 0/1/0 | API shape for outside callers, not a defect |
| `cast_possible_truncation` 23/105/14, `cast_sign_loss` 4/21/2, `cast_precision_loss` 5/31/1, `cast_possible_wrap` 0/10/0, `cast_lossless` 0/3/1 | Casts of a bounded value: a terminal width, a clamped float, a C size. Each line was read and none looked wrong; not proved site by site |
| `too_many_lines` 8/16/1, `similar_names` 11/24/0, `many_single_char_names` 0/4/2, `struct_field_names` 1/0/0, `struct_excessive_bools` 3/12/0 | Length and naming, which are not defects |
| `single_match_else` 9/3/0, `map_unwrap_or` 5/12/0, `redundant_closure_for_method_calls` 5/3/2, `match_same_arms` 2/11/0, `items_after_statements` 2/2/0, `elidable_lifetime_names` 2/0/0, `manual_is_variant_and` 1/0/0, `implicit_clone` 1/0/0, `if_not_else` 1/1/0, `explicit_iter_loop` 1/2/1, `default_trait_access` 1/0/0, `needless_raw_string_hashes` 0/5/0, `semicolon_if_nothing_returned` 0/4/0, `wildcard_imports` 0/2/0, `match_bool` 0/2/0, `manual_let_else` 0/2/0, `duration_suboptimal_units` 0/2/0, `unnested_or_patterns` 0/1/0, `needless_for_each` 0/1/0, `inconsistent_struct_constructor` 0/1/0, `ref_option` 0/1/0 | Spelling: the same program written another way |
| `needless_pass_by_value` 1/9/1, `trivially_copy_pass_by_ref` 4/6/1, `large_types_passed_by_value` 0/3/0, `format_push_string` 0/1/0, `format_collect` 0/0/4, `assigning_clones` 0/1/0 | A small copy or allocation; the budgets measure cost |
| `option_option` 4/1/0 | `Option<Option<T>>` says not read yet against read and absent, on purpose |
| `unused_self` 3/2/0 | A method kept beside its siblings; no wrong result |
| `float_cmp` 0/1/0 | One site, an exact whole-number compare of a kernel's length |
| `unchecked_time_subtraction` 0/1/0 | One site, an Instant plus the longer of two constants minus the shorter |
| `unnecessary_wraps` 0/1/0 | One shipped finding (`App::owed_from`, harmless). The others are the Windows twin of a Unix signature (`Tty::open`) and 7 test helpers that return the type under test |
<!-- SECTION:ALTERNATIVES:END -->


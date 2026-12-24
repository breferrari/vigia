---
id: VIGIA-6
title: Fuzz every decoder and parser that reads repository content
status: To Do
assignee: []
created_date: '2026-12-24T17:13:47Z'
labels:
  - process
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/677
type: task
ordinal: 6000
workflow_history:
  - at: '2026-12-24T17:13:48Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
vigia decodes files and messages that a repository or another process controls, and no input to that code has ever been generated rather than chosen. Found by a Rust standards review, 2026-10-20. Read in the code at ee5b1a0. There is no `fuzz/` directory and no fuzz target in the workspace.

## What happens

- Any repository the reader opens can put hostile bytes in front of these, with no step in between:
  - the picture worker's decode, behind vigia's own limits: the admit-first growth path, the 256 MiB decode limit, and the predictor undone in place (#638)
  - the PDF path through the vendored `hayro-syntax` patch (`vendor/hayro-syntax/PATCHES.md`; `crates/vigia/src/pictures/pdf.rs`, `walk`, `page_roots`, `image_size`)
  - `picture::svg_side`, `picture::pdf_side`, `picture::lfs_pointer`, `picture::lfs_oid` and `picture::root_attributes` (`crates/vigia-core/src/picture.rs`)
- Another process controls the note wire's JSON-RPC (`crates/vigia/src/mcp.rs`) and the terminal's replies to vigia's queries (`crates/vigia/src/terminal.rs`, `attributes_in` and the query parsers).
- Every test of these feeds bytes someone wrote by hand. The limit code is exactly what a crafted file targets, and it is vigia's own code, not the upstream crates'.

## Why it matters

A panic outside the picture worker's catch ends the process (the hook aborts, #645). An allocation the limits missed costs the reader's memory. Both have already been found by review in this code, not by a generator (#662's three decoders that grew before checking). A fuzzer is the tool that finds the next one.

## Constraints

- Pure Rust stays (SPEC.md §6). cargo-fuzz needs nightly and a C++ compiler for libFuzzer on the *fuzzing* machine, but neither enters the shipped graph. The `no C toolchain` job keeps walking `-e normal,build` and must stay green. Name this in SPEC §6 as a dev-only tool, as `criterion` is.
- Each target calls a function at the boundary with `&[u8]`. Expose what it needs through a `#[doc(hidden)]` or `cfg(fuzzing)` seam, not by making internals public.
- Time-bounded per #676: a PR job runs each target for a fixed short time (measured, about 60s a target), and a scheduled job runs longer next to `soak.yml`. Neither runs unbounded.
- A crash found becomes a regression test in the normal suite, with the input under `crates/*/tests/fixtures/fuzz/`.

## Done when

- `fuzz/` holds targets for the picture decode with limits, the PDF path, SVG sizing, LFS pointer and oid, root attributes, the note wire's request parse, and the terminal reply parsers.
- Each starts from a seed corpus built from the existing fixtures and the scene bed.
- CI runs every target for its measured time on PRs that touch the code under it. A scheduled workflow runs them longer and uploads any crash as an artifact.
- CONTRIBUTING says how to run one locally.
- The first scheduled run's findings are fixed or filed.

## Background

- cargo-fuzz: https://github.com/rust-fuzz/cargo-fuzz
- image-rs keeps per-format fuzz targets for the same reason: https://github.com/image-rs/image

**From the roadmap** (Foundation, right after 1.2.0): Fuzz every decoder and parser that reads repository content **Found by the standards review, 2026-10-20; first in this phase** **Moved from Phase 12: two pull requests**
<!-- SECTION:DESCRIPTION:END -->

---
id: VIGIA-6
title: Fuzz every decoder and parser that reads repository content
status: Done
assignee:
  - '@breferrari'
created_date: '2026-12-24T17:13:47Z'
updated_date: '2026-12-25T11:31:51Z'
field_updated_at:
  status: '2026-12-25T11:31:51.738Z'
  assignee: '2026-12-25T07:13:33.168Z'
  content: '2026-12-25T11:31:51.738Z'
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
  - at: '2026-12-25T07:13:33Z'
    from: To Do
    status: In Progress
  - at: '2026-12-25T08:45:03Z'
    checked: {ac: [1]}
  - at: '2026-12-25T08:45:04Z'
    checked: {ac: [2]}
  - at: '2026-12-25T08:45:06Z'
    checked: {ac: [4]}
  - at: '2026-12-25T08:45:07Z'
    checked: {ac: [5]}
  - at: '2026-12-25T08:45:08Z'
    checked: {ac: [6]}
  - at: '2026-12-25T11:31:51Z'
    from: In Progress
    status: Done
    checked: {ac: [3, 7]}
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

- Pure Rust stays (spec §6). cargo-fuzz needs nightly and a C++ compiler for libFuzzer on the *fuzzing* machine, but neither enters the shipped graph. The `no C toolchain` job keeps walking `-e normal,build` and must stay green. Name this in spec §6 as a dev-only tool, as `criterion` is.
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

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 A raster picture whose RGBA pixels pass 512 MiB is refused before its pixels are decoded
- [x] #2 Every target in fuzz/ builds and runs on Linux CI, from a seed corpus
- [x] #3 The pull request job runs every target for its set time, and that time and the job's wall time are in the pull request
- [x] #4 A weekly workflow runs the targets longer and uploads any crash
- [x] #5 The normal suite replays the fixtures under crates/*/tests/fixtures/fuzz
- [x] #6 Spec section 6 and CONTRIBUTING name the tool and how to run it
- [x] #7 Findings of the runs on the branch are fixed or filed before the merge; the long run is dispatched after it and its findings are filed as tasks
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
Approved 2026-12-25 in two pull requests: the decode limit first, then the fuzz crate, script and workflow.

## Already found while planning

**A 261 KB grey PNG makes the pane allocate 1 GiB.** Spec §11.1: "an image may decode to 512 MiB a side". `decode` (`crates/vigia/src/pictures.rs`) gives `image` a 512 MiB limit, which holds for the decoder's own buffer. `into_rgba8()` then runs outside it. A 16384x16384 8-bit grey image decodes to 256 MiB, inside the limit, and becomes 1 GiB of RGBA.

- *Measured* with a probe that repeats `decode`'s limits and conversion: libFuzzer with `-malloc_limit_mb=600` stopped at `malloc(1073741824)`.
- `decodable()` already states the right rule (4 bytes a pixel within `MAX_ALLOC`), and embedded SVG images and PDF images pass through it. The raster path does not call it.
- Fix in this PR: `decode` refuses when `decodable(decoder.dimensions())` is false. The code is wrong and the spec is right.
- Visible effect: a grey, grey-alpha or RGB image above 134 megapixels keeps its size line and no longer draws. RGBA ones of that size are refused today.

## What it rests on

- Spec §6, purity: "Any dependency pulling `cc`, `cmake` or `bindgen` breaks static Linux builds and Windows tier-1" (constitution, Principles, 4). It speaks of shipped targets. `criterion` already brings `cc` through a dev edge (§7), and `deny.toml` excludes dev.
- Spec §11.1 and `backlog/decisions/645-decoder-panic.md` (reader, 2026-10-19): a picture's panic is caught, every other panic ends the process.
- Spec §6 on `hayro-syntax`: a PDF decodes within 256 MiB on a builder, 32 MiB when light, 16 MiB on the frame path.
- #676: every test, job and mutation run is bounded in time.
- vigil, by search result: `projects/vigia/notes/2026-10-19-a-decoder-panic-no-longer-closes-the-pane-645.md`, `2026-10-20-638-pdf-panels-a-decode-limit-patched-into-hayro-syntax-pdfs.md`, `2026-10-20-bound-every-test-ci-job-and-mutation-run-in-time-676.md`. `recall fuzz` holds nothing about fuzzing vigia. No recorded decision against it.

Against the approach, and why it goes on:

- It needs nightly and a C++ compiler on the fuzzing machine. Kept out by a separate workspace.
- An instrumented build is slow: 1166 CPU seconds in the probe, on a machine at load 130. Kept to PRs that touch these files, and to a weekly run.

## Prior art

1. **What does cargo-fuzz need, at the version used?** [README at 0.13.2](https://github.com/rust-fuzz/cargo-fuzz/blob/0.13.2/README.md): "this only works on x86-64 and Aarch64, and only on Unix-like operating systems (not Windows). This also needs a nightly compiler", and "a C++ compiler with C++11 support". 0.13.2 is what is installed here. Its [rustc_version.rs](https://github.com/rust-fuzz/cargo-fuzz/blob/0.13.2/src/rustc_version.rs) still has a placeholder for stable sanitizers, and stable 1.100 refused `-Zsanitizer` in the probe. *Confirms*: Linux job, dated nightly.
2. **Member of the workspace, or its own?** The same README allows both. *Against membership*: `cargo clippy --all-targets` and `nextest --workspace` would build libFuzzer's C++ on Windows, and `cargo deny --exclude-dev check bans` would see `cc` on a normal edge. *Kills* membership. *Against its own workspace*: a second lock can drift from what ships. *Changes the plan*: the script copies the root `Cargo.lock` over `fuzz/Cargo.lock` before a build. In the probe cargo kept every locked version and added only `libfuzzer-sys` 0.4.13, `arbitrary` 1.5.0 and `jobserver` 0.1.36.
3. **Does a caught panic count as a crash?** Yes by default. [libfuzzer `initialize`](https://github.com/rust-fuzz/libfuzzer/blob/main/src/lib.rs) installs a hook that aborts before unwinding, and [libfuzzer#85](https://github.com/rust-fuzz/libfuzzer/issues/85), open since 2021, reports exactly this. Left alone, every contained upstream panic would stop the run. *Changes the plan*: the hook rule below.
4. **How is an allocation past the limits seen?** [LLVM 20.1.0 FuzzerFlags.def](https://github.com/llvm/llvm-project/blob/llvmorg-20.1.0/compiler-rt/lib/fuzzer/FuzzerFlags.def): `malloc_limit_mb` exits "if the target tries to allocate this number of Mb with one malloc call"; `rss_limit_mb` defaults to 2048 and `timeout` to 1200 s. *Changes the plan*: each target sets all three. *Against*: [cargo-fuzz#270](https://github.com/rust-fuzz/cargo-fuzz/issues/270), open, is an out-of-memory report whose cause I did not read, so the RSS limit is a backstop and the single-allocation limit is the check.
5. **What do dependencies do under `cfg(fuzzing)`?** Read in source: `png` 0.18.1 (`CHECKSUM_DISABLED`), `fdeflate` 0.3.7 and `miniz_oxide` 0.8.9 skip checksums. This helps the fuzzer. *Against*: an input can crash only there. *Changes the plan*: an input becomes a fixture only after it fails in a normal build.
6. **How does image-rs do it?** [fuzz/fuzzers](https://github.com/image-rs/image/tree/e70e9fe5073f4b298a33b72993847241a8eaaca6/fuzz/fuzzers) has a script per format, and its `rust.yml` only runs `cargo fuzz check`. *Confirms* one `raster` target here: the formats are fuzzed upstream, the limits around them are ours. *Against*: nine formats share 60 s, so the weekly run and its kept corpus carry the depth.
7. **Short on a PR, long on a schedule?** [ClusterFuzzLite](https://github.com/google/clusterfuzzlite/blob/main/docs/running_clusterfuzzlite.md) names the two modes: code change (10 minutes by default) and batch, which "will develop a corpus that can be used by code change fuzzing". *Confirms* the shape. ClusterFuzzLite itself is not taken: it adds a Docker build for what one script does.

## Premises

| Premise | How it could be false | Answer |
|---|---|---|
| vigia builds under cargo-fuzz with ASan | an unsafe or SIMD dependency refuses it | *measured*: nightly 1.102 (2026-12-14), aarch64 macOS, three targets built and ran |
| It builds on x86_64 Linux | a platform-only failure | not probed; the first push of the draft PR proves it, before anything else depends on it |
| Our hook can sit over libFuzzer's | `initialize` runs after `init:` | *read* (`initialize`, then `$init`) and *measured*: a panic in `vigia_core::caught` went on, one outside it stopped the run |
| A panic's file tells our code from a dependency's | paths are remapped | *measured*: `.../crates/vigia-core/src/catch.rs` |
| `fuzzing` is a known cfg | rustc warns, and CI denies warnings | *measured*: it warns. The seams use no `cfg(fuzzing)` |
| A whole picture build runs on the calling thread | it needs the pool | *read*: `build(job, inks, encode, leave)` is a plain function, and `pool.rs` tests make a `Leave` by hand |
| The wire can be driven without a process | `handle` is private | *read*: `Server::open` and `Server::handle(&str)` are public |
| There is room for a build cache | the cache is full | *checked*: 10.66 GB used across 19 caches, so no build cache is saved. Only the corpus is, a few MB |

## Checks on the record

- "Pure Rust, no C toolchain": the shipped graph does not change. `fuzz/` is outside the workspace, so `Cargo.lock`, `deny.toml` and the nightly walk never see it.
- "Do not add a dependency that the spec does not name": `libfuzzer-sys` and `cargo-fuzz` go into §6 in their own commit, first.
- No refusal of fuzzing in the spec or `backlog/decisions/`: the only other mention is #645, which cites the rust-fuzz trophy case.
- No frame-path budget is touched. The added `decodable` check is two comparisons, on a builder.

## What gets built

### What stops a run

Shared by the targets, in `fuzz/src/lib.rs`:

- a panic outside a catch, from any crate
- a panic inside a catch when its file is under `crates/vigia`: it is our defect even though it is contained
- a single allocation past the target's limit, RSS past its limit, or one input past the timeout
- ASan reports

A contained panic from a dependency is let through, as in the pane.

### Targets, in `fuzz/fuzz_targets/`

| Target | Drives |
|---|---|
| `raster` | header read, then the whole build of an added image, nine formats; TGA by name when no signature matches |
| `svg` | sizing, then the whole build: nesting, visits, price, render |
| `svg_size` | `svg_side`, and `root_attributes` under it |
| `pdf` | `pdf_side`, then the build against a fixed old side, so `walk`, `page_roots` and `image_size` run |
| `lfs` | `lfs_oid`, `lfs_pointer`; an accepted pointer written back by `lfs_pointer_text` reads the same |
| `wire` | lines into one `Server` over a scratch repository and state folder, and each line as a hook payload |
| `terminal` | `background_of`, `colours_of`, `attributes_in`, `answered`, and ratatui-image's reply `Parser`, which is public |

`svg` goes past the list in "Done when". The title says every decoder, and nesting, visits and price are vigia's own code.

### Files

- `specs/006-architecture/spec.md`: `cargo-fuzz` and `libfuzzer-sys` as development tools. `specs/007-testing/spec.md`: what stops a run, and the two run lengths. Own commit.
- `fuzz/Cargo.toml`, with its own `[workspace]`; `fuzz/src/lib.rs`; seven targets; `fuzz/.gitignore` for lock, corpus, artifacts and target.
- `crates/vigia-core/src/fuzz.rs`, `#[doc(hidden)] pub mod fuzz`: `side(path: &str, bytes: &[u8]) -> Option<ImageSide>`, `pointer(bytes: &[u8]) -> Option<(String, u64)>`.
- `crates/vigia/src/fuzz.rs`, `#[doc(hidden)] pub mod fuzz`: `picture(name: &str, before: Option<&[u8]>, after: &[u8]) -> bool`, `reply(bytes: &[u8])`. `picture` writes a scratch file and runs the production `build`, so no production path is reshaped. Hidden public functions follow `panic_next` and `decodes_off_worker`.
- `crates/vigia/src/pictures.rs`: the `decodable` check, and visibility for the seam. `crates/vigia/src/lib.rs`, `crates/vigia-core/src/lib.rs`: the module lines. `crates/vigia/src/terminal.rs`: visibility, and one more entry in its `SOURCES` list.
- `xtask/src/bin/seeds.rs`: writes `fuzz/corpus/<target>/` from `scene.rs` and `support/assets.rs`, plus wire messages and terminal replies taken from the existing tests.
- `.github/scripts/fuzz.sh <target|all> <seconds>`: copies the lock, writes seeds, builds, runs with each target's limits, goes on after a crash and fails at the end. Local use and CI use the same script. The nightly date is pinned here.
- `.github/workflows/fuzz.yml`: `pull_request` with `paths:` on the code under the targets, `vendor/hayro*`, `Cargo.lock` and `fuzz/`, skipped on drafts; weekly `schedule`; `workflow_dispatch` with seconds. One job, so one build. It uploads `fuzz/artifacts`, keeps the corpus in the cache and saves it only from `main`, and has `timeout-minutes`.
- `CONTRIBUTING.md`: how to run a target, how to replay a crash, what a red job means.
- `crates/vigia/tests/fixtures/fuzz/raster/`: a grey PNG over the limit, about 130 KB.

### Tests

- `crates/vigia/tests/fuzz.rs::fuzz_fixtures_replay`: every fixture runs through its target's function in the normal suite without a panic, and at least one was read.
- `crates/vigia/tests/fuzz.rs::seams_reach_the_build`: a good PNG, SVG and PDF each draw, so no target fuzzes an early return.
- `crates/vigia/src/pictures.rs::grey_over_limit_refused`: a grey PNG whose RGBA passes 512 MiB does not decode; one inside does. Written first and seen red.
- `crates/vigia-core/src/fuzz.rs::pointer_round_trips`.
- `xtask` `seeds_for_every_target`: each `[[bin]]` of `fuzz/Cargo.toml` gets at least one seed.
- `crates/vigia/tests/package.rs::fuzz_workflow_covers`: every path the workflow filters on exists, every target has limits in the script, and the workspace does not include `fuzz`.
- By hand, recorded in the PR: a planted panic in `root_attributes` and a removed `decodable` call are each found by their target.

### Criteria for the task

1. Seven targets build and run on Linux CI.
2. Each starts from seeds.
3. The PR job runs every target for its set time; that time and the job's wall time are in the PR.
4. The weekly run uploads crashes.
5. The normal suite replays the fixtures.
6. §6 and CONTRIBUTING name the tool.
7. The grey PNG is refused.
8. Findings of the runs on the PR branch are fixed or filed. The first long run after the merge is dispatched and triaged by this pass.

## Measurements

None is needed from this machine. Two numbers come from the draft PR's runner: the cold build time, which sets `timeout-minutes`, and coverage against time in libFuzzer's log, which decides between 60 s a target and another figure. The PR branch forces one run while it is a draft for this. If the build takes more than 15 minutes there, the job drops `svg_size` into `svg` and I report it before changing anything else.

## Findings policy

A defect in vigia's code or the `hayro-syntax` patch that takes under about 30 minutes is fixed here with a fixture. A larger one becomes a task. A dependency's contained panic is not a finding. One that escapes the catch, or allocates past the limits, is ours to contain, and goes through §6's four checks before anything is said upstream.

## Out of scope

Windows and macOS fuzz jobs, OSS-Fuzz, structure-aware mutation, the diff and highlight engines (`proptest` covers the diff), config and theme files, and the mask between two rasters.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Deviation, first pull request: the check also bounds the pixels as stored. Review found that ImageReader::into_decoder never reserves them, so a 16-bit RGBA picture of 16384 by 8192 took 1 GiB before its conversion. Same defect, same limit.

Second pull request, changed from the plan. Each target's body is shared with the replay test, so a fixture runs what the target ran. The picture targets run the pool's own step on a builder's stack. The PDF target draws the input against itself and against a fixed two-page document. Under a fuzz run an SVG or a PDF page is rendered at 128 pixels, not 1024: a PDF ran less than one input a second at 1024. The corpus is kept as an artifact of the last run on main, because the repository's caches are over their limit. Findings on the branch: one, a PDF that passed 30 seconds. It is the scene's dense page of 40 MB of content, and takes 0.33 seconds a draw in a release build, inside its budget. That seed is dropped and a PDF gets 120 seconds.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Merged in two pull requests on 2026-12-25: #1172 (d20f6876) refuses a picture that decodes past 512 MiB, and #1176 (38015e9d) adds seven fuzz targets, their script, their workflow and the replay test. On #1176 each target ran for 60 seconds and the job took 11 minutes; 481 tests passed locally and CI was green. The first long run on main (51762659524) gave each target an hour and was green: 37.3 million inputs, no finding, so nothing was filed. The one finding on the branch was a slow seed inside its budget. Not fuzzed: note files, session files and the hook transcript.
<!-- SECTION:FINAL_SUMMARY:END -->

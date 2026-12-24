---
id: VIGIA-76
title: Build crates.io installs with the release profile
status: To Do
assignee: []
created_date: '2026-12-24T17:16:44Z'
labels:
  - release
milestone: m-3
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/918
type: task
ordinal: 76000
workflow_history:
  - at: '2026-12-24T17:16:47Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
`cargo install vigia` builds without the release profile the project sets. The release archives and the Homebrew formula are built inside the workspace and are not affected.

**Why.** Cargo reads `[profile]` only from the root manifest: "Cargo only looks at the profile settings in the `Cargo.toml` manifest at the root of the workspace" ([Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html)). The project's `[profile.release]` (`lto = "thin"`, `codegen-units = 2`, `panic = "unwind"`) sits in the workspace's `Cargo.toml`. The published `vigia` crate is built as its own root when installed, and its packaged `Cargo.toml` has no `[profile]` section, so it builds with cargo's defaults: `lto = false`, `codegen-units = 16`.

**Measured on macOS (aarch64), Rust 1.100.1, the current `main` packaged with `cargo package --workspace` and built unpacked outside the checkout:**

| Build | Bytes |
|---|---|
| Unpacked crate, as published (cargo's default release profile) | 32,101,888 |
| Unpacked crate, with the workspace's `[profile.release]` added to its manifest | 28,952,880 |
| Workspace `cargo build --release -p vigia` | 28,722,720 |

Adding the profile to the packaged manifest brings the installed binary to within 1% of the workspace build. That shows the installed crate's own manifest is the one cargo reads. Installs from crates.io of 1.3.0 (32 MB) and 1.2.3 (30 MB) show the same gap, so it is not new.

**Speed is not measured yet.** Every frame and startup budget is measured on the workspace build. Thin LTO and two codegen units change code generation on the diff path, and that is the part a crates.io install would feel. The comparison wanted is the same benchmarks run twice: once with the workspace profile, and once with cargo's defaults (`CARGO_PROFILE_RELEASE_LTO=false`, `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`). Whether to fix this depends on that number.

**Also stale.** The release checklist and SPEC still record the release binary as 6,102,528 bytes, from 2026-08-19. Today's workspace build is 28.7 MB.

**Possible fix**, once the speed number is known: repeat the release profile in `crates/vigia/Cargo.toml`, with a test that the packaged manifest carries it. Unverified: that `cargo package` keeps a member's `[profile]`. Inside the workspace, cargo ignores it with a warning.

**From the roadmap** (Phase 14 — the instruments): Build crates.io installs with the release profile

**Comments on the issue**

*2026-12-14, breferrari:*

**Speed, measured.** One `ubuntu-latest` runner built both profiles from the same commit, then ran three interleaved rounds: the workspace profile, then cargo's defaults (`lto = false`, `codegen-units = 16`), repeated three times. Each round ran the `engine` bench and the frame budget tests, which print each frame's p50. Each figure below is the median of the three rounds, with the lowest and highest round in brackets.

| Case | Workspace profile | Cargo defaults | Change |
|---|---|---|---|
| `engine/diff_one_file` | 292.8 µs [290.8–298.4] | 309.8 µs [309.7–311.4] | +5.8% |
| `engine/diff_every_file` | 29.65 ms [28.90–30.00] | 31.53 ms [30.86–32.23] | +6.3% |
| `engine/enumerate` | 567.4 µs [561.9–587.8] | 606.6 µs [605.7–637.9] | +6.9% |
| `engine/open_and_first_paint` | 1.181 ms [1.132–1.186] | 1.232 ms [1.212–1.265] | +4.3% |
| Frame full of notes, p50 | 8.91 ms [8.19–9.61] | 9.32 ms [8.51–9.62] | +4.7% |
| Frame over Markdown prose, p50 | 1.877 ms [1.784–1.982] | 1.955 ms [1.865–1.982] | +4.1% |
| Scroll down through wide lines, p50 | 740.9 µs [720.9–748.2] | 750.5 µs [749.5–765.2] | +1.3% |
| Scroll back through wide lines, p50 | 54.5 µs [53.8–55.2] | 58.5 µs [57.4–60.8] | +7.4% |

On the diff path, the default profile is 4 to 7% slower. The ranges do not overlap for any `engine` case. On frames it is 1 to 9% slower, and the heavy frames overlap in their ranges. Every frame stays inside its budget either way: the heaviest p50 is 9.3 ms against 16 ms. So a `cargo install` binary is about 12% larger and about 5% slower than the release archives, and no budget is at risk.

*2026-12-15, breferrari:*

Parked: not built now, and left open.

**What was checked**

- `cargo package` keeps a member's `[profile]`. A member of a small workspace, packaged with cargo 1.100.1, unpacked and built on its own, was compiled with `-C lto=thin -C codegen-units=2`.
- Cargo's maintainers know the gap: a published member loses its workspace's profile, and duplicating the profile is the workaround ([rust-lang/cargo#8264](https://github.com/rust-lang/cargo/issues/8264), open since 2020).

**The two routes, and what each costs**

1. Repeat the profile in `crates/vigia/Cargo.toml`. Cargo then prints "profiles for the non root package will be ignored", three lines, on cargo commands in this repository. A cargo maintainer says in #8264 that it cannot be silenced.
2. Copy the profile into the manifest just before `cargo publish`. No warning, but the publish step, the one step that cannot be undone, would need `--allow-dirty`, and the published manifest would not match the tag.

**What an install would pay to build it.** Two clean builds of each profile, interleaved, on macOS aarch64 with the machine loaded, so the wall times are left out:

| | Workspace profile | Cargo defaults |
|---|---|---|
| Peak memory of the largest process | 1.33 to 1.39 GB | 0.95 GB |
| CPU time (user) | 485 to 522 s | 585 to 602 s |
| Binary | 29,439,424 bytes | 33,105,040 bytes |

**Why not now.** A warning on every command teaches people to ignore warnings, and the gain is about 12% of size and 4 to 7% on the diff path, for `cargo install` only. The release archives and Homebrew already have the profile.

**Pick it up when** cargo lets a member carry its profile without the warning, or someone reports a slow installed build.

*2026-12-15, breferrari:*

Measured on macOS (Apple silicon, Rust 1.100.1), and this stays parked.

**Size**, the published 1.5.0 crate installed from crates.io, and the same crate with the workspace's release profile added:

| Build | Bytes |
|---|---|
| `cargo install vigia` 1.5.0 | 33,757,456 |
| The same crate with the profile | 30,350,928 (-10%) |

**Speed**, ten rounds of each in turns on a quiet machine, medians:

| Measurement | Cargo's defaults | With the profile |
|---|---|---|
| A frame while a file is edited, p50 | 2.27 ms | 2.24 ms |
| The same, p99 | 2.62 ms | 2.54 ms |
| A frame while scrolling 100 files, p50 | 1.13 ms | 1.18 ms |
| A frame while scrolling wide lines, p50 | 1.13 ms | 1.18 ms |

Diffing and opening a repository show no clear difference. Windows and Linux were not measured again.

The question marked unverified above is settled: `cargo package` keeps a member's `[profile.release]` in the packaged `Cargo.toml`.

**Why it stays parked.** In a checkout, cargo ignores a member's profile and prints a three-line warning about it on every command. A smaller install with no speed gain on macOS is not worth that. A way to set the profile without the warning, or a measured speed gain on Windows or Linux, would reopen it. The change itself is in #1042, closed without merging.
<!-- SECTION:DESCRIPTION:END -->

---
id: VIGIA-71
title: Bring the Windows test job's time near the other platforms
status: To Do
assignee: []
created_date: '2026-12-24T17:16:32Z'
labels: []
milestone: m-3
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/769
type: task
ordinal: 71000
workflow_history:
  - at: '2026-12-24T17:16:33Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
After the CI cut in #762, a code PR still waits about 19 minutes, 18 of them in the Windows test job. Linux and macOS finish well before it.

Find where the Windows time goes: build, link, specific test binaries (watch and pty tests, git fixtures created with many processes), or the runner itself. Then cut it with standard means: nextest partitioning, caching, or moving a slow, Windows-specific suite to the nightly job. No timing gates are involved; this is about wall time.

Done when a code PR's Windows test job is within a few minutes of the macOS one, with the before and after in the PR.

Related: #755 (the rename budget that took minutes on Windows).

**From the roadmap** (Phase 14 — the instruments): Bring the Windows test job's time near the other platforms

**Comments on the issue**

*2026-12-12, breferrari:*

The git oracle in #733 (`crates/vigia-core/tests/oracle.rs`) adds to this job's time. Measured on #733's CI, debug build, default seed:

| Runner | `oracle` (64 cases) | `oracle_crlf` (16 cases) | One replayed case |
|---|---|---|---|
| Ubuntu | 4.6 s | 1.1 s | 0.07 s |
| macOS | 24.0 s | 6.9 s | 0.5 s |
| Windows | killed at 120 s | 32.7 s | 2 s |

The cost is spawning git, which is about 30 times slower per case on Windows. So a pull request runs `oracle` at 16 cases on Windows, and the nightly takes it to 64.

Two changes would cut the spawns, both inside `oracle.rs`:

- Read each side's change list with one `git diff-index --raw --numstat -z` instead of separate `--name-status` and `--numstat` calls.
- Read the old and new contents of every changed file with one `git cat-file --batch` per side instead of one `git show` per file.

Neither has been built or measured. Once both are in, the Windows count can be measured again.
<!-- SECTION:DESCRIPTION:END -->

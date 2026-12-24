---
id: VIGIA-73
title: Call graviola's own CPU check
status: To Do
assignee: []
created_date: '2026-12-24T17:16:37Z'
labels: []
milestone: m-3
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/812
type: task
ordinal: 73000
workflow_history:
  - at: '2026-12-24T17:16:39Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
**Needs a spec ruling before any work:** this adds `graviola` as a direct dependency, and `SPEC.md` names every dependency.

`vigia update` refuses to install on a CPU that rustls-graviola cannot run on. Today it decides that from a hand-kept copy of graviola's CPU feature list in `crates/vigia/src/update.rs`, and `crates/vigia/tests/package.rs` pins the graviola version that list was copied from (`GRAVIOLA_MIRRORED`, now 0.4.6). Every graviola update means reading its source again and moving the pin.

graviola 0.4.6 makes the same check public as `graviola::util::is_cpu_supported()`. It gathers the asserts `verify_cpu_features` makes at startup: on x86_64 aes, pclmulqdq, bmi1, adx, avx and avx2; on aarch64 neon, aes, pmull and sha2. Calling it would retire the copied list and the pin, and the check could not drift from what graviola asserts.

The cost is a direct dependency on a crate already in the graph through rustls-graviola, at the version rustls-graviola resolves. It adds no crate to the build.

Found while updating dependencies in #807.

**From the roadmap** (Phase 14 — the instruments): Call graviola's own CPU check
<!-- SECTION:DESCRIPTION:END -->

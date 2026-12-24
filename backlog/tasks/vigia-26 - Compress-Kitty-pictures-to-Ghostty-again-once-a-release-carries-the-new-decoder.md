---
id: VIGIA-26
title: >-
  Compress Kitty pictures to Ghostty again once a release carries the new
  decoder
status: To Do
assignee: []
created_date: '2026-12-24T17:14:34Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/756
type: task
ordinal: 26000
workflow_history:
  - at: '2026-12-24T17:14:36Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Ghostty 1.3.1 crashes on some zlib (`o=z`) Kitty image streams: its inflater (Zig 0.15.2's `std.compress.flate`) reaches unreachable code in indirect mode. In a probe, 630 of 1,388 zlib-rs level-1 streams crashed it and 0 of 1,388 miniz_oxide streams did. vigia 1.2.0 compresses with miniz_oxide and, as a second guard, sends Ghostty 1.3 or older (or a Ghostty that reports no version) uncompressed pictures.

Ghostty's main branch replaced the decoder with Wuffs (ghostty-org/ghostty#14422); no release carries it yet.

When a Ghostty release ships the new decoder:
- raise the version bound so that release and later get `o=z` again;
- test a zlib-rs stream against it;
- update spec §6.

Known limit meanwhile: under tmux inside Ghostty 1.3.1, vigia sees tmux, not Ghostty, so pictures are compressed and only miniz_oxide protects Ghostty's decoder.

**From the roadmap** (Phase 12 — correct at the edges): Compress Kitty pictures to Ghostty again once a release carries the new decoder
<!-- SECTION:DESCRIPTION:END -->

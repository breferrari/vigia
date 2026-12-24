---
id: VIGIA-47
title: Send fewer commands for small pictures
status: To Do
assignee: []
created_date: '2026-12-24T17:15:26Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/1095
type: task
ordinal: 47000
workflow_history:
  - at: '2026-12-24T17:15:28Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Holding `j` over a list of small, quick SVGs sends the terminal more picture commands than `held_key.rs` allows. It happens on `main`, with `resvg` 0.48.1.

The limits were measured over the scene bed, whose pictures are larger. The third run of that test uses drawings slow enough that few of them are ever sent, so nothing tests this case.

Measured on macOS on 2026-12-23, release, on `main` at d570fce, with the third run's 100 drawings of 800 by 100 pixels made quick to draw. Commands in 10 seconds of a held key:

| Command | Sent | Limit |
|---|---|---|
| Placements | 5,952 | 4,000 |
| Deletes | 139 | 10 |
| Uploads | 300 | 130 |

This is one run, over a terminal that charges 300 µs for each command.

**What a user would notice is not known.** The time limits held in the same run: a key's frame was read within 24 ms at the 99th percentile, against 48 ms. The hang these limits guard against came with about 33,000 commands in 10 seconds. A slower terminal was not tried.

**What to settle:** whether vigia can send fewer commands here, or whether the limits should depend on how many pictures are on screen. The deletes are the part to look at first, since the scene bed needs none.

**Done when** `held_key.rs` has a run over small, quick drawings and it holds its limits.

Found while building #977.

**From the roadmap** (Phase 12 — correct at the edges): Send fewer commands for small pictures
<!-- SECTION:DESCRIPTION:END -->

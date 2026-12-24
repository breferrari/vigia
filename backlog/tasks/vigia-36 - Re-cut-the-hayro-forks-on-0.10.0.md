---
id: VIGIA-36
title: Re-cut the hayro forks on 0.10.0
status: To Do
assignee: []
created_date: '2026-12-24T17:14:57Z'
labels:
  - release
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/825
type: task
ordinal: 36000
workflow_history:
  - at: '2026-12-24T17:14:59Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The three hayro forks in `vendor/` are cut from hayro 0.8.0. Upstream is at 0.10.0. Re-cut all three on 0.10.0 with the decode limit re-applied, so changed PDFs draw with upstream's fixes since 0.8.0.

## Why the forks stay

Upstream still has no decode limit (LaurenzV/hayro#1301 is open). The fork exists for that limit, and `vendor/hayro-syntax/PATCHES.md` says when it goes.

## What changes

- `vigia-hayro-syntax`, `vigia-hayro-interpret` and `vigia-hayro` are rebuilt from the published 0.10.0 crates, with `0001-decode-limit.patch` ported, and the name and notice patches redone.
- The predictor-row half of `0001` goes: 0.10.0 checks the row length itself and undoes rows in place.
- The decode limit moves into 0.10.0's two inflaters (`zlib-rs` and `miniz_oxide`) and its rewritten CCITT, JBIG2 and JPX filters.
- vigia's own code changes in one place: an object number is now unsigned.

## What a reader sees

Changed PDFs draw with upstream's rendering fixes from 0.9.0 and 0.10.0 (gradients and shadings, tiling patterns, pattern opacity, very thin dashes, transparent images scaled down). Upstream's 0.9.0 also has performance work, including one change that stops copying a page's decoded content. Whether that makes vigia's PDF rows faster is measured in the pull request, not assumed.

## Publishing

The forks pin each other exactly, so all three are published as 0.10.0 before a vigia release can depend on them: `vigia-hayro-syntax`, then `vigia-hayro-interpret`, then `vigia-hayro`. That happens at release time, with the maintainer's go-ahead.

## Done when

- `.github/scripts/forks.sh` rebuilds each fork from the 0.10.0 crate plus its patches with no difference.
- Upstream's suite, as PATCHES.md names it, passes on the forks.
- The decode limit's own tests pass, including a stream past the limit in each filter.
- The budgets pass, and PDF rows are no slower than on main, measured side by side.
- The release binary's size against main is in the pull request.

Label: `release`. Release-note, if the side-by-side measurement holds: "Changed PDF pages draw with hayro 0.10's rendering fixes."

**From the roadmap** (Phase 12 — correct at the edges): Re-cut the hayro forks on 0.10.0
<!-- SECTION:DESCRIPTION:END -->

---
id: VIGIA-34
title: Keep the best four candidates per addition, not every score
status: To Do
assignee: []
created_date: '2026-12-24T17:14:52Z'
labels:
  - bug
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/802
type: bug
ordinal: 34000
workflow_history:
  - at: '2026-12-24T17:14:54Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
At git's rename limit, the pane scores only the cheapest pairs, so a real rename between two large files can show as a removal and an addition where `git diff -M` shows a rename.

## What happens

- git scores the whole matrix at 1,000 removals by 1,000 additions: `too_many_rename_candidates` in `diffcore-rename.c` skips it only when `num_destinations * num_sources` is greater than `rename_limit * rename_limit`, and 1,000 by 1,000 is equal.
- The pane keeps at most 131,072 scores (`PAIRS_KEPT`, SPEC.md §11.1). Each walk sorts the pairs by the two sides' combined size and scores the cheapest first, so once the record is full, about 119,000 of the 1,000,000 pairs have been scored and the rest never are (`room_wanted` in `Worktree::paired`).
- So a rename whose two sides are larger than most of the others is never scored, and shows as removed and added.

## Why the record is the bound

The record keeps every score, including scores far below the rename threshold, so that the next walk does not score the same pair again. It is a memo of what was weighed, not an input the pairing rule needs. The rule needs only the best four candidates for each addition: git keeps `NUM_CANDIDATE_PER_DST = 4` (`record_if_better`), and `Worktree::paired` already fills `rename::CANDIDATES` slots per addition from the known scores before assigning.

## Proposed

Keep, for each addition, its four best candidates (score, same name, removal stamp) and the removal stamps it was weighed against. That is about 4 entries per addition, about 4,000 at git's limit, instead of 131,072 scores. Every pair is scored once, on the picture worker, as git scores them all, and the room stops being the bound.

The cost: when a removal leaves (a later event), each addition that held it in a slot has to be weighed again against the removals still standing, because its fifth-best candidate was never kept. git recomputes every run and never meets this. It is bounded to those additions, and runs on the worker.

## Before code

This changes a ruled number: §11.1's 131,072 scores and about 8.7 MB. It needs a ruling first. It comes after #800, which moves the listing of pairs to the worker and keeps today's record and its cheapest-first order. Once every pair is scored, the order pairs are scored in changes only when they arrive, so the worker could then enumerate them without the sort #736 measures.

**From the roadmap** (Phase 12 — correct at the edges): Keep the best four candidates per addition, not every score

**Comments on the issue**

*2026-12-13, breferrari:*

Decided: replace the October cap. Compare every pair as git does, on the worker, keeping the four best candidates per addition and reading in blocks under a memory budget. If a full pass at the limit takes more than twice git's own time on the same fixture, stop and come back to me. #740 closes with this.
<!-- SECTION:DESCRIPTION:END -->

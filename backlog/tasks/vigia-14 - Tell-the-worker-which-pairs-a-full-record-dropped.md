---
id: VIGIA-14
title: Tell the worker which pairs a full record dropped
status: To Do
assignee: []
created_date: '2026-12-24T17:14:05Z'
labels: []
milestone: m-0
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/740
type: task
ordinal: 14000
workflow_history:
  - at: '2026-12-24T17:14:07Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
When a full rename record drops scores, the picture worker forgets every pair it was sent, so it sends again the pairs it is still scoring.

## What happens

The record of rename scores holds 4,096. When it is full and makes room, it moves `pair_epoch`, and `Pictures::score_pairs` then clears its whole `asked` set. The next frame's list goes to the worker again, including pairs the worker already has and has not answered.

Measured once on the branch of #738, release, Apple M1 Max, 2026-10-21: 65 by 65 moved and edited 1 KB binaries (4,225 live pairs), a worker that answers a frame late, one file rewritten per frame. About 15 pairs still being scored are sent again every second frame, about 7.5 a frame of churn against about 44 sent, so roughly 17% more scoring on the worker. Each one is read again whole: at 1 KB sides that is about 30 KB every second frame, and at 1 MiB sides it would be about 30 MiB.

## Why it matters

The cost is on the worker thread, not the frame path, and it lasts only while files change past the record's size. It grows with side size.

## Constraints

- The record stays bounded at 4,096 and the frame path does not get slower.
- Only the pairs the record dropped are asked for again; a pair the worker is scoring is not sent twice.
- A test that counts the pairs sent per churn frame, failing on today's behaviour.

**From the roadmap** (Phase 11 — off the paint): Tell the worker which pairs a full record dropped **Approved by the PO, 2026-10-21**

**Comments on the issue**

*2026-12-12, breferrari:*

The pane side of #750 (PR 2, planned) will send the places rows' and the staged count's pairs through the same `asked` set as the main frame's, because all three share one record of scores. The epoch clear stays as it is there, so this issue's waste can grow when several of those sources change past the record at once. This issue's fix is unchanged by it.
<!-- SECTION:DESCRIPTION:END -->

---
id: VIGIA-14
title: Tell the worker which pairs a full record dropped
status: Done
assignee:
  - '@brenno'
created_date: '2026-12-24T17:14:05Z'
updated_date: '2026-12-25T11:52:11Z'
field_updated_at:
  status: '2026-12-25T11:52:11.637Z'
  assignee: '2026-12-25T09:23:11.311Z'
  content: '2026-12-25T11:52:11.637Z'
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
  - at: '2026-12-25T09:23:11Z'
    from: To Do
    status: In Progress
  - at: '2026-12-25T11:52:11Z'
    from: In Progress
    status: Done
    checked: {ac: [1, 2, 3, 4]}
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

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 A full record that drops scores makes no pair still out be sent again, counted per churn frame
- [x] #2 A score the record dropped is asked for again
- [x] #3 A moved and edited file shows as a rename after the pane leaves its worktree and comes back
- [x] #4 The record keeps its size and the release frame budgets hold
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
`Pictures::asked` holds a listed pair only while it is out: sent, or held to be sent, with its answer not collected. A walk's list is taken once, without the pairs scored since. The epoch comparison and the whole clear go. The rename thread skips a pair whose answer is on its way.

### Core

- `Frame::take_unscored(&self) -> Vec<Candidate>` takes the walk's list and leaves out pairs with a score filed since the walk. `take_rest` leaves the same out of the batch.
- `unscored_pairs` and `pair_epoch` stay as hidden test seams.

### Pictures

- `score_pairs` reads `take_unscored`, `found_pairs` removes each answered key from `asked`, and the `epoch` field is deleted.
- The thread numbers its answers. Each pair or batch carries how many the pane had collected when it was sent, and the thread skips what it answered past that.
- `landed` says whether pairs came back since the last `pair`, so a last batch of skipped pairs still brings the walk that others wait for.
- With the thread gone, `held` and `asked` are cleared.

### Spec

- §11.1: how long the pane remembers a pair, and what the thread skips, in place of the 4.5 MB the pane remembered.

### Tests

- `vigia` `rename.rs`: `churn_sends_once`, `answered_not_resent`, `revisited_tree_pairs`, `rest_skips_sent`, `batch_scored_once`, `filed_left_out`, `skipped_batch_walks`, and `pairs_sent_again`.
- `vigia-core` `rename.rs`: `listed_taken_once`.

### Prior art

- How long does a request key live? In Go's [`singleflight` v0.10.0](https://github.com/golang/sync/blob/913fb63af28f446cd10c684ee847b5606cf328f7/singleflight/singleflight.go) `doCall` deletes the key when the call ends: as long as the call, not the result. `asked` does the same.
- What of an answer that lands between the check and the request? [`moka` v0.12.10](https://github.com/moka-rs/moka/blob/v0.12.10/src/sync/value_initializer.rs) looks in the cache again after it registers a request. Here a walk can come before its answers are filed, so the list and the batch are checked again when taken.
- How does it break? In [golang/go#31420](https://github.com/golang/go/issues/31420) a forgotten call's end deleted the key of the call after it, so a third ran beside the second. Here a batch's answer can free the key of a listed pair still queued. The thread skips that copy, since its answer is on the way.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Deviation from the title, 2026-12-25: the record does not report which pairs it dropped. A walk already lists exactly the pairs without a score, so a list of dropped keys would carry the same fact twice. The pane remembers which pairs are still out instead.

Taken while building, 2026-12-25: `Pictures` gains `landed`. A last batch the thread only skipped carries no score, and without it the walk for pairs that had no room was never made; `skipped_batch_walks` holds it. `pairs_sent_again` drops its own copy of the wait loop.

Widened while building, 2026-12-25: a batch pair the thread was scoring, or had answered, went out again with the next walk (#804 recorded it). The plan first left that out. The constraint names it, so the thread's numbered answers were added.

The record holds 131,072 scores since #744, not the 4,096 above. The thread keeps the sides it read while it has work since #755, so a pair scored twice seldom reads its sides twice.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
The pane remembers a listed rename pair only until its score lands, and the rename thread skips a pair whose score is on its way. A record that drops scores no longer sends pairs still out again, and a moved and edited file still pairs after a switch to another worktree and back.

- 1: `churn_sends_once` counts 4 pairs sent per rewritten file, 16 before. `answered_not_resent`, `rest_skips_sent`, `batch_scored_once` and `filed_left_out` hold the other ways a pair went out twice.
- 2: `pairs_sent_again` and `listed_taken_once`.
- 3: `revisited_tree_pairs`.
- 4: the record's size is untouched. The release budgets pass, 1 in vigia-core and 49 in vigia, at a load of about 100, where several passed on processor time and not on wall time.

Suite: 3,560 passed. Mutation: 11 of 11 killed after one added test. PR #1181.
<!-- SECTION:FINAL_SUMMARY:END -->

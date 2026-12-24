---
id: VIGIA-24
title: Offer unscored removals to git's rename slots
status: To Do
assignee: []
created_date: '2026-12-24T17:14:29Z'
labels:
  - bug
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/1075
type: bug
ordinal: 24000
workflow_history:
  - at: '2026-12-24T17:14:31Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
When several removed files score the same against an added file, vigia can pair the added file with another removed file than `git diff -M` does.

## What happens

Six files are removed: `a0`, which holds one byte, and `a1` to `a5`, which hold the same 40 lines. One file is added: `new`, those 40 lines and one more. git shows `R099 a4 new`. vigia shows `a1` renamed to `new`. Checked with git 2.56.0 and with vigia on main. The rule is the same in v1.7.0.

## Why

git offers every removal to an addition's four candidate slots, in order, and a removal it could not score takes a slot at 0 ([`record_if_better` in `diffcore-rename.c`](https://github.com/git/git/blob/v2.56.0/diffcore-rename.c)). Here `a0` takes the first slot at 0, `a1` to `a3` take the others, and `a4` then takes the worst slot, which is the first. The slots pair in slot order, so `a4` comes first.

vigia offers only the removals it scored and those with the addition's file name, on the ground that an empty slot already stands for a 0. It does not: an empty slot is filled in order, and a slot at 0 is replaced later.

## Proposed

Offer the first four removals to every addition even when they have no score. Any later removal at 0 can never take a slot, because it has to rank strictly higher.

A pair that waits for its score also has none, so the choice can move once when the score lands, as it does today.

## Done when

A test with the six files above picks git's file, and a random comparison with `git diff -M` over files of very different sizes finds no difference.

Found while building #736, which keeps the choice as it was.

**From the roadmap** (Phase 12 — correct at the edges): Offer unscored removals to git's rename slots **Found by [#736](https://github.com/breferrari/vigia/issues/736)**
<!-- SECTION:DESCRIPTION:END -->

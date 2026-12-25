---
id: VIGIA-93
title: Skip batch pairs whose answers are not filed yet
status: To Do
assignee: []
created_date: '2026-12-25T09:23:13Z'
labels: []
milestone: m-0
dependencies: []
references:
  - https://github.com/breferrari/vigia/pull/804
ordinal: 14500
workflow_history:
  - at: '2026-12-25T09:23:16Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
A walk hands the rename thread a batch of the pairs past the 256 it lists. A pair of the last batch that the thread answered after the last paint is not filed when the next walk runs, so the new batch holds it again and the thread scores it twice.

Found 2026-12-25 while building VIGIA-14, by reading. #804 recorded the same case: a pair asked again after a newer batch replaced the one it was in. It happens at any record size, and it is at most what the thread answered between two paints. The thread keeps each side it read while it has work, so the cost is scoring, not reading.

VIGIA-14 left it out because the pair is answered, not still being scored.

### Done when

- A pair answered and not yet filed is not scored again from the next batch.
- A test counts the answers per pair over two walks, and fails on today's behaviour.
<!-- SECTION:DESCRIPTION:END -->

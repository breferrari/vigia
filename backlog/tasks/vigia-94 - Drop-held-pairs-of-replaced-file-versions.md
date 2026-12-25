---
id: VIGIA-94
title: Drop held pairs of replaced file versions
status: To Do
assignee: []
created_date: '2026-12-25T09:39:52Z'
updated_date: '2026-12-25T09:49:50Z'
field_updated_at:
  content: '2026-12-25T09:49:50.010Z'
labels: []
milestone: m-0
dependencies: []
ordinal: 14600
workflow_history:
  - at: '2026-12-25T09:39:54Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
While files change faster than the rename thread scores them, each walk can add up to 256 pairs to those held back or queued for the thread. Pairs of versions since replaced stay in line, so the line grows and the thread scores pairs nobody will ask about. `Pictures::asked` grows with the line, at 16 bytes a pair; until VIGIA-14 it was cleared at the record's size, and the line itself was not bounded then either.

Found 2026-12-25 by review on VIGIA-14, by reading. How long the line gets has not been measured.

### Done when

- The line's length under steady rewrites is measured and stays bounded.
- A test counts the pairs held after many rewrites, and fails on today's behaviour.
<!-- SECTION:DESCRIPTION:END -->

---
id: VIGIA-94
title: Drop held pairs of replaced file versions
status: To Do
assignee: []
created_date: '2026-12-25T09:39:52Z'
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
While files change faster than the rename thread scores them, each walk can add up to 256 pairs to those held back or queued for the thread. Pairs of versions since replaced stay in line, so the line grows and the thread scores pairs nobody will ask about.

Found 2026-12-25 by review on VIGIA-14, by reading. It was so before that change. How long the line gets has not been measured.

### Done when

- The line's length under steady rewrites is measured and stays bounded.
- A test counts the pairs held after many rewrites, and fails on today's behaviour.
<!-- SECTION:DESCRIPTION:END -->

---
id: VIGIA-15
title: Keep scrolling over pictures smooth inside herdr without blinking them
status: To Do
assignee: []
created_date: '2026-12-24T17:14:07Z'
labels: []
milestone: m-0
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/759
type: task
ordinal: 15000
workflow_history:
  - at: '2026-12-24T17:14:10Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Inside herdr 0.9.5, scrolling over pictures still stutters briefly with 1.2.0. In plain terminals the pane stays responsive (held j at 4 MB/s, key-to-frame p99 2.7 to 23 ms).

The cost is in herdr: it re-places every visible Kitty image on each frame and re-uploads it raw to the outer terminal, about 20,000 placements and 12,000 deletes per 10 s of scrolling, measured. herdr tracks related reports upstream.

Two vigia-side rules were tried and rejected by the reader on 2026-10-21, because the pictures blinked while scrolling:
- A: hide pictures while moving;
- C: draw only whole pictures while moving.

Open: a rule that cuts herdr's churn without blinking (for example, keep placements fixed and move only when scrolling settles), or leave this to herdr. 1.2.0 lists it as a known limit.

**From the roadmap** (Phase 11 — off the paint): Keep scrolling over pictures smooth inside herdr without blinking them

**Comments on the issue**

*2026-10-21, breferrari:*

Update 2026-10-21: with 1.2.0 the pane scrolls smoothly in plain Ghostty, and the stutter appears only inside herdr. That points at herdr's handling of image placements (inferred, not confirmed). Whether the fix belongs in herdr or in how vigia places images is still open for investigation.
<!-- SECTION:DESCRIPTION:END -->

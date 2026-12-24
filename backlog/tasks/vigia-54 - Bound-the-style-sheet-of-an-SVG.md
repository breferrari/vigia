---
id: VIGIA-54
title: Bound the style sheet of an SVG
status: To Do
assignee: []
created_date: '2026-12-24T17:15:50Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/1156
type: task
ordinal: 54000
workflow_history:
  - at: '2026-12-24T17:15:51Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
An SVG with a large style sheet can keep a picture builder busy for a long time before anything is drawn. Other pictures wait meanwhile. The pane itself goes on.

| File, made for this | Time |
|---|---|
| 20,000 rules on 20,000 elements, 1 MB | 7.7 s |
| A selector of four parts on 900 nested groups | over 40 s |

**Cause.** `usvg` matches every rule against every element and has no limit on that. The drawing limits of #1092 and the reference limits of #1091 come after or beside it.

**Wanted.** A file whose rules would take too long to match is refused before it is converted, and no ordinary SVG is.

Found while fixing #1092.

**From the roadmap** (Phase 12 — correct at the edges): Bound the style sheet of an SVG. **Found while fixing #1092**
<!-- SECTION:DESCRIPTION:END -->

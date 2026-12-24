---
id: VIGIA-50
title: Clear only the notes the question counted
status: To Do
assignee: []
created_date: '2026-12-24T17:15:38Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/1152
type: task
ordinal: 50000
workflow_history:
  - at: '2026-12-24T17:15:40Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
`Clear` in the notes list asks with a number, such as `Clear 2 notes…`. A note that arrives after that number was drawn is removed too, so a reader can lose a note without having seen it.

**Cause, read in the code.** `Shell::clear_notes` takes every note that is in the list when the answer comes, not the ones that were there when the question was asked.

**Wanted.** The answer removes the notes that the question counted, and no others.

Found in the review of #1138. It is older than that change. Not reproduced in the pane yet: the failing test comes first.

**From the roadmap** (Phase 12 — correct at the edges): Clear only the notes the question counted. **Found in the review of #1138**
<!-- SECTION:DESCRIPTION:END -->

---
id: VIGIA-51
title: Keep a key on the note it was pressed for
status: To Do
assignee: []
created_date: '2026-12-24T17:15:40Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/1153
type: task
ordinal: 51000
workflow_history:
  - at: '2026-12-24T17:15:42Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
When the note under the caret leaves the list, the caret moves to the note beside it. A key that was already on its way, such as `x` or Space, then acts on that neighbour.

**Cause, read in the code.** `NotesList::settle` puts the caret on another note when its own is gone, and a key acts on whatever note the caret is on when the key is handled.

**Wanted.** A key acts on the note that the reader saw under the caret when they pressed it, or on nothing.

Found in the review of #1138. It is older than that change. Not reproduced in the pane yet: the failing test comes first.

**From the roadmap** (Phase 12 — correct at the edges): Keep a key on the note it was pressed for. **Found in the review of #1138**
<!-- SECTION:DESCRIPTION:END -->

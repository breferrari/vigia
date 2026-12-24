---
id: VIGIA-49
title: Hold the last diff when both worktrees are gone
status: To Do
assignee: []
created_date: '2026-12-24T17:15:35Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/1120
type: task
ordinal: 49000
workflow_history:
  - at: '2026-12-24T17:15:37Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
When the opened worktree and the one the pane was launched in are both gone, `SPEC.md` §11.1 says the pane stays on the last diff it drew. It says why in the footer, and the diff under it still changes:

- Each paint compares a drawn file with the disk. A file that is gone is read as empty, so the body shows every line as removed, or `the index names a missing blob` when the repository went too.
- A wait for the heights to settle that was running at the time still ends, about two seconds later. Its walk lists every file as deleted.

Found by review on #1119, in code that is older than it.

**Done when:** nothing on screen but the footer changes after both folders are gone, with a test that looks at the body more than two seconds later.

**From the roadmap** (Phase 12 — correct at the edges): Hold the last diff when both worktrees are gone. **Found by review on #1119**
<!-- SECTION:DESCRIPTION:END -->

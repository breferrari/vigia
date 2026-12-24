---
id: VIGIA-38
title: Reload git config when the global or system file changes
status: To Do
assignee: []
created_date: '2026-12-24T17:15:02Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/846
type: task
ordinal: 38000
workflow_history:
  - at: '2026-12-24T17:15:04Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The pane reloads git config only when the repository's own config file changes. A change to the global or system file, such as `git config --global diff.foo.binary true`, is not seen until vigia restarts.

Since #845 the pane reads `diff.<name>.binary` and `diff.<name>.textconv`, and diff drivers are usually set in the global file, so a reader editing one there sees the old verdict while the pane stays open.

Done when a change to `diff.<name>.binary` in the global config file reaches an open pane at the next refresh, with a test that points `GIT_CONFIG_GLOBAL` at a temp file.

**From the roadmap** (Phase 12 — correct at the edges): Reload git config when the global or system file changes
<!-- SECTION:DESCRIPTION:END -->

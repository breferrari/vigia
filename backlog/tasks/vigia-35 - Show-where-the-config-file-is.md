---
id: VIGIA-35
title: Show where the config file is
status: To Do
assignee: []
created_date: '2026-12-24T17:14:55Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/814
type: task
ordinal: 35000
workflow_history:
  - at: '2026-12-24T17:14:57Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The reader was asked to edit `~/.config/vigia/config` by hand, or have an agent edit it, and the pane changes with it. Nothing in the pane says where that file is.

Two ways to show it, to be decided:

- The config menu names the file's path, for example on its App tab.
- A command prints the path, so a script or an agent can find it without knowing the platform's config directory.

The CLI today takes a path or the word `mcp` (`SPEC.md` §11.1, CLI). A new word or flag is a spec change.

Out of scope for the tabbed menu build; filed so it is not lost.

**From the roadmap** (Phase 12 — correct at the edges): Show where the config file is
<!-- SECTION:DESCRIPTION:END -->

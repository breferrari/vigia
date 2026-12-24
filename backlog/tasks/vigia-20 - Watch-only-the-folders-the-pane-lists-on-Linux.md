---
id: VIGIA-20
title: Watch only the folders the pane lists, on Linux
status: To Do
assignee: []
created_date: '2026-12-24T17:14:20Z'
labels: []
milestone: m-0
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/897
type: task
ordinal: 20000
workflow_history:
  - at: '2026-12-24T17:14:22Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
On Linux, a recursive watch takes one inotify watch per folder, ignored folders included. The pane's own watch covers a build's `target/` (1,583 folders in a debug build of this repository) and `node_modules` the same way. The limit, `fs.inotify.max_user_watches`, is per user: 129,238 by default on a 16 GB GitHub runner. At 20 worktrees, this repository took 1,754 watches without build output and 33,414 with a debug `target/` in each (numbers in #890).

Watch only the folders the pane lists: tracked folders and untracked ones that are not ignored. This applies to the pane's own worktree and to the other worktrees once their activity is shown.

notify's recursive mode cannot do this, because it watches every folder under the root. The watcher has to arm each listed folder without recursion and handle what recursive mode did for it:

- **A new folder.** On a folder-create event in a watched folder, check the excludes, arm the new folder if the pane would list it, and walk it for subfolders. Files written into it before the watch is armed raise no event. The folder's own create event still wakes the pane, as it does today.
- **A `.gitignore` edit.** It changes which folders are listed, so the watch set is recomputed on that event.
- **A rename of a watched folder.** Its watches move with it, which notify tracks only in recursive mode.

macOS and Windows watch a tree with one handle and do not need this.

**From the roadmap** (Phase 11 — off the paint): Watch only the folders the pane lists, on Linux
<!-- SECTION:DESCRIPTION:END -->

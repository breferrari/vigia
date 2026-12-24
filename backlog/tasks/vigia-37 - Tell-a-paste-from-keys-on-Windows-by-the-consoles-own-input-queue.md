---
id: VIGIA-37
title: Tell a paste from keys on Windows by the console's own input queue
status: To Do
assignee: []
created_date: '2026-12-24T17:14:59Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/835
type: task
ordinal: 37000
workflow_history:
  - at: '2026-12-24T17:15:01Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
On Windows, a paste in a console that strips the bracketed-paste markers runs as keys (SPEC §11.1). The rule tried in #793, a run of key presses already queued at the reader, does not work: crossterm's `poll(0)` turns false at every shifted character, so a paste with capitals or symbols arrives in runs of one. The measurements are in [the comment on #793](https://github.com/breferrari/vigia/issues/793).

A signal below crossterm might separate a paste: `GetNumberOfConsoleInputEvents` (or a peek with `PeekConsoleInput`) counts every input record waiting, including the Shift records that crossterm turns into nothing.

Not scheduled. A new input path on Windows is for Brenno to ask for, and Windows paste handling is best effort.

## What a probe would have to show first

- The raw record count stays high across a whole paste, shifted characters included, so a 40-character paste of code reads as one run.
- It separates a paste from a held key and from fast typing at a 100 ms frame. The #793 table has held keys queuing up to 7 and typing up to 10 there.
- What it does in Windows Terminal's OpenConsole, not only inbox conhost.

If those hold, the rule would follow macOS and Linux: dropped with no note box open, and put into an open box whole.

**From the roadmap** (Phase 12 — correct at the edges): Tell a paste from keys on Windows by the console's own input queue
<!-- SECTION:DESCRIPTION:END -->

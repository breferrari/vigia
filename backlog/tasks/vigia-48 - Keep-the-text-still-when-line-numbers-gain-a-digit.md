---
id: VIGIA-48
title: Keep the text still when line numbers gain a digit
status: To Do
assignee: []
created_date: '2026-12-24T17:15:29Z'
labels:
  - bug
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/1097
type: bug
ordinal: 48000
workflow_history:
  - at: '2026-12-24T17:15:31Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
With wrap off, the diff's text moves sideways by a column while you scroll, each time the largest line number on the screen gains or loses a digit.

Seen 2026-12-23 in the running program after #1087, at 80x40, scrolling down three files one step at a time. The text started in column 8, moved to column 9 as line 102 came up, and to column 7 in the next file, whose line numbers are short.

The line number column is as wide as the numbers on the screen need. Since #1083 it is as wide as the largest number in the whole diff needs when wrap is on, so the text stands still there. The spec's B20 says that with wrap off the column follows the screen. A session decided that on 2026-12-23, to leave wrap off as it was.

A fixed column costs one or two columns of text on a screen of low line numbers when the diff also has high ones.

## Done when

- Scrolling with wrap off does not move the text sideways, or the spec says why it should.
- If the column becomes fixed, a test scrolls past line 100 and line 1,000 and checks that the text starts in the same column.

**From the roadmap** (Phase 12 — correct at the edges): Keep the text still when line numbers gain a digit
<!-- SECTION:DESCRIPTION:END -->

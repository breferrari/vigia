---
id: VIGIA-27
title: Fall back from the file-list symbol in terminals whose fonts lack it
status: To Do
assignee: []
created_date: '2026-12-24T17:14:36Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/772
type: task
ordinal: 27000
workflow_history:
  - at: '2026-12-24T17:14:38Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Every row of the file list starts with a symbol that some terminals' fonts lack. Seen with 1.2.0: iTerm2 shows a missing-glyph box (a "?" in a square) before every file name, and Warp shows nothing in that spot, while Ghostty draws it, likely from its built-in symbol fallback.

Use that symbol only where the terminal is known to draw it (terminals with a built-in symbol font, such as Ghostty, kitty and WezTerm, or a config opt-in), and fall back to a character every font has elsewhere. The glyph ladder in `glyphs.rs` already classes terminals for other glyphs; extend it to this one.

Done when iTerm2 and Warp show a plain marker instead of a missing glyph, with a test of the ladder's choice per terminal.

**From the roadmap** (Phase 12 — correct at the edges): Fall back from the file-list symbol in terminals whose fonts lack it

**Comments on the issue**

*2026-10-21, breferrari:*

Note, 2026-10-21: file icons are optional and off by default, so this only affects readers who turn them on. Moved out of 1.2.1. A plain OSC 8 link in iTerm2 draws no box, so the box comes from what vigia draws for the icon, not from the link.
<!-- SECTION:DESCRIPTION:END -->

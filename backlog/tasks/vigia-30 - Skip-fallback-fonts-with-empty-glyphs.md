---
id: VIGIA-30
title: Skip fallback fonts with empty glyphs
status: To Do
assignee: []
created_date: '2026-12-24T17:14:43Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/1089
type: task
ordinal: 30000
workflow_history:
  - at: '2026-12-24T17:14:45Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
A changed SVG with a Japanese label set in Arial draws no label. Seen on macOS on 2026-12-23, with `resvg` 0.48.1 and 0.51.0 alike.

For a character the chosen face lacks, `usvg` takes the first installed face whose character map holds it. On this Mac that is `LGSmHaB_0521_HS98.ttf`, a Korean face installed by hand. It maps 日, 本 and 中 to glyphs with nothing in them, so the label is laid out and draws blank. `Arial Unicode` is next and draws them.

It depends on which fonts are installed and in which order they are found. A Mac without that font may draw the label (unverified).

**How to see it:** change an SVG that holds `<text font-family="Arial">日本</text>` where a font like that is installed.

**What would fix it:** choose the fallback face by whether its glyph has an outline or a picture, as well as by its map. `vigia` hands `usvg` its own font resolver since #977, so the choice can be made there.

**Done when** a test with a face that maps a letter to an empty glyph falls back to the next face.

**From the roadmap** (Phase 12 — correct at the edges): Skip fallback fonts with empty glyphs. **Found while building #977**
<!-- SECTION:DESCRIPTION:END -->

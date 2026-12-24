---
id: VIGIA-25
title: Bound the cost of text-heavy PDF and many-path SVG pictures
status: To Do
assignee: []
created_date: '2026-12-24T17:14:32Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/1065
type: task
ordinal: 25000
workflow_history:
  - at: '2026-12-24T17:14:34Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
A small changed file can make one picture take seconds and gigabytes. The limits on a PDF page and an SVG were set on shapes, and text and long lists of paths cost more than they allow for.

## What happens

Measured 2026-12-23, release, M1 Max, both sides changed:

| File | Time | Peak memory |
|---|---|---|
| PDF page, 1 MB of text content | 0.48 s | 480 MiB |
| PDF page, 4 MB of text content | 1.8 s | 1.8 GiB |
| PDF page, 8 MB of text content | 3.7 s | 3.7 GiB |
| SVG, 100,000 short paths in a 1000x1000 document | 7.7 s | 130 MiB |
| SVG, 200 groups with opacity, one inside the other | 3.6 s | 400 MiB |

`PDF_BUDGET` in `crates/vigia/src/pictures/pdf.rs` prices a page by its content's length times its size in pixels, measured on filled squares. Text at the same length takes about twice the memory, and its time grows with length where the squares' did not. An SVG is priced by its filters alone, so paths and layers are free.

## Why it matters

The pane runs beside an agent for days. A generated PDF or a map exported to SVG should not take gigabytes or a core for seconds. #722 stops such a picture from holding up the others, but does not make it cheaper.

## Done when

- A page of text and an SVG of many paths or layers each stay within a stated time and memory, by drawing smaller or by reading `could not be decoded`.
- A test holds each limit.

**From the roadmap** (Phase 12 — correct at the edges): Bound the cost of text-heavy PDF and many-path SVG pictures **Found by #722**
<!-- SECTION:DESCRIPTION:END -->

---
id: VIGIA-74
title: Check every README image URL weekly
status: To Do
assignee: []
created_date: '2026-12-24T17:16:39Z'
labels: []
milestone: m-3
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/821
type: task
ordinal: 74000
workflow_history:
  - at: '2026-12-24T17:16:41Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The README names its images by URL: the banners at a commit of vigia-assets, and the screen mockups and `banner.jpg` at `main` here. Nothing checks that those URLs still answer. A moved commit with a typo, a file renamed in vigia-assets, or a file removed from `main` here shows as a broken image on GitHub and on crates.io, and nobody hears about it.

Add a scheduled workflow, weekly, that collects every image URL in `README.md` and fails if any does not return 200. It should also run on a pull request that changes `README.md`.

Not scheduled on the roadmap.

**From the roadmap** (Phase 14 — the instruments): Check every README image URL weekly
<!-- SECTION:DESCRIPTION:END -->

---
id: VIGIA-75
title: Plan the Intel macOS build before macos-15-intel retires
status: To Do
assignee: []
created_date: '2026-12-24T17:16:42Z'
labels: []
milestone: m-3
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/893
type: task
ordinal: 75000
workflow_history:
  - at: '2026-12-24T17:16:44Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The Intel macOS release binary (`x86_64-apple-darwin`) is built on GitHub's `macos-15-intel` runner. dist 0.32 picks that label for the target. The 1.3.0 release run built it there, on image macos-15 version 20261207.0896.2.

GitHub has said `macos-15-intel` is the last x86_64 macOS image it will publish. Two dates are in circulation for its retirement: "Fall 2027" in GitHub's macOS 13 retirement notice, and "August 2027" in a third-party changeset. Neither is a dated retirement notice for this image, which GitHub has not posted yet.

When the notice lands, the release needs a decision before that date. There are three options: build the Intel binary on Apple silicon by cross-compiling, drop the Intel macOS binary and keep the Homebrew formula for Apple silicon only, or pin another runner. `macos-14` was retired on 2026-11-02 with the same kind of notice, and #887 handled it for the arm64 target.

Sources:

- https://github.blog/changelog/2025-09-19-github-actions-macos-13-runner-image-is-closing-down/
- https://core.trac.wordpress.org/changeset/61241
- https://github.blog/changelog/2026-10-01-github-actions-macos-14-runner-image-retirement

**From the roadmap** (Phase 14 — the instruments): Plan the Intel macOS build before macos-15-intel retires
<!-- SECTION:DESCRIPTION:END -->

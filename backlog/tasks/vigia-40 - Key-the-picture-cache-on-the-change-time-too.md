---
id: VIGIA-40
title: Key the picture cache on the change time too
status: To Do
assignee: []
created_date: '2026-12-24T17:15:08Z'
labels:
  - bug
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/860
type: bug
ordinal: 40000
workflow_history:
  - at: '2026-12-24T17:15:10Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The picture and LFS pointer caches key a working-tree image on its length, modification time and inode (`crates/vigia-core/src/picture.rs`, `path_stamp`). A tool that rewrites the image in place and puts its modification time back (`cp -p`, `rsync -t`, `touch -r`) with the same length keeps the old key, so the pane can keep drawing the old picture. #859 closed the same gap for diffs on Linux and macOS by adding the inode's change time to the fingerprint. Found by review on #859.

## Done when

The cache key includes the change time on Unix, with a test that rewrites an image at the same length, restores its modification time, and sees the new picture. Windows follows #16's ruling.

**From the roadmap** (Phase 12 — correct at the edges): Key the picture cache on the change time too
<!-- SECTION:DESCRIPTION:END -->

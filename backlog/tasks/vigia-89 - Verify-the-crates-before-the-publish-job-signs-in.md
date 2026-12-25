---
id: VIGIA-89
title: Verify the crates before the publish job signs in
status: To Do
assignee: []
created_date: '2026-12-25T07:10:37Z'
labels:
  - process
milestone: m-3
dependencies:
  - VIGIA-7
type: task
ordinal: 7300
workflow_history:
  - at: '2026-12-25T07:10:40Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Found by VIGIA-7's review, 2026-12-25. It predates that task: the stored token was exposed the same way. `cargo publish` builds the packaged crates to verify them, so every dependency's build script runs in `publish-crates-io.yml`'s publish step, with the crates.io token in its environment and `id-token: write` on the job. A compromised dependency could publish a version of `vigia` or `vigia-core`, for good.

One way: package and verify in a job without `id-token`, then sign in and run `cargo publish --workspace --locked --no-verify` in the next.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 No dependency's build script runs in a job that can sign in to crates.io
- [ ] #2 A crate that does not build from its package still stops the publish
<!-- AC:END -->

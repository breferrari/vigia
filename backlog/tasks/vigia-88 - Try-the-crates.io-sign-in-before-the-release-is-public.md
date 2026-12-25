---
id: VIGIA-88
title: Try the crates.io sign-in before the release is public
status: To Do
assignee: []
created_date: '2026-12-25T07:04:56Z'
labels:
  - process
milestone: m-3
dependencies:
  - VIGIA-7
type: task
ordinal: 7250
workflow_history:
  - at: '2026-12-25T07:04:59Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Found by VIGIA-7's review, 2026-12-25. The release signs in to crates.io only in the registry job, after the GitHub release and its binaries are public. A missing or wrong trusted publisher setting is found there.

dist 0.32.0 has a slot for an earlier try: `global-artifacts-jobs = ["./registry-sign-in"]` in `[workspace.metadata.dist]`, with `id-token = "write"` for it in `github-custom-job-permissions`, and a reusable workflow of one job that runs the sign-in action and nothing else. Generated on a scratch copy on 2026-12-25: `host`, which creates the GitHub release, needs the job and runs only if it passed or was skipped; the job has no `if:`, so a `dry-run` runs it too; zizmor reports nothing. It was not run on GitHub.

Limits: the sign-in passes when only one of the two crates is set up, and on a real release the version has already moved on `main`.

It changes `Cargo.toml`'s `dist` metadata and `release.yml`, so its PR is labelled `release`. It must not merge before the crates.io settings of VIGIA-7 exist, since every release would stop at it.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 A rehearsal runs the crates.io sign-in and fails when it is refused
- [ ] #2 The GitHub release is not created when the sign-in is refused
<!-- AC:END -->

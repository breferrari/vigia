---
id: VIGIA-79
title: Publish the vendored forks from a workflow
status: To Do
assignee: []
created_date: '2026-12-25T06:50:03Z'
labels:
  - process
milestone: m-3
dependencies:
  - VIGIA-7
references:
  - https://github.com/breferrari/vigia/issues/141
type: task
ordinal: 7500
workflow_history:
  - at: '2026-12-25T06:50:05Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The forks under `vendor/` that have their own crates.io names (vigia-syntect, vigia-hayro-syntax, vigia-hayro-font, vigia-hayro-interpret and vigia-hayro on 2026-12-25) are published by hand: `.github/scripts/forks-published.sh` stops a release and prints the `cargo publish --manifest-path vendor/<dir>/Cargo.toml` commands to run. That needs a long-lived crates.io token on a person's machine.

Split from VIGIA-7 on 2026-12-25. A comment on [#141](https://github.com/breferrari/vigia/issues/141) (2026-10-21) asks for trusted publishing on the forks as well as on vigia and vigia-core. A trusted publisher configuration names the workflow that publishes, and no workflow publishes a fork, so the workflow comes first. Naming `release.yml` instead would let the release's token publish five crates the release never publishes.

The configurations need the crates.io owner. A new fork's first publish stays by hand: a trusted publishing token cannot create a crate.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 One workflow publishes a named fork, or every fork that crates.io lacks, in the order forks-published.sh prints
- [ ] #2 It signs in by OIDC and reads no repository secret
- [ ] #3 Each published fork names that workflow as its trusted publisher on crates.io
- [ ] #4 A rehearsal runs everything but the publish
<!-- AC:END -->

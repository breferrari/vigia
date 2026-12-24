---
id: VIGIA-7
title: Publish to crates.io by trusted publishing and delete the registry token
status: To Do
assignee: []
created_date: '2026-12-24T17:13:49Z'
labels:
  - process
milestone: m-3
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/141
type: task
ordinal: 7000
workflow_history:
  - at: '2026-12-24T17:13:51Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Every release still publishes to crates.io with a long-lived `CARGO_REGISTRY_TOKEN` secret, although crates.io Trusted Publishing has been available to this repository since its first publish. Trusted Publishing authenticates GitHub Actions by OIDC and issues a short-lived token, so the secret can stop existing. Filed 2026-08-09 after v0.1.0; checked on 2026-10-19, when the workspace was at 1.1.0 (`Cargo.toml:9`, tag `v1.1.0`) and the repository still held the secret (set 2026-08-09).

## What happens

- `.github/workflows/publish-crates-io.yml:53` reads `CARGO_REGISTRY_TOKEN` from secrets, `:61-70` checks it is present, and `:113` runs `cargo publish --workspace --locked` with it.
- `.github/workflows/bump.yml:126-131` checks the same secret in the pre-flight (`bump.yml:312` passes it in), and `crates/vigia/tests/package.rs::the_release_button_reaches_the_release` (`:1034`) requires that check: it finds the command containing `-z "${CARGO_REGISTRY_TOKEN"` (`:1097`) and asserts it precedes `git commit` (`:1112-1118`).
- `release.yml:330-342` already calls the publish job with `id-token: write`, which dist gives every custom publish job by default, so the permissions half needs nothing.
- `RELEASE-SMOKE.md:25` records the secret as set from a crates.io token scoped to `publish-new` and `publish-update` on `vigia` and `vigia-core`.

## Why it matters

The registry token is the most dangerous secret this repository holds: it can publish permanently, and a publish cannot be withdrawn. Trusted Publishing removes it rather than protecting it, which is a different class of fix from rotating or scoping. It also removes a failure mode this project has met once: v0.1.0's Homebrew half failed on a mis-scoped long-lived token ([#137](https://github.com/breferrari/vigia/issues/137)).

## Ask

- Register the repository as a trusted publisher on crates.io for each crate, `vigia` and `vigia-core` (probably two configurations; not verified). Only the crate owner can do this.
- Swap `publish-crates-io.yml` to obtain its token from [`rust-lang/crates-io-auth-action`](https://github.com/rust-lang/crates-io-auth-action) instead of reading the secret, and drop its presence check.
- Drop the registry check from `bump.yml`'s pre-flight, which would otherwise fail on a secret that is deliberately gone, and move `the_release_button_reaches_the_release` with it.
- Delete `CARGO_REGISTRY_TOKEN` from the repository secrets and update `RELEASE-SMOKE.md`.

Constraint: this cannot be rehearsed the way the rest of the pipeline can. `bump.yml`'s rehearsal dispatches `dry-run`, which skips the publish job entirely, so the OIDC exchange is never exercised. The first real proof is a real publish. Cut a patch release immediately after the change, not bundled with other work, so the blast radius is one version number.

## Done when

- A release publishes both crates with no `CARGO_REGISTRY_TOKEN` anywhere in the repository (workflows, tests, `RELEASE-SMOKE.md`, secrets).
- The pre-flight still proves the tap token, and no longer looks for a registry secret.
- `SPEC.md` §9 records the change, since it is the release contract.

## Background

- [RFC 3691](https://rust-lang.github.io/rfcs/3691-trusted-publishing-cratesio.html) says "a Trusted Publisher Configuration can only be created after an initial manual publishing of a crate", which is why v0.1.0 could not use it. That publish has happened.
- The original title named 0.1.1 as the target release; releases have since reached 1.1.0, so the change ships in whichever patch release is cut for it.
- Comment, 2026-09-11, from [#523](https://github.com/breferrari/vigia/issues/523): `token` had been taken off `changelog-entry.sh`'s drop list, so a subject like "Trusted publishing, so the crates.io token stops existing" would have reached the release notes as a line about credentials; the advice was a `release:` prefix. Since [#611](https://github.com/breferrari/vigia/pull/611) (2026-09-30) the changelog is driven by labels, not subject words: label the PR `internal` (and start its title `ci:`, per `CONTRIBUTING.md:57`) and it is not listed.
- `ROADMAP.md` carries a task row and a deferral-shelf row ("Needs the reader to register the trusted publisher on crates.io."); the Shelf milestone was retired on 2026-10-19 and this issue is now in Phase 14.

**From the roadmap** (Foundation, right after 1.2.0): Publish to crates.io by trusted publishing and delete the registry token **Moved from Phase 14: needs the reader to register on crates.io** / 0.1.1: trusted publishing, so the crates.io token stops existing. **Moved to Phase 14, 2026-10-19**

**Comments on the issue**

*2026-09-11, breferrari:*

One thing for whoever takes this, from [#523](https://github.com/breferrari/vigia/issues/523): `token` is no longer on `changelog-entry.sh`'s drop list. It was taken off because the pane draws a position token in its header now and the word dropped the commit that shipped it, so a subject like `Trusted publishing, so the crates.io token stops existing` would reach the next release's notes as a line about credentials.

Give the commit one of the filter's internal prefixes, `release:` being the fitting one here, and the prefix pass drops it before anything else runs. A subject naming `publish-crates-io.yml` is also caught, by `\.yml`.

*2026-10-21, breferrari:*

The four vendored forks published for 1.2.0 (vigia-syntect, vigia-hayro-syntax, vigia-hayro-interpret, vigia-hayro) need trusted-publishing configurations too. Each first release was published by hand, as trusted publishing requires.
<!-- SECTION:DESCRIPTION:END -->

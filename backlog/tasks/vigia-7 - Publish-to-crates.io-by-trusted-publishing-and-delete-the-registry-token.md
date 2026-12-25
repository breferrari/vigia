---
id: VIGIA-7
title: Publish to crates.io by trusted publishing and delete the registry token
status: In Progress
assignee:
  - '@breferrari'
created_date: '2026-12-24T17:13:49Z'
updated_date: '2026-12-25T07:33:28Z'
field_updated_at:
  status: '2026-12-25T06:49:42.293Z'
  assignee: '2026-12-25T06:49:42.293Z'
  content: '2026-12-25T07:33:28.107Z'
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
  - at: '2026-12-25T06:49:42Z'
    from: To Do
    status: In Progress
  - at: '2026-12-25T07:33:28Z'
    checked: {ac: [1, 2, 3]}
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
- Spec §9 records the change, since it is the release contract.

## Background

- [RFC 3691](https://rust-lang.github.io/rfcs/3691-trusted-publishing-cratesio.html) says "a Trusted Publisher Configuration can only be created after an initial manual publishing of a crate", which is why v0.1.0 could not use it. That publish has happened.
- The original title named 0.1.1 as the target release; releases have since reached 1.1.0, so the change ships in whichever patch release is cut for it.
- Comment, 2026-09-11, from [#523](https://github.com/breferrari/vigia/issues/523): `token` had been taken off `changelog-entry.sh`'s drop list, so a subject like "Trusted publishing, so the crates.io token stops existing" would have reached the release notes as a line about credentials; the advice was a `release:` prefix. Since [#611](https://github.com/breferrari/vigia/pull/611) (2026-09-30) the changelog is driven by labels, not subject words: label the PR `internal` (and start its title `ci:`, per `CONTRIBUTING.md:57`) and it is not listed.
- `backlog/docs/Shelf.md` carries a deferral row ("Needs the reader to register the trusted publisher on crates.io."); the Shelf milestone was retired on 2026-10-19 and this issue is now in Phase 14.

**From the roadmap** (Foundation, right after 1.2.0): Publish to crates.io by trusted publishing and delete the registry token **Moved from Phase 14: needs the reader to register on crates.io** / 0.1.1: trusted publishing, so the crates.io token stops existing. **Moved to Phase 14, 2026-10-19**

**Comments on the issue**

*2026-09-11, breferrari:*

One thing for whoever takes this, from [#523](https://github.com/breferrari/vigia/issues/523): `token` is no longer on `changelog-entry.sh`'s drop list. It was taken off because the pane draws a position token in its header now and the word dropped the commit that shipped it, so a subject like `Trusted publishing, so the crates.io token stops existing` would reach the next release's notes as a line about credentials.

Give the commit one of the filter's internal prefixes, `release:` being the fitting one here, and the prefix pass drops it before anything else runs. A subject naming `publish-crates-io.yml` is also caught, by `\.yml`.

*2026-10-21, breferrari:*

The four vendored forks published for 1.2.0 (vigia-syntect, vigia-hayro-syntax, vigia-hayro-interpret, vigia-hayro) need trusted-publishing configurations too. Each first release was published by hand, as trusted publishing requires.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 The registry job reads no repository secret and signs in by OIDC, held by a test in package.rs
- [x] #2 The pre-flight in bump.yml still proves the tap token and looks for no registry secret
- [x] #3 Spec section 9 and RELEASE-SMOKE.md describe trusted publishing
- [ ] #4 vigia and vigia-core each name release.yml as a trusted publisher on crates.io
- [ ] #5 A release publishes both crates with trustpub_data set on both new versions
- [ ] #6 The CARGO_REGISTRY_TOKEN repository secret is deleted and its token revoked on crates.io
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
Ruled 2026-12-25, session: the plan is approved, up to a reviewed draft PR. The trusted publisher settings and the merge wait on the reader. Deleting the secret and running the token exchange before the merge are not approved in this pass; both follow his confirmation. The forks are VIGIA-79. The corrections to this task's text are in the notes.

### What it rests on

- Spec §9: the registry publish runs last because it cannot be undone. Unchanged.
- Spec §9: no secret is widened to get a better error message. This removes one.
- Vigil, `projects/vigia/notes/2026-08-09-vigia-010-ships-the-names-are-claimed-and-one-channel-of-fou.md` and `2026-08-09-after-the-release-the-tap-fixed-by-hand-a-release-button-and.md` (read as search extracts): a mis-scoped tap token failed v0.1.0 with a 403 after the release was public, which is why the pre-flight exists.
- Vigil, `brain/Gotchas - Audits, Records & Process.md` (publish last).
- Vigil, `2026-10-20-pin-every-workflow-action-to-a-commit-and-audit-the-workflow.md` (search extract): actions are pinned by commit.
- `.github/zizmor.yml` already says "Trusted publishing is its own change on the roadmap".
- `backlog/decisions/`: no file name there is about publishing, tokens or releases.

**Against the approach.** Today a missing credential is caught before the version moves. A missing or wrong configuration is caught only in the publish job, after the binaries are public. The pre-flight cannot replace the check: the listing endpoint needs the owner's login, and an exchange from `bump.yml` would test `bump.yml`, not `release.yml`. Continuing because the old check proved presence only, not that the token worked; the configuration does not expire; and "nothing was accepted: re-run the job" recovers it.

### Prior art

crates.io read at commit `b1de943ec770d72864ae75dc4d07efaa97f5787f` (main, cloned 2026-12-25). The action read at v1.0.6, `3268eb413133e2960fa4ae0e963ca76380c54cd9`, the latest release (2026-10-21).

1. **Which filename does crates.io match when the publish is in a reusable workflow?** The caller's. `src/controllers/trustpub/tokens/exchange/mod.rs` compares the configuration with `workflow_filename()`, and `crates/crates_io_trustpub/src/github/claims.rs` takes that from `workflow_ref`; `GitHubClaims` has no `job_workflow_ref` field. GitHub's [reusable workflow OIDC page](https://docs.github.com/en/actions/how-tos/secure-your-work/security-harden-deployments/oidc-with-reusable-workflows) says the standard claims "contain information about the calling workflow" and `job_workflow_ref` is about the called one. The caller is `release.yml`. *Changes the registration (the crates.io setting).*
2. **One token or two?** One. The exchange puts every crate whose configuration matches into `crate_ids`, and `src/controllers/krate/publish.rs` checks the published crate is in that list. It lives 30 minutes (`ACCESS_TOKEN_LIFETIME`) and is not single-use. *Confirms one auth step and one `cargo publish --workspace`.*
3. **Does `workflow_dispatch` qualify?** Yes. Only `pull_request_target` and `workflow_run` are refused, and the refusal text names `workflow_dispatch` as a trigger to use. *Confirms the release's trigger.*
4. **What permission is needed?** The action stops when `ACTIONS_ID_TOKEN_REQUEST_URL` is unset and asks for `id-token: write` (`src/main.ts`). GitHub's [reusable workflow page](https://docs.github.com/en/actions/how-tos/reuse-automations/reuse-workflows): permissions "can only be maintained or reduced" down a chain of called workflows. *Changes the plan: the called job must ask for it .*
5. **How does cargo get the token?** `CARGO_REGISTRY_TOKEN: ${{ steps.auth.outputs.token }}` on the publish step ([crates.io docs source](https://github.com/rust-lang/crates.io/blob/b1de943ec770d72864ae75dc4d07efaa97f5787f/svelte/src/routes/docs/trusted-publishing/%2Bpage.svelte)). crates.io's own `smoke-test.yml` does this with the same pinned commit. *Confirms the step shape.*
6. **Case against.** Searched the action's issues, and crates.io's for "trusted publishing", "workflow_call trustpub" and "reusable workflow trusted publishing". Found: [#11564](https://github.com/rust-lang/crates.io/issues/11564), an exchange that failed because the configuration named an environment and the job did not (so Environment stays empty); the action's [#51](https://github.com/rust-lang/crates-io-auth-action/issues/51), a request to change the token's lifetime, open; thirty minutes covers the fifteen-minute job. No report found of a reusable workflow failing on crates.io. A web search showed that PyPI has trouble with reusable workflows; not traced further, since crates.io's source answers for crates.io.
7. **Can the token create a crate?** No ("do not support creating new crates", `publish.rs`). Both crates exist. *Confirms scope.*

### Premises

| Premise | Answer | Source |
|---|---|---|
| Both crates are published | 1.11.0, `trustpub_data` null, `trustpub_only` false | crates.io API, 2026-12-25 |
| The token outlives the publish | The whole registry job took 2 min 41 s in run 51696121411; the job limit is 15 min; the token lasts 30 | run record, crates.io source |
| zizmor accepts the new shape | No findings with the `use-trusted-publishing` ignore deleted. Control: the old file with it deleted gives that finding at line 122 | probe with 1.31.1, CI's version and flags, on a scratch copy |
| `release.yml` needs no edit | The call already has `id-token: write` | `Cargo.toml` `github-custom-job-permissions`, `release.yml` |
| The secret still exists | Yes, set 2026-08-09 | `gh secret list` |
| Both configurations exist | *Open*. The merge depends on it | only the reader |

`secrets: inherit` stays: dist generates it. The called workflow stops reading any secret.

### Checks on the record

No invariant or performance budget is touched. Spec §9, "the pre-flight checks two things before the version moves", is about the push token and stays true. Spec §9 on order, "the permanent action goes after every reversible step has already worked", stays true.

### Promises

**`.github/workflows/publish-crates-io.yml`**
- Job permissions: `contents: read` and `id-token: write`.
- Job `env` loses `CARGO_REGISTRY_TOKEN`; the step "the registry token is present" is deleted.
- New step `id: auth`, `rust-lang/crates-io-auth-action@3268eb41... # v1.0.6`, after the version check and right before the publish.
- The `publish` step alone gets `CARGO_REGISTRY_TOKEN` from `steps.auth.outputs.token`. The command does not change.
- Header comment: how the job authenticates, and that crates.io must name `release.yml`.

**`.github/workflows/bump.yml`**: the registry check, its `env` line and its comment go; the "three tokens" comment and notice are corrected. The tap and push probes do not change.

**`.github/zizmor.yml`**: the `use-trusted-publishing` ignore goes, so CI's zizmor job fails if a long-lived token returns.

**`crates/vigia/tests/package.rs`**
- `the_release_button_reaches_the_release` (changed): finds the pre-flight by `-z "${HOMEBREW_TAP_TOKEN`, asserts that comes before `git commit`, keeps the tap write probe, and asserts `bump.yml` does not contain `CARGO_REGISTRY_TOKEN`.
- `registry_sign_in` (new, written first and seen red): the workflow reads no `secrets.`; the job asks for `id-token: write`; the auth action is there and comes before `cargo publish`; the publish step's token is `steps.auth.outputs.token`; the auth step has no `if:` or `continue-on-error:`.

**`specs/009-distribution/spec.md`**, own commit: the registry job signs in by OIDC, holds no secret, the configuration names `release.yml`, both crates need one, and a missing configuration is found only after the binaries are public.

**`RELEASE-SMOKE.md`**: §0's token box becomes the registration box with the table's values; "two secrets, three jobs" and the count sentences are corrected; §5 gets a check that both versions show `trustpub_data`, and says that by-hand recovery needs the owner's own `cargo login`.

**`backlog/`**: the plan, criteria and notes on VIGIA-7.

Signatures, error codes, dependencies of the binary: none.

### Verification

1. Local: `package`, `register`, `sheet`, `theme_docs`, `-p vigia --lib`, the workspace suite, zizmor with CI's flags, `dist generate --check` if dist 0.32.0 is installed.
2. **Before the merge, after the reader's confirmation:** push a throwaway branch where `release.yml` holds only the call to `publish-crates-io.yml`, with the same permissions, and `publish-crates-io.yml` stops after the sign-in. Dispatch it with `gh workflow run release.yml --ref <branch> -f tag=dry-run`, then delete the branch. crates.io's exchange does not check the branch. Green proves the permission through the call, the filename and at least one setting. It publishes nothing, and the action revokes the token. It cannot show that *both* crates are set: the reader confirms that from the two settings pages. It is a push and a dispatch outside the PR branch, so it needs its own yes.
3. The real proof is the next release: the registry job green and `trustpub_data` set on both new versions.

### Closing

The task cannot be Done at the merge, since criterion 5 is a release. The PR merges with the task In Progress. After the release, the secret is deleted and its token revoked on crates.io, then a docs-only `backlog:` PR ticks the smoke box, updates `Shipped-work.md` and sets it to Done.

### Out of scope

An earlier sign-in attempt, before the release is public, through dist's `global-artifacts-jobs` (VIGIA-88, found in review). The forks (VIGIA-79). A GitHub environment with a branch rule, which would stop a dispatch from another branch from publishing; the repository has one collaborator, the owner. Turning on "Require trusted publishing". The evasions of the `bump.yml` gates (VIGIA-70). The recovery logic for a half-finished publish.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Deviations. Ruled 2026-12-25, session.
- The description says the permissions half needs nothing. The called job sets its own `permissions: contents: read`, which drops the `id-token: write` that `release.yml` grants, so `publish-crates-io.yml` asks for it.
- The description asks for a patch release right after the merge. This PR is `internal`, and the bump refuses a range where every PR is `internal`, so the proof rides on the next release that holds a `release` PR. Keep that release small.
- "No `CARGO_REGISTRY_TOKEN` anywhere" is read as no repository secret of that name. Cargo takes the token from a variable of that name, and the publish step sets it from the sign-in step's output.
- The vendored forks are VIGIA-79, because no workflow publishes them yet and a configuration needs a workflow to name.

Waiting on the reader since 2026-12-25: the trusted publisher settings of `vigia` and `vigia-core` on crates.io (owner `breferrari`, repository `vigia`, workflow `release.yml`, environment empty). The PR stays a draft until he confirms both.

After he confirms, in order: prove the sign-in from a throwaway branch (Verification, step 2) and delete the branch; mark the PR ready and merge it; cut the next release that holds a `release` PR; check `trustpub_data` on both new versions; delete the `CARGO_REGISTRY_TOKEN` secret and have him revoke its token on crates.io; close this task.

Evidence for criteria 1 to 3, 2026-12-25: `registry_sign_in` and `the_release_button_reaches_the_release` failed before the change and pass after it; 10 of 10 mutations of the two workflows fail them; zizmor 1.31.1 reports nothing; `dist generate --check` is clean.
<!-- SECTION:NOTES:END -->

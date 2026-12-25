---
id: decision-35
title: vigia-core is internal
date: '2026-12-25T07:11:00Z'
status: accepted
---
## Context

<!-- SECTION:CONTEXT:BEGIN -->
The registry needs `vigia-core` before it takes `vigia`, so the crate is published at the same version. It read as a library: nothing said that its API was not stable, and nothing checked it for breaking changes. crates.io lists one dependent, `vigia` (read 2026-12-25).
<!-- SECTION:CONTEXT:END -->

## Decision

<!-- SECTION:DECISION:BEGIN -->
Internal for now: no stable API, versioned and published with `vigia`. It becomes a library, with `cargo-semver-checks` before every publish, only when an outside consumer appears, and that takes a new ruling.

Ruled 2026-10-20, reader (#684). User-facing: The `vigia-core` page on crates.io says that the crate has no stable API.
<!-- SECTION:DECISION:END -->

## Consequences

<!-- SECTION:CONSEQUENCES:BEGIN -->
A refactor may remove or change a public item in any release. This covers the ruling of 2026-12-13 on #872, which let `FrameStats` gain a field in a minor release, so spec section 6 no longer states that one on its own. `#[doc(hidden)]` keeps a test seam out of the docs, and it is still callable.
<!-- SECTION:CONSEQUENCES:END -->

## Alternatives

<!-- SECTION:ALTERNATIVES:BEGIN -->
**A library now.** Run `cargo-semver-checks` in CI and before each publish, and treat a break as a major bump. Every internal refactor would cost a major version for a promise nobody asked for.

**Internal for good.** The same work today, with no way back stated if a consumer appears.
<!-- SECTION:ALTERNATIVES:END -->


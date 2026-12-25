---
id: VIGIA-72
title: Return to the upstream crates when they release the forks' patches
status: To Do
assignee: []
created_date: '2026-12-24T17:16:34Z'
updated_date: '2026-12-25T08:54:15Z'
field_updated_at:
  content: '2026-12-25T08:54:15.717Z'
labels: []
milestone: m-3
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/758
type: task
ordinal: 72000
workflow_history:
  - at: '2026-12-24T17:16:36Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
vigia ships four crates.io forks so `cargo install` gets the same fixes as the release binaries:

- vigia-syntect 5.3.0: the backreference memo, 12x on fenced Markdown.
- vigia-hayro-syntax, vigia-hayro-interpret, vigia-hayro 0.8.0: decode limits on PDF streams and images.

Each one is a permanent name and a rebase per upstream release. When an upstream release carries the fix, drop that fork: depend on upstream again, remove `vendor/<crate>`, and yank the fork's versions.

Track per fork:
- syntect: no upstream report yet; it would conflict with the open 6.0 parser series.
- hayro: configurable limits are proposed in LaurenzV/hayro#1301, which is open.

Opening any upstream issue or PR waits for the maintainer's go.

**From the roadmap** (Phase 14 — the instruments): Return to the upstream crates when they release the forks' patches
<!-- SECTION:DESCRIPTION:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
State of the syntect fix upstream, read 2026-12-25. Release 5.3.0 and `master` at 8e5b9a7 still have the defect: a pattern with a backreference is built by `regex_with_refs` on every search, in `ParseState::search` in 5.3.0 and `ParseState::search_with_end` on `master`, both in `src/parsing/parser.rs`. The open trishume/syntect#736 carries an equivalent fix: `Filing::with_refs` in the same file, read at d299c419, keeps the compiled regex for as long as the substituted pattern stays the same. That PR is about 21,800 added lines and a maintainer asked for smaller ones.

The reader ruled on 2026-10-20, on #264, that the fix goes upstream as a PR in his name. That ruling is still open and waits on him. Nothing was posted upstream by VIGIA-10.
<!-- SECTION:NOTES:END -->

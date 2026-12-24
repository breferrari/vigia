---
id: VIGIA-67
title: Test the config recount while the menu is open
status: To Do
assignee: []
created_date: '2026-12-24T17:16:22Z'
labels: []
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/938
type: task
ordinal: 67000
workflow_history:
  - at: '2026-12-24T17:16:23Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The cleanup row (#934) recounts the config file's unused lines when the file changes while the menu is open. No test covers that recount. Removing the call leaves every test green: in #934's mutation run, it was the one survivor of 12.

The call is in `Shell::settle_config`, in `crates/vigia/src/lib.rs`. The `Shell` is built only inside `run`, so no test can construct it, and the rest of its wiring is untested for the same reason:

- the count taken when the menu opens;
- the footer line after a cleanup;
- the recount after a menu write.

The app-level parts are tested: the count in each state, the held row, and the press.

What would make it testable: move the file-handling half of `settle_config` (read the file, adopt what changed, recount when the menu is open) behind something a test can build with a scratch config path, without a terminal. The writes and the cleanup already run through `config::Watched` in the same way.

A test would then edit the file while the menu is open, settle once, and assert the row's count changed. Removing the recount call must fail it.

**From the roadmap** (Phase 13 — testable by construction): Test the config recount while the menu is open
<!-- SECTION:DESCRIPTION:END -->

---
id: VIGIA-70
title: Harden the bump.yml gates against reindents, echoes and env values
status: To Do
assignee: []
created_date: '2026-12-24T17:16:29Z'
labels:
  - process
milestone: m-3
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/145
type: task
ordinal: 70000
workflow_history:
  - at: '2026-12-24T17:16:31Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The gates in `crates/vigia/tests/package.rs` that hold `bump.yml`'s shape read the workflow as text, and five ordinary edits to the YAML get past them. They find a step by its `- name:` line, read keys at fixed indents, and compare first-occurrence byte offsets in the whole file. Found by [#143](https://github.com/breferrari/vigia/issues/143)'s third audit round, 2026-08-11, where a mutation demonstrated each evasion and each mutation was YAML-parsed first to confirm it landed on the intended node; checked against main on 2026-10-19 (the mutations were not re-run).

## What happens

- **Indentation is hard-coded.** `keys_at_indent` (`package.rs:282`) is called with columns 2, 4 and 8 (`package.rs:300`, `:337`, `:347`). Reindenting the job body by two columns is valid YAML, and an `if:` on the job or on the pre-flight then passes the whole suite while the release runs only on rehearsals. Fix: derive the indent from the matched key's own column rather than passing a constant.
- **`step_block` anchors on the first textual `- name: X`** (`package.rs:272-279`, `bump.find(&header)`). An `echo` inside another step's `run:` body carrying that text moves the anchor, after which an `if:` on the real step is invisible. Fix: require a unique line beginning with `- name: ` at the step indent.
- **`assert_precedes` compares first-occurrence byte offsets in the whole file** (`package.rs:358-366`). An `env:` value carrying the needle satisfies the ordering claim without the command being anywhere near where it says. Fix: order the `run_commands` entries (`package.rs:120`) rather than file offsets.
- **The version arithmetic has no gate.** `bump.yml:341-346` computes `next` per bump kind; it is correct today (`major) next="$((major + 1)).0.0"`), but mutating it to `major) next="${major}.0.0"`, which takes 0.1.0 to 0.0.0, passed the suite, and both in-workflow checks agree with it because they only assert that the two manifest strings match each other. No test in `package.rs` reads that `case` on 2026-10-19. Fix: a table test over the three bump kinds.
- **`concurrency` has no gate.** `bump.yml:61-63` sets `group: release` with `cancel-in-progress: false`; deleting the block passes the suite (`package.rs` gates only `ci.yml`'s concurrency, at `:3169`). Two interleaved releases race on the version each reads and both push.

## Why it matters

These gates are the only thing standing between `bump.yml` and a release that fails in its irreversible half, and each evasion is also something a well-meaning edit could do by accident: reindenting a job to add a matrix, renaming a step, adding an `env:` note.

## Done when

- `keys_at_indent` takes its column from the matched key, and a test reindents a fixture workflow by two columns and still finds an `if:` on the job and on the pre-flight.
- `step_block` matches only a unique `- name:` line at the step indent, and a fixture with the same text inside another step's `run:` body still resolves the real step.
- `assert_precedes` orders `run_commands` entries, and a fixture carrying the needle in an `env:` value fails it.
- A table test runs the bump arithmetic for `major`, `minor` and `patch` from a fixed current version and asserts each `next`.
- A test fails when `bump.yml` loses its `concurrency` block or sets `cancel-in-progress: true`.

## Background

- The text-reading approach has caught real defects repeatedly, including two in #143 that would have shipped.
- Filed rather than fixed in #143 because of that pass's trajectory: 23 findings, then 12, then 15, and the third round's findings had changed class. Rounds one and two found that the fix was wrong; round three found that the gate could be fooled by someone deliberately editing the workflow to fool it. A real gap, much lower severity, and chasing it inside a pass that had already found its blocker is how a diff stops converging.
- The argument for hardening is not that someone will maliciously edit the workflow; it is that every evasion is also an ordinary edit. The gates have already earned their place twice.
- Not in scope: stopping grepping YAML and executing the step's shell under test, the way `.claude/skills/take-next/preflight.sh` has a `selftest.sh`. That is a bigger change and wants its own decision, because it trades one instrument for another rather than fixing this one.
- `ROADMAP.md` carries a task row and a deferral-shelf row; the Shelf milestone was retired on 2026-10-19 and this issue is now in Phase 14.

**From the roadmap** (Phase 14 — the instruments): Harden the bump.yml gates against reindents, echoes and env values / The workflow gates read text, and text has more spellings than the mechanism. **Moved to Phase 14, 2026-10-19**
<!-- SECTION:DESCRIPTION:END -->

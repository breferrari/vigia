---
id: VIGIA-4
title: Let a test build a Shell and drive a gesture through it
status: To Do
assignee: []
created_date: '2026-12-24T17:13:42Z'
labels:
  - process
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/441
type: task
ordinal: 4000
workflow_history:
  - at: '2026-12-24T17:13:44Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
No test in the suite can construct a `Shell`, so any decision that lives inside one is either moved out to a public function or held by a test that reads `lib.rs` as text. `Shell` is a private struct (`crates/vigia/src/lib.rs:1061`), built and kept by `run` (`lib.rs:328`), and no file under `crates/vigia/tests` constructs one; on 2026-10-19 `lib.rs` held 15 tests that read the crate's own source with `include_str!("lib.rs")`. Found by #420's audit, 2026-09-06; checked against main on 2026-10-19.

## What happens

Every gesture is driven through the public pieces it composes (`commit`, `opening`, `press_at`, `box_route` and the rest). That property has held for every phase. Its price is paid in the design: in #420, twice in one issue, a decision had to be lifted out of `Shell` for no reason except that nothing could reach it where it was.

- `post::context_for` (`crates/vigia/src/post.rs:270`) exists because the rule that a note on a removed line carries its anchor and no lines around it lived inside `Shell::post_note`, where no gate could see it.
- `post::spawn` (`post.rs:293`) exists because the slot is taken before the thread starts and given back when it ends, and that whole act lived inside `Shell::post_note` too.

Both are better where they ended up. The remaining gap is the same shape: `Shell::commit_box` (`lib.rs:1506`) writes the store, reads the note back and posts it, and the only thing holding that order is `the_note_reaches_the_store_before_it_reaches_a_socket` (`lib.rs:3268`), which reads the crate's own source text and asserts that `notes::commit(store, open)` appears before `self.post_note(` inside `commit_box`. That gate is real and it caught a producer mutation, but it is a proxy: it cannot see the footer word arrive, and it cannot see a `Wake` that never gets sent.

## Why it matters

The next gesture will hit the same wall, and the extraction that answers it will be shaped by what the suite can reach rather than by where the code belongs. A reviewer cannot tell an extraction made for the design from one made for the test.

## Ask

A harness that builds a `Shell` over a fixture worktree with a painted frame, applies a gesture, and reads back what the next frame draws and what reached the wake channel. `crates/vigia/tests/writes.rs` already assembles most of the parts (`App`, a `Frame`, `body_layout`, `regions`, a real `Scratch`), so the missing piece is a `Shell` that a test can own rather than one `run` builds and keeps.

The harness shape needs a ruling before it is built, because it changes how every gesture in this repository is tested.

## Done when

- A test can build a `Shell` over a `Scratch` worktree, apply a gesture, and read the next frame and the wake channel.
- `the_note_reaches_the_store_before_it_reaches_a_socket` is replaced by a behavioural test through that harness: committing a note with a registered socket writes the store before the post, the footer shows `sent` or `noted`, and the `Wake::Posted` arrives.
- `SPEC.md` §7 says how a gesture inside `Shell` is tested.

## Background

- Filed because the absence cost #420 two extractions rather than one judgement.
- Filed rather than built because it is a change to how this repository tests every gesture, which is far wider than the issue that found it, and because nothing is blocked: each gesture's decisions are reachable today, at the cost named above.
- The shelf's entry test is whether this would be built if it were not already written down. The original answer: it would be, the third time a decision has to move house to be seen.
- `ROADMAP.md` carries a task row and a deferral-shelf row ("Needs a ruling on the harness shape before it is built. It changes how every gesture is tested."); the Shelf milestone was retired on 2026-10-19 and this issue is now in Phase 13.

**From the roadmap** (Foundation, right after 1.2.0): Let a test build a Shell and drive a gesture through it **Moved from Phase 13** / No test can build a Shell, so a gesture's decisions must move out to be seen. **Moved to Phase 13, 2026-10-19**
<!-- SECTION:DESCRIPTION:END -->

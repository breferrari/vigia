---
id: VIGIA-4
title: Let a test build a Shell and drive a gesture through it
status: Done
assignee:
  - '@breferrari'
created_date: '2026-12-24T17:13:42Z'
updated_date: '2026-12-25T09:00:25Z'
field_updated_at:
  status: '2026-12-25T09:00:25.382Z'
  assignee: '2026-12-25T08:36:31.778Z'
  content: '2026-12-25T09:00:25.382Z'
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
  - at: '2026-12-25T08:36:31Z'
    from: To Do
    status: In Progress
  - at: '2026-12-25T09:00:25Z'
    from: In Progress
    status: Done
    checked: {ac: [1, 2, 3, 4, 5, 6]}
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
- Spec §7 says how a gesture inside `Shell` is tested.

## Background

- Filed because the absence cost #420 two extractions rather than one judgement.
- Filed rather than built because it is a change to how this repository tests every gesture, which is far wider than the issue that found it, and because nothing is blocked: each gesture's decisions are reachable today, at the cost named above.
- The shelf's entry test is whether this would be built if it were not already written down. The original answer: it would be, the third time a decision has to move house to be seen.
- `backlog/docs/Shelf.md` carries a deferral row ("Needs a ruling on the harness shape before it is built. It changes how every gesture is tested."); the Shelf milestone was retired on 2026-10-19 and this issue is now in Phase 13.

**From the roadmap** (Foundation, right after 1.2.0): Let a test build a Shell and drive a gesture through it **Moved from Phase 13** / No test can build a Shell, so a gesture's decisions must move out to be seen. **Moved to Phase 13, 2026-10-19**
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 A test builds a Shell over a scratch worktree, applies a gesture and reads the next frame and the wake channel
- [x] #2 With a registered socket, a committed note is in the store before the post arrives, Wake::Posted arrives and the footer shows sent
- [x] #3 A refused store write keeps the box and posts nothing
- [x] #4 With no session registered, the note is stored and the footer starts with saved
- [x] #5 the_note_reaches_the_store_before_it_reaches_a_socket is gone, and its mutation fails the new tests
- [x] #6 Spec §7 says how a gesture inside Shell is tested
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
Harness shape, approved: a test-only module inside the crate that drives the real `visit`. One turn puts wakes in a new channel, drops its sender and calls `visit`, which handles them as one batch, paints and returns `Quit`. What a gesture sends goes to the pane's own channel, which the test reads. The next frame is read from the bytes the writer thread hands over, with a fixed viewport and no terminal.

Rejected: a hidden public `Shell` (publishes 90 private fields for tests), a `TestBackend` under a cfg as Helix does (every call into the sink needs two versions), calling `commit_box` directly (skips the input arm), a pty child (Unix only, cannot read the wake channel).

Prior art: Helix 25.07.1 calls its production `event_loop_until_idle` with queued events; gitui at 7c538e38 builds the real app in an in-crate test with the watcher off. charmbracelet/x teatest polls output from another thread, and x#212 records that such a wait cannot show the final state or an absence. So turns run on the test's thread, the writer is drained before a read, and "not posted" is proved by a later post arriving alone.

Premises: ratatui-core 0.1.2 asks no size with `Viewport::Fixed` (read, and probed with no tty). `Terminal::resize` on it does, so the harness has no resize and no Ctrl+L. crossterm 0.29.0 on Windows writes escapes when the console takes them, so the test session makes sure of a console. The PR's Windows job checks that.

Files: `Shell::new` takes the literal out of `run`; `Session` holds its takeover as an `Option`, with a test-only `Session::over`; the harness and its tests; `pager.rs`'s test `Scratch` shared; spec §7; the Shelf row removed; one follow-up task for the source-text tests that stay.

Tests: `sent_note_order` and `refused_note_unsent` (Unix, a real socket), `unsent_note_saved` and `batch_paints_once` (every platform). `the_note_reaches_the_store_before_it_reaches_a_socket` goes once they catch its mutation.

Out of scope: the other source-text tests, a harness clock, resize.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Deviation: the harness is shell/tests/drive.rs, not drive.rs in the crate root. VIGIA-1 made the fields of Shell private to shell, so a child of shell sees them with no visibility change.

Deviation: "noted" in Done when reads as "saved", the word the footer uses today. Ruled 2026-12-25, session. User-facing: none.

Deviation: the Shelf row stays. That file says its tables are a record of why each item waited, so a row is history and not a claim about now.

Deviation: a turn ends by hanging up its channel, so a quit reads the same as a plain turn. The harness cannot test a quit, and spec §7 says so.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Shell::new builds the pane for run and for the tests. The harness in shell/tests/drive.rs drives the real visit, one batch per turn, and reads the next frame from the bytes the terminal writer hands over.

Evidence: batch_paints_once and unsent_note_saved cover the harness and a note with no session (AC 1, 4). sent_note_order and refused_note_unsent press the gutter, type and press Enter against a real socket (AC 2, 3). The old source-text test is gone. 12 of 12 mutations fail the tests, posting before the write among them (AC 5). Spec §7 carries the rule (AC 6).

The two socket tests run on Unix only. Left for VIGIA-90: the 16 other tests that read the source of the shell.
<!-- SECTION:FINAL_SUMMARY:END -->

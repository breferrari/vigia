---
id: VIGIA-31
title: Survive a nested worktree removed during a status walk
status: To Do
assignee: []
created_date: '2026-12-24T17:14:46Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/1058
type: task
ordinal: 31000
workflow_history:
  - at: '2026-12-24T17:14:47Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
A status walk panics when a folder that is itself a repository is emptied while it is being read. `gix-dir` 0.33.0 asserts that this cannot happen (`src/walk/readdir.rs`, an `assert_ne!`, so a release build has it too):

```
thread 'gix_status::dirwalk' panicked at gix-dir-0.33.0/src/walk/readdir.rs:263:21:
assertion `left != right` failed: BUG: it shouldn't be possible to classify an empty dir as repository
thread 'vigia-others' panicked at crates/vigia-core/src/git.rs:298:13:
the status walk's thread panicked
```

It classifies the folder first and lists it after. `git worktree remove` of a worktree inside the repository deletes its files between the two.

What a reader would see: the thread that counts the worktrees stops, so the worktree menu no longer updates until `vigia` is started again. The same walk feeds the pane's own diff, and `git.rs` passes the panic on there too.

Seen once, on Windows CI on 2026-12-23, in `marks_remade` ([run](https://github.com/breferrari/vigia/actions/runs/51220740232)), on the branch of #1052, which does not touch the walk. Not reproduced on macOS: 69,629 walks in 40 s with a nested worktree removed and made again beside them.

Done when a walk that meets this ends as an error that the next walk recovers from, with a test, and the fault is reported to `gitoxide`. A search of its issues for the message found none.

**From the roadmap** (Phase 12 — correct at the edges): Survive a worktree removed during its status walk. **Found on #1052**. The pane survives; the report to gitoxide is left (marked in progress)

**Comments on the issue**

*2026-12-23, breferrari:*

Plan (pre-approved by the reader for this run)

**The cause is not the one in the issue.** `gix-dir` 0.33.0 never lists a nested repository: `can_recurse` goes into `Kind::Directory` only. The one folder it lists as `Kind::Repository` is the root of the walk. The root of a linked worktree is always one, because its `.git` is a file and not the repository's own git dir. So the walk that panics is the walk of the worktree being removed, inside the repository or beside it, and the walk of the repository around it never does. Measured on macOS with a linked worktree that holds only `.git`, and a second thread moving that file out and back for 8 s: 5,012 panics in 12,547 walks of the worktree, the first after 1.4 ms, and 0 in 9,935 walks of the repository around it. Beside the repository: 4,564 in 10,287.

**What a reader sees today is an exit.** The pane's panic hook ends the process on every panic that no picture's catch waits for, on any thread. So both threads end `vigia`: the menu's count of a worktree being removed, and the pane's own diff when it is in that worktree. The stopped menu is what a test sees, because tests do not install the hook. To be shown by a test that runs the hook in a child before the fix.

**The change**
- `SPEC.md`: I8 names the second panic that is left to a catch, and the walk section says what the pane does.
- `catch.rs`: `left_to_catch(info)`, which the two hooks in `terminal.rs` ask instead of `catching()`. It is true for a picture's catch, for this one assertion by its message on the `gix_status::dirwalk` thread, and for the `no panic` panics gix raises while joining a thread that already panicked. Every other panic still ends the process.
- `git.rs`: the walk's thread catches that panic and sends an error. Any other goes on as before.
- `worktree.rs`: a walk that ends in that error is taken again, up to four times in a row (corrected while building: once was planned, and a worktree removed and made again can meet it twice). The folder has no `.git` by then, so the same walk succeeds. Without this the existing fallback would list no untracked files and raise an alert that is not true.

**Tests**: `removed_walk` (the race, on the linked worktree and on a submodule: a streamed walk ends as an error, the next one works, the pane's walk never fails), `emptied_walk_keeps_pane` (both hooks, in a child on a pseudo-terminal: no exit and nothing drawn), a unit test that other panics are not left to the catch. `walk_thread` keeps proving that a fault of our own ends the process.

**Not done here**: a change to `gix-dir` itself, or a vendored copy of it, which is a dependency change. gitoxide's main on 2026-12-22 still has the assertion.

*2026-12-23, breferrari:*

The part in this repository is done in 096c1b55 (#1061). A worktree removed while its status is read no longer ends the pane, the menu or `vigia mcp`: the walk is taken again.

The cause was not nesting. The walk that panics is the walk of the worktree being removed, wherever it is, and what a reader saw was an exit, since the panic hook ends the process. `removed_walk` meets the race on macOS, Linux and Windows in CI.

Left open for the report to gitoxide. Its main (15359065) still has the assertion.
<!-- SECTION:DESCRIPTION:END -->

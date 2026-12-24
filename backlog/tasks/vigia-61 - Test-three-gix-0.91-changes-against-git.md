---
id: VIGIA-61
title: Test three gix 0.91 changes against git
status: To Do
assignee: []
created_date: '2026-12-24T17:16:08Z'
labels: []
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/811
type: task
ordinal: 61000
workflow_history:
  - at: '2026-12-24T17:16:09Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Reading gix's source from 0.88 to 0.91 for #810 found three changes a reader could see that no test here reaches. Each was read from the source diff, not reproduced. Each wants a test that compares vigia with git on the same fixture.

- **Branch point in a criss-cross history.** gix-revision 0.53 orders several merge-bases newest first. `Worktree`'s branch-point lookup takes the first, so the "since the branch point" run can start from a different commit than before. Check it against `git merge-base`.
- **A conflict with no "ours" stage.** gix-dir 0.33 counts a conflicted path that has only "theirs" and base stages as tracked, so it should no longer also list as a new untracked file during a merge or rebase.
- **Windows system attributes.** gix-attributes 0.38 reads Git for Windows' system `gitattributes` from `../etc/gitattributes`. Rules there, such as `diff=astextplain`, start to apply on Windows. Needs a Windows run to see what the pane draws.

**From the roadmap** (Phase 13 — testable by construction): Test three gix 0.91 changes against git

**Comments on the issue**

*2026-12-12, breferrari:*

More from the same read, each a change a reader could see, none reached by a test, none reproduced:

- **A directory deleted during a walk.** gix-dir 0.33 skips a directory it cannot read and counts it, where 0.88 failed the whole walk. The pane should list the rest and not raise an error while an agent deletes a tree.
- **A file that shrinks while it is hashed.** gix-status 0.38 reports it as modified, where 0.88 failed the walk.
- **A pack rewritten by `git gc` while the pane reads.** gix-odb 0.88 retries a lookup after a repack reuses pack ids, so fewer reads fail with a missing object.
- **A path that is not UTF-8 on Windows.** gix-path 0.14 returns an error where 0.88 panicked; #810 handles the error at two call sites (`filter.rs`, `watch.rs`), so such a path names no index entry and is not an LFS attributes file.
- **Error wording.** gix-error 0.5 quotes paths with `"` rather than `'`, so error text in the pane changes.

*2026-12-13, breferrari:*

The first three are done in #851: the criss-cross branch point matches `git merge-base` in both date orders, a conflict with no ours stage lists once as a conflict, and on the Windows runner the pane reads Git for Windows' system `gitattributes` (`f.doc` under `diff=astextplain` drew as text). No mismatch with git in any of them. The five in the comment above (a directory deleted mid-walk, a file that shrinks while hashed, a pack rewritten by gc, non-UTF-8 paths on Windows, error quoting) are still open here.
<!-- SECTION:DESCRIPTION:END -->

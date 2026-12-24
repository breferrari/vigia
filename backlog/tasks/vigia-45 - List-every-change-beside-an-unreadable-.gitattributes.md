---
id: VIGIA-45
title: List every change beside an unreadable .gitattributes
status: To Do
assignee: []
created_date: '2026-12-24T17:15:21Z'
labels: []
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/905
type: task
ordinal: 45000
workflow_history:
  - at: '2026-12-24T17:15:23Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
A `.gitattributes` the pane cannot read empties the pane. git warns about it and lists every change.

## Reproduction

```sh
git init -q
mkdir sub
printf '*.txt text\n' > sub/.gitattributes
printf 'one\n' > sub/a.txt
printf 'two\n' > top.txt
git add .
git -c user.name=t -c user.email=t@t commit -qm init
sleep 1
printf 'one\n' > sub/a.txt          # same bytes, stat moved, so the content is read
printf 'two, longer\n' > top.txt
chmod 000 sub/.gitattributes
```

`git status --short` (git 2.56.0), exit 0:

```
warning: unable to access 'sub/.gitattributes': Permission denied
 M sub/.gitattributes
 M top.txt
```

The pane, on main and with #903: the status walk fails with `Permission denied (os error 13)` and no file lists. `unreadable.rs::unreadable_attributes` (from #903) builds this tree and checks only that no phantom row appears.

A ten-line program on gitoxide's main (8a1abee, gix 0.91.0) prints only `error: Permission denied (os error 13)` for this tree. With the file readable again it prints `Some(Modified) top.txt`.

## Where it fails

`gix-status` `index_as_worktree/function.rs`, `stream_worktree_file`: before opening a tracked file to hash it, gix loads its attributes (`attr_stack.at_entry(...)`, about line 613), and an unreadable `.gitattributes` fails that load with an io error that ends the whole walk.

This is the same function as the two cases of GitoxideLabs/gitoxide#3333 (a tracked file that cannot be stat'ed or opened), but a third cause: here the file itself reads fine. A comment on #3333 adds this case, with the same reproduction.

## What the pane should do

List what git lists. That likely needs the pane to tell this failure from the file's own, which #903's comparer already does by opening the file. What then decides the file, and how the pane says once that a `.gitattributes` could not be read (as #866 and #875 do for folders), is for the plan.

**From the roadmap** (Phase 12 — correct at the edges): List every change beside an unreadable `.gitattributes`

**Comments on the issue**

*2026-12-14, breferrari:*

Where this stands after #925 and #926.

Done:

- #925: an ignore or attributes file the walk cannot read is named in an alert, as git warns of it, instead of emptying the pane without a word.
- #926: a folder whose `.gitattributes` cannot be read is left out of the walk, and the rest of the tree lists as git lists it. For the tree in this issue, the pane now lists `top.txt`. Once the file can be read again, the folder comes back with no restart.

Still open:

- A `.gitignore` that cannot be read still costs the untracked list of the whole worktree. Tracked changes list, and the alert says untracked files are not listed. Leaving that folder out does not work, because gix reads the file before the pathspec can drop the folder.
- The folder left out for an unreadable `.gitattributes` is a workaround. git does not leave the folder out: it warns and lists the folder's changes too.

Both last until the gix in use skips a rules file it cannot read, as git does. At that upgrade, `unreadable.rs::attributes_folder_left_out` and `unreadable.rs::ignore_folder_listed` fail, because gix then lists what git lists. The workaround and its alert should go then, and the tests should assert git's whole listing. This issue stays open to track that.

*2026-12-14, breferrari:*

Decided: I'm not waiting for the gitoxide fix to reach a release.

Until it does, the pane names the rule file it could not read in an alert, and:

- for an unreadable `.gitattributes`, it leaves that one folder out and lists every other change;
- for an unreadable `.gitignore`, it lists tracked changes only.

Cost: files inside that folder, or untracked files in the second case, are not listed where git would list them. The alert says so. This comes out again once gix skips unreadable rule files itself.

Two PRs, the naming first.
<!-- SECTION:DESCRIPTION:END -->

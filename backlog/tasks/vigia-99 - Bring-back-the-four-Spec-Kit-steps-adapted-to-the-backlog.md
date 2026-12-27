---
id: VIGIA-99
title: Bring back the four Spec Kit steps, adapted to the backlog
status: Done
assignee:
  - '@breferrari'
created_date: '2026-12-27T11:39:18Z'
updated_date: '2026-12-27T14:46:23Z'
field_updated_at:
  status: '2026-12-27T14:46:23.811Z'
  assignee: '2026-12-27T11:39:29.889Z'
  content: '2026-12-27T14:46:23.811Z'
labels:
  - process
milestone: m-3
dependencies: []
type: chore
ordinal: 83000
workflow_history:
  - at: '2026-12-27T11:39:20Z'
    status: To Do
  - at: '2026-12-27T11:39:29Z'
    from: To Do
    status: In Progress
  - at: '2026-12-27T11:39:36Z'
    checked: {ac: [1]}
  - at: '2026-12-27T11:47:02Z'
    checked: {ac: [2]}
  - at: '2026-12-27T11:47:03Z'
    checked: {ac: [3]}
  - at: '2026-12-27T11:47:04Z'
    checked: {ac: [4]}
  - at: '2026-12-27T11:47:05Z'
    checked: {ac: [5]}
  - at: '2026-12-27T11:47:24Z'
    checked: {ac: [6, 7]}
  - at: '2026-12-27T11:51:13Z'
    checked: {ac: [9]}
  - at: '2026-12-27T11:51:14Z'
    checked: {ac: [10]}
  - at: '2026-12-27T11:51:14Z'
    checked: {ac: [11]}
  - at: '2026-12-27T11:51:15Z'
    checked: {ac: [12]}
  - at: '2026-12-27T11:51:16Z'
    checked: {ac: [13]}
  - at: '2026-12-27T11:52:21Z'
    from: In Progress
    status: Done
    checked: {ac: [8]}
  - at: '2026-12-27T14:43:36Z'
    from: Done
    status: In Progress
  - at: '2026-12-27T14:43:37Z'
    checked: {ac: [14, 15]}
  - at: '2026-12-27T14:46:23Z'
    from: In Progress
    status: Done
    checked: {ac: [16, 17]}
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The tasks, implement, analyze and converge steps of Spec Kit were left out when it was added, and three short skills (split-plan, check-spec, find-gaps) stand in for three of them. The short skills do less than the steps they replace. The four steps come back as Spec Kit 1.5.1 has them, changed only where they read or write tasks. No tasks.md is written: tasks live only in `backlog/`.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 The four stock skills are committed unchanged, and each matches its hash in .specify/integrations/claude.manifest.json
- [x] #2 speckit-tasks creates the feature's tasks in the backlog after the maintainer's yes, and writes no tasks.md
- [x] #3 speckit-implement works through the feature's backlog tasks, and next-task and speckit-implement each say when to use the other
- [x] #4 speckit-analyze reads the feature's tasks from the backlog and changes nothing
- [x] #5 speckit-converge creates what is missing as backlog tasks after the maintainer's yes
- [x] #6 Every rule of split-plan, check-spec and find-gaps is in one of the adapted steps, and the commit that removes the three says where
- [x] #7 No tracked file outside backlog/ names a removed skill, and AGENTS.md and CONTRIBUTING.md name the four steps
- [x] #8 tools/backlog task list --plain lists every task, and the next-task selftest passes
- [x] #9 Every step calls its script in a way that works in a new worktree and without a tasks.md
- [x] #10 An open question of a feature is on a task, and its answer on the task and in the spec
- [x] #11 speckit-analyze and speckit-checklist create a task for each finding the maintainer accepts, and nothing for the rest
- [x] #12 What a plan, an answer or a build decides is recorded in backlog/decisions in the form it has
- [x] #13 AGENTS.md says that a milestone is a phase and not a feature
- [x] #14 The list of what can be taken reads origin/main, and offers no task that is held, changed on a branch, waiting or with an open question
- [x] #15 next-task continues a task by its id, and starts from a title only after a search
- [x] #16 Two agents that claim one task, edit one task or get one id each have one written way out, and none was added as a check, a script or a lock
- [x] #17 The spec, the plan, the tasks and their plan reach main in the pull request of the Shape task
<!-- AC:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
speckit-tasks, speckit-implement, speckit-analyze and speckit-converge are back as Spec Kit 1.5.1 has them, changed where they read or write tasks. split-plan, check-spec and find-gaps are gone, and the commit that removes them says where each rule is. Questions, accepted findings, decisions and the plan of a feature's tasks are in the backlog too. speckit-analyze changes nothing in the spec, the plan or the tasks that exist: it only creates a task for a finding the maintainer accepts. AGENTS.md says what can be taken, who holds a task, and the way out when two agents claim, edit or number the same one. next-task takes a task by its id or a title. Checked in scratch clones: two claims of one task, a task continued by its id, the list with tasks that are held, finished on a branch, waiting or with a question, two edits of one task, one id given twice before and after the merge, a Shape task from start to Done, and each script call with a spec and a plan and no tasks.md. Both selftests pass. The Rust tests were not run.
<!-- SECTION:FINAL_SUMMARY:END -->

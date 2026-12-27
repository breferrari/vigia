# next-task: a task id or a title

The arguments name a task, or work that has no task yet. Start with one `git fetch --prune`. **Where this file and `SKILL.md` differ, this file wins.** Everything it does not say goes as `SKILL.md` says.

## With a task id

Take that task, also when it has the label `waits`: whoever names it knows.

- **It is Done on `origin/main`:** there is nothing to continue. Do not push.
- **It waits for the reader to try something:** do not claim it and build nothing. Record the result, as [What can be taken](../../../AGENTS.md#what-can-be-taken) says.
- **It has a branch**, here or on the remote (`git branch -a --list '*task-<n>' '*task-<n>-*'`): continue it.
- **Else** it is free: run `preflight.sh <n>`, and go on with step 2 of `SKILL.md`.

To continue:

1. Work in its worktree, or make one with `git worktree add ../vigia.<n> <branch>`. Skip the claim, and run `preflight.sh` without the number, because with it the branch you continue is a finding.
2. If the branch is on the remote, bring yours up to date with `git merge --ff-only origin/<branch>`. If that is refused, both sides have work: use `git merge origin/<branch>`.
3. The task says where it stopped. An open question or a missing approval comes first. No plan means step 3, an open criterion step 4, and with every criterion ticked it is step 6.

## With a title

1. Look for it first: `tools/backlog search "<words>" --type task --plain`. If a task for it exists, take that one, as above. If it is In Progress and not yours, it is somebody's work: say so and stop.
2. If there is none, plan it as step 3 of `SKILL.md` says. After the approval, use `git worktree add --detach ../vigia.new origin/main`, create the task there with its criteria and its milestone, and `git switch -c task-<n>` with the id it got. Then claim it as step 4 says.
3. If that push is rejected, only the id is taken. Remove what you made and go back to 1: the other task may be this work. If it is not, the tool now gives a free id.

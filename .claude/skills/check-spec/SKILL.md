---
name: check-spec
description: Check a feature's spec (specs/NNN-name), plan and the constitution against its tasks, and report what does not fit. Use after split-plan and before the first task is taken, or when asked to "check the spec". Changes nothing. Not for comparing the code with the spec, which is find-gaps.
---

# check-spec

It reports and stops. Files and tasks stay as they are, also when the fix is obvious.

1. **Read all of it:** everything in `specs/NNN-name/`, the constitution, and every task of the feature in full. Find the tasks through their `--ref`, because `--search` does not look there. Run this once as it is and once with `--completed`, then `tools/backlog task view N --plain` for each:

   ```sh
   tools/backlog task list --json | node -e 'for (const t of JSON.parse(require("fs").readFileSync(0)).tasks) if (t.references.some(r => r.includes("specs/NNN-name/"))) console.log(t.id, t.status, t.title)'
   ```

   Without a plan or without tasks, say so and stop. Note the commit you read.
2. **Requirements to tasks.** A requirement is every numbered requirement, success criterion, scenario, edge case and table row. Split one that asks for several things into its parts. A part is covered when a task's criterion asks for it, or when a task names its number or its story and the part belongs to what that task's title says. An edge case or table row is also covered by a covered requirement that says the same. A task that only checks the finished program does not cover what has to be built.
3. **Tasks to requirements.** Each task serves a requirement, an invariant or a step of the plan. Each step of the plan has a task.
4. **Tasks to invariants.** For each invariant, find the tasks whose work could break it. Each names it by number in its criteria, because the test of an earlier task covers only what existed then, and one in a later task comes too late. The exception is a test that by its own words covers all code to come, such as one that reads every import.
5. **Contradictions.** Two places that cannot both be true: in the spec, the plan, the constitution or the tasks. A task that promises something which needs work from a task it does not wait for is one too.
6. **Vague wording.** Only where two people could follow every word and build things so different that the maintainer would send one back, and nothing in the spec, the plan, the tasks or what they point to settles it.
7. **Try to refute each finding.** Read both places again and search for the answer elsewhere. Look in `gh pr list --base main` for an open pull request that settles it, and name it. Drop what does not hold.

## The report

Start with the counts: requirements (before splitting), tasks and invariants checked, and from which commit. Then the findings, most serious first: contradictions with an invariant, other contradictions, requirements or steps of the plan without a task, invariants not named, tasks without a requirement, vague wording.

| Finding | Evidence | What happens if it stays |
|---|---|---|
| one sentence | the requirement, task and criterion or invariant by number, with the words that clash or are missing | one sentence |

One cause is one finding, with every task it touches. For invariants not named, that is one finding for each invariant. A finding without evidence, a matter of taste or a better idea is not a finding. If there are none, say "Nothing found" after the counts.

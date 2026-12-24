---
name: find-gaps
description: Compare the code with a feature's spec (specs/NNN-name), plan and the constitution once its tasks are all done, and turn what is missing into tasks after the maintainer's yes. Use when the last task of a feature is merged, or when asked to "find the gaps". Not for checking the tasks before building, which is check-spec.
---

# find-gaps

A task can be done while part of the spec was never built. The spec, the plan, the code and existing tasks stay as they are. The only thing this creates is new tasks.

1. **Check that the feature is done.** `git fetch`, and work in a checkout of `origin/main`. List the feature's tasks with the command in step 1 of [check-spec](../check-spec/SKILL.md). The list also reads other branches, so the task's file in this checkout decides its status, and one without a file here is not done. If any is not done, name it and stop.
2. **List what was asked for:** every numbered requirement, success criterion, scenario, edge case and table row of the spec, split into its parts, every part of the plan, and every invariant its code could break. What is asked for in several places is one part.
3. **Find each part in the code.** Read the code that does it and the test that runs it. A test that could be stricter is not a gap. A task marked done, a comment or the name of a test proves nothing. Run the tests you rely on. For something a person has to measure or try, the evidence is the written result. For how the code is divided, reading it is enough.

   | Verdict | When |
   |---|---|
   | built | the code does it, and a test runs it or a written result shows it |
   | partial | some of it is there, or no test runs it |
   | missing | nothing does it |
   | contradictory | the code does something else than the spec, the plan or an invariant says |

4. **Try to refute each gap.** Search again under other words, and follow the code from where the user starts. Drop what does not hold.
5. **Look for a task that already covers each gap,** in every feature: `tools/backlog task list --json`, the same with `--completed` and with `--archived`, and `tools/backlog draft list --json`. Name an open one in the report and create no second copy. A done one is what failed, so it does not count.
6. **Report** the counts first: parts checked, and how many got each verdict. Then the gaps, most serious first: invariants that are broken or have no test, contradictory, missing, partial. Each has its requirement or invariant by number, the file and line or the test as evidence, the task that was meant to build it, or "no task", and the open task that covers it, if there is one. For something missing, name the file where it belongs and what you searched for. **With no gaps, say that nothing is missing, create nothing and stop.**
7. **Show the maintainer the tasks you would create** (title, criteria, what waits on what) and wait for their yes. No answer is not a yes. Where code and spec contradict each other, ask which one is right, and mark the task that depends on the answer.
8. **Create only what they approved,** one task for each cause:

   ```sh
   tools/backlog task create "Add ..." -d "FR-NNN: what is missing, and where" \
     --ac "something a test or a person can check" --dep vigia-N -m "<phase title>" \
     --ref specs/NNN-name/spec.md
   ```

   A task that touches an invariant names it in its criteria. Then check that each new task is in the list of step 1 once.

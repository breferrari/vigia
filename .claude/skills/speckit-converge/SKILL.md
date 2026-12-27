---
name: "speckit-converge"
description: "Assess the current codebase against the feature's spec, plan, and tasks, then add any remaining unbuilt work as new backlog tasks, after the maintainer's yes, so implement can complete it. Use when the last task of a feature is merged, or when asked to find the gaps. Not for checking the tasks before building, which is speckit-analyze."
compatibility: "Requires spec-kit project structure with .specify/ directory"
metadata:
  author: "github-spec-kit"
  source: "templates/commands/converge.md"
  version: "1.5.1"
user-invocable: true
disable-model-invocation: false
---


## User Input

```text
$ARGUMENTS
```

You **MUST** consider the user input before proceeding (if not empty).

## Pre-Execution Checks

**Check for extension hooks (before convergence)**:

- Check if `.specify/extensions.yml` exists in the project root.
- If it exists, read it and look for entries under the `hooks.before_converge` key
- If the YAML cannot be parsed or is invalid, do not skip silently: tell the user that `.specify/extensions.yml` could not be read (include the parser error) and that no hooks were checked, including any mandatory (`optional: false`) hooks registered there, then continue normally
- Filter out hooks where `enabled` is explicitly `false`. Treat hooks without an `enabled` field as enabled by default.
- For each remaining hook, do **not** attempt to interpret or evaluate hook `condition` expressions:
  - If the hook has no `condition` field, or it is null/empty, treat the hook as executable
  - If the hook defines a non-empty `condition`, skip the hook and leave condition evaluation to the HookExecutor implementation
- When constructing command invocations from hook command names, replace dots (`.`) with hyphens (`-`). For example, `speckit.git.commit` → `/speckit-git-commit`.
- For each executable hook, output the following based on its `optional` flag:
  - **Optional hook** (`optional: true`):

    ```text
    ## Extension Hooks

    **Optional Pre-Hook**: {extension}
    Command: `/{command}`
    Description: {description}

    Prompt: {prompt}
    To execute: `/{command}`
    ```

  - **Mandatory hook** (`optional: false`):

    ```text
    ## Extension Hooks

    **Automatic Pre-Hook**: {extension}
    Executing: `/{command}`
    EXECUTE_COMMAND: {command}

    Wait for the result of the hook command before proceeding to the Goal.
    ```
    After emitting the block above you MUST actually invoke the hook and wait for it to finish before continuing. Run it the same way you would run the command yourself in this agent/session (the invocation may differ from the literal `{command}` id shown above, e.g. a skills-mode agent runs it as `/skill:speckit-...` or `$speckit-...`). Emitting the block alone does not run the hook.

- If no hooks are registered or `.specify/extensions.yml` does not exist, skip silently

## Goal

Close the gap between what a feature's specification, plan, and tasks call for and what the
codebase currently implements. Read `spec.md` with its contracts, `plan.md`, and the feature's tasks in
the backlog, as the **sole source of intent** (with the constitution as governing constraints), assess the current
state of the code, determine which requirements, acceptance criteria, plan decisions, and
existing tasks are unmet, incomplete, or only partially satisfied, and **add each piece
of remaining work as a new, traceable task** to the backlog, so that
`/speckit-implement` can complete it. This command MUST run only after
`/speckit-implement` or `/next-task` has built the feature's tasks, and after `/speckit-tasks` has produced a complete set of them.

This is **not** a diff tool and does **not** track changes. It assesses the present state
of the code relative to the feature's artifacts — no diff, no branch comparison, no history.

## Operating Constraints

**APPEND-ONLY, NEVER REWRITE**: The command's **only** writes are new backlog tasks, after the
maintainer's yes, in a new convergence phase, and the decision when the maintainer rules on a
contradiction. It MUST NOT:

- modify `spec.md` or `plan.md` in any way;
- rewrite, renumber, reorder, change the state of, or delete any existing task (including tasks from a prior
  Convergence phase);
- modify, create, or delete any application code — completing the appended tasks is the
  job of `/speckit-implement`.

When the codebase already satisfies everything, the command MUST leave the backlog
**byte-for-byte unchanged** (create no task), and report a clean result.

**Constitution Authority**: The project constitution (`.specify/memory/constitution.md`) is
**non-negotiable**. Code that violates a MUST principle is the highest-severity finding and
produces a corresponding remediation task. If the constitution is an unfilled template,
skip constitution checks gracefully rather than failing.

## Execution Steps

### 1. Initialize Convergence Context

A new worktree does not know the current feature, and the script stops. Name the feature in front of the call, as [`AGENTS.md`](../../../AGENTS.md#name-the-feature) says.

Run `.specify/scripts/bash/check-prerequisites.sh --json --require-spec` once from repo root and parse JSON for FEATURE_DIR and AVAILABLE_DOCS. Derive absolute paths:

- SPEC = FEATURE_DIR/spec.md
- PLAN = FEATURE_DIR/plan.md
- TASKS = the feature's tasks in the backlog: list them with the command in [`AGENTS.md`](../../../AGENTS.md#the-tasks-of-one-feature), then read each in full
- PLAN_OF_TASKS = the feature's plan of tasks, the document [`AGENTS.md`](../../../AGENTS.md#the-plan-of-tasks) describes (if present)
- CONTRACTS = FEATURE_DIR/contracts/ (if present)
- CONSTITUTION = `.specify/memory/constitution.md` (if present)
The script checks `spec.md` and `plan.md`, so check the tasks yourself.
If `spec.md` or `plan.md` is missing, or the feature has no tasks in the backlog, STOP with a clear, actionable message naming the
prerequisite command to run (`/speckit-specify` for a missing spec, `/speckit-plan` for a missing plan,
`/speckit-tasks` for missing tasks). Do not produce partial output.
For single quotes in args like "I'm Groot", use escape syntax: e.g 'I'\''m Groot' (or double-quote if possible: "I'm Groot").

**Check that the feature is built.** `git fetch`, and work in a checkout of `origin/main`. The list
also reads other branches, so the task's file in this checkout decides its status, and one without
a file here is not done. If a task is not Done, name it and stop, unless the person you work for
asks to go on. A task with the label `waits` does not stop it: name it in the report, and go on.
Tasks you create later go on a branch from there, never on `main` itself.

### 2. Load Artifacts (Progressive Disclosure)

Load only the minimal necessary context from each artifact:

**From spec.md:**

- Functional Requirements (FR-###)
- Success Criteria (SC-###): every one. One that needs building is covered by a build task, and one
  that somebody only has to try or accept by a criterion of a task the reader tries. One that no
  task covers is a gap
- User Stories and their Acceptance Scenarios
- Edge Cases (if present)
- Non-functional requirements and table rows, here and in contracts/

**From plan.md:**

- Architecture/stack choices and technical decisions
- Data Model references
- Phases and named touch-points (files/components the plan says will be created or edited)
- Technical constraints

**From the backlog tasks:**

- Task IDs, and the `phase-N` labels (to compute the next phase number)
- Descriptions, acceptance criteria, phase grouping, and referenced file paths

**From the plan of tasks (if present):**

- Each phase's goal, independent test and checkpoint: what the built feature has to pass

**From constitution (if not an unfilled template):**

- Principle names and MUST/SHOULD normative statements

### 3. Build the Intent Inventory

Create an internal model (do not echo raw artifacts):

- **Requirements inventory**: one stable key per FR-### / SC-### / user-story acceptance
  scenario (e.g. `US1/AC2`), edge case and table row, plus every part of the plan and the constitution principles that
  impose buildable obligations, and every invariant in §3 the feature's code could break. Split an item
  that asks for several things into its parts. What is asked for in several places is one part.
- **Code-scope map**: from the file paths named in `plan.md` and the tasks, plus a keyword
  search for the concepts each requirement describes, derive the set of source files and
  components in scope for assessment. Bound the assessment to these — do **not** infer
  scope beyond what the artifacts define.

### 4. Assess the Codebase and Classify Findings

Include every existing task in the intent inventory, regardless of its status or
Convergence phase: completion claims are not evidence. Verify current behavior against
the spec, plan, tasks, and constitution; for corrective task chains, assess the resulting
behavior, not superseded implementation details. Check both unmet obligations and
implementation that contradicts, exceeds, or falls outside the stated intent.

For each item in the intent inventory, inspect the current code in scope and produce a
`Finding` only where there is a gap. Classify every finding by **gap type**:

- **`missing`**: the required work is absent from the code entirely.
- **`partial`**: the work exists but does not yet fully satisfy the requirement /
  acceptance criterion / plan decision.
- **`contradicts`**: the code does something that conflicts with stated intent or a
  constitution MUST principle.
- **`unrequested`**: the code contains work not called for by the spec, plan, or tasks
  (surfaced for awareness — converge does **not** delete code, it only appends a task to
  review/justify or remove it).

**What counts as evidence:**

- Read the code that does it and the test that runs it: in the crate or in its
  `tests/`. Code that no test runs is `partial`. A test that could be stricter is not a gap.
- A task marked Done, a comment or the name of a test proves nothing. Run the tests you rely on,
  such as `cargo nextest run -p vigia --test notes`.
- For something a person has to measure or try, the evidence is the written result.
- For how the code is divided, reading it is enough.

**Refute each finding** before you record it. Search again under other words, and follow the code
from where the user starts: the command line, a key or a click in the pane, or a call to the note
server. Drop what does not hold.

**Look for a task that already covers it**, in every feature: `tools/backlog task list --json`, the
same with `--completed` and with `--archived`, and `tools/backlog draft list --json`. Name an open
one in the finding, and create no second copy. A done one is what failed, so it does not count.

Each `Finding` records: a stable id, the `source-ref` it traces to, the `gap-type`, a
severity, and a short human-readable description with the evidence (the file and line or the test
observed), the task that was meant to build it, or "no task", and the open task that covers it, if
there is one. For something `missing`, name the file where it belongs and what you searched for.
Findings with one cause are one finding.

**Edge cases:**

- **Little or no code yet**: treat the entire specified scope as `missing` remaining work
  rather than failing.
- **Nothing remains**: produce zero findings and follow the converged branch in Step 7.

### 5. Assign Severity

- **CRITICAL**: violates a constitution MUST principle, or a `missing`/`contradicts` gap
  that blocks baseline functionality of a P1 user story.
- **HIGH**: a `missing` or `partial` gap on a core functional requirement or acceptance
  criterion.
- **MEDIUM**: a `partial` gap on a secondary requirement, or an `unrequested` addition with
  unclear justification.
- **LOW**: minor partial gaps, polish, or low-risk `unrequested` additions.

In this repository, the principles and the invariants of the constitution each count as a MUST. An
invariant the code could break and no test holds is at least **HIGH**. Within a severity, broken or
untested invariants come first, then `contradicts`, `missing`, `partial`, `unrequested`.

### 6. Present the In-Session Findings Summary

Before creating or appending anything, output a compact, severity-graded summary (no file writes yet):

## Convergence Findings

| ID | Gap Type | Severity | Source | Evidence | Remaining Work |
|----|----------|----------|--------|----------|----------------|
| F1 | missing  | HIGH     | FR-008 | Example: no append-only guard detected in path/to/module.py when writing the log | Add append-only enforcement |

**Summary metrics:**

- Requirements / acceptance criteria checked, in parts, and how many are built
- Plan decisions checked
- Constitution principles and invariants checked (or "skipped — template")
- Findings by gap type (missing / partial / contradicts / unrequested)
- Findings by severity

### 7. Append Convergence Tasks (or report converged)

**If there are one or more actionable findings** (`tasks_appended` outcome):

A finding that an open task already covers is not actionable: it is only named.

Show the maintainer the tasks you would create (title, criteria, what waits on what), name the
tasks in the backlog that look the same, because somebody else may have made them, and wait for
their yes. No answer is not a yes. Where code and spec contradict each other, ask which one is
right. If they do not answer now, put the question on the new task that depends on it, with
`tools/backlog task ask`. Record the ruling as a decision, as [`AGENTS.md`](../../../AGENTS.md#decisions) says. Create only what they approved. If they
approve nothing, create nothing, and say that the findings stand.

Then create the tasks, per the append contract:

1. Determine the next phase number `N` (highest existing `phase-N` label of the feature + 1, or 1 if no task has one). The tool gives the task IDs.
2. Give every new task the labels `phase-N` and `convergence`. They mark the new phase.
3. Create one task per approved finding, ordered CRITICAL/HIGH first:

   ```sh
   tools/backlog task create "<imperative title>" -m "<phase title>" -l phase-N,convergence \
     -d "<source-ref> (<gap-type>): what is missing, and the file where it belongs. Purpose: ... Checked against: ..." \
     --ac "something a test or a person can check" --dep vigia-N \
     --ref specs/NNN-name/spec.md --doc doc-N
   ```

   `--doc` is the feature's plan of tasks, if it has one. Do not edit that document: each task says
   the purpose of the new phase, and the checkpoint or test it is checked against.

   The title follows the rule for names in [`AGENTS.md`](../../../AGENTS.md#house-rules), and the
   milestone is a phase of vigia, not of the feature. A task that touches an invariant names it by
   number in its criteria. A finding on one user story also has its label, such as `US1`.

   `<source-ref>` traces the task to its origin: e.g. `FR-003`, `SC-002`,
   `US1/AC2`, `plan: storage decision`, `Constitution I4`.

   `<gap-type>` is one of `missing`, `partial`, `contradicts`, `unrequested`.

   Constitution-violation tasks MUST be emitted first and described as
   `CRITICAL`, with `--priority high`.
4. Never reuse or renumber existing IDs. If a prior Convergence phase exists, add a new,
   separately-numbered one after it — do not touch the old one.
5. Check that each new task is in the feature's list once.
6. If building goes on now, claim the first new task on a branch `task-N` and build it there: its
   pull request brings the others to `main`. If not, put them on a `tasks-` branch of their own, as
   [`AGENTS.md`](../../../AGENTS.md#several-at-once) says, and stop there.

**If open tasks cover every finding that is left**: create nothing, and name
those tasks. This is not `converged`: the work is known, not built.

**If there are no findings** (`converged` outcome):

- Do **not** modify the backlog at all: create no task, and say that nothing is missing.
- Report: **"✅ Converged — the implementation satisfies the spec, plan, and tasks."**
- Include the summary counts of what was checked.

### 8. Provide Next Actions (Handoff)

- On `tasks_appended`: state how many tasks were created, with their ids, under which phase, and
  recommend running `/speckit-implement` to complete them, or `/next-task` for one; note that a follow-up converge
  run will find fewer or no remaining items.
- On `converged`: recommend proceeding to review / opening a PR. No further implement pass
  is needed for this feature's specified scope.

### 9. Check for extension hooks

After producing the result, check if `.specify/extensions.yml` exists in the project root.

- If it exists, read it and look for entries under the `hooks.after_converge` key
- If the YAML cannot be parsed or is invalid, do not skip silently: tell the user that `.specify/extensions.yml` could not be read (include the parser error) and that no hooks were checked, including any mandatory (`optional: false`) hooks registered there, then continue normally
- Filter out hooks where `enabled` is explicitly `false`. Treat hooks without an `enabled` field as enabled by default.
- For each remaining hook, do **not** attempt to interpret or evaluate hook `condition` expressions:
  - If the hook has no `condition` field, or it is null/empty, treat the hook as executable
  - If the hook defines a non-empty `condition`, skip the hook and leave condition evaluation to the HookExecutor implementation
- Report the convergence outcome (`converged` or `tasks_appended`) in-session before listing
  any hooks, so users can decide whether to run optional follow-up commands.
- When constructing command invocations from hook command names, replace dots (`.`) with hyphens (`-`). For example, `speckit.git.commit` → `/speckit-git-commit`.
- For each executable hook, output the following based on its `optional` flag:
  - **Optional hook** (`optional: true`):

    ```text
    ## Extension Hooks

    **Optional Hook**: {extension}
    Command: `/{command}`
    Description: {description}

    Prompt: {prompt}
    To execute: `/{command}`
    ```

  - **Mandatory hook** (`optional: false`):

    ```text
    ## Extension Hooks

    **Automatic Hook**: {extension}
    Executing: `/{command}`
    EXECUTE_COMMAND: {command}
    ```
    After emitting the block above you MUST actually invoke the hook and wait for it to finish before continuing. Run it the same way you would run the command yourself in this agent/session (the invocation may differ from the literal `{command}` id shown above, e.g. a skills-mode agent runs it as `/skill:speckit-...` or `$speckit-...`). Emitting the block alone does not run the hook.

- If no hooks are registered or `.specify/extensions.yml` does not exist, skip silently

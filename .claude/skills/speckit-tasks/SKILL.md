---
name: "speckit-tasks"
description: "Generate actionable, dependency-ordered backlog tasks for the feature based on available design artifacts. Use after the maintainer approves a plan, or when asked to split the plan."
argument-hint: "Optional task generation constraints"
compatibility: "Requires spec-kit project structure with .specify/ directory"
metadata:
  author: "github-spec-kit"
  source: "templates/commands/tasks.md"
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

**Check for extension hooks (before tasks generation)**:
- Check if `.specify/extensions.yml` exists in the project root.
- If it exists, read it and look for entries under the `hooks.before_tasks` key
- If the YAML cannot be parsed or is invalid, do not skip silently: tell the user that `.specify/extensions.yml` could not be read (include the parser error) and that no hooks were checked, including any mandatory (`optional: false`) hooks registered there, then continue normally
- Filter out hooks where `enabled` is explicitly `false`. Treat hooks without an `enabled` field as enabled by default.
- For each remaining hook, do **not** attempt to interpret or evaluate hook `condition` expressions:
  - If the hook has no `condition` field, or it is null/empty, treat the hook as executable
  - If the hook defines a non-empty `condition`, skip the hook and leave condition evaluation to the HookExecutor implementation
- When constructing command invocations from hook command names, replace dots (`.`) with hyphens (`-`). For example, `speckit.git.commit` → `/speckit-git-commit`.
- For each executable hook, output the following based on its `optional` flag:
  - **Optional hook** (`optional: true`):
    ```
    ## Extension Hooks

    **Optional Pre-Hook**: {extension}
    Command: `/{command}`
    Description: {description}

    Prompt: {prompt}
    To execute: `/{command}`
    ```
  - **Mandatory hook** (`optional: false`):
    ```
    ## Extension Hooks

    **Automatic Pre-Hook**: {extension}
    Executing: `/{command}`
    EXECUTE_COMMAND: {command}

    Wait for the result of the hook command before proceeding to the Outline.
    ```
    After emitting the block above you MUST actually invoke the hook and wait for it to finish before continuing. Run it the same way you would run the command yourself in this agent/session (the invocation may differ from the literal `{command}` id shown above, e.g. a skills-mode agent runs it as `/skill:speckit-...` or `$speckit-...`). Emitting the block alone does not run the hook.
- If no hooks are registered or `.specify/extensions.yml` does not exist, skip silently

## Outline

1. **Setup**: Run `.specify/scripts/bash/setup-tasks.sh --json` from repo root and parse FEATURE_DIR, TASKS_TEMPLATE_CONTENT, TASKS_TEMPLATE, and AVAILABLE_DOCS list. `FEATURE_DIR` and `TASKS_TEMPLATE` must be absolute paths when provided. `AVAILABLE_DOCS` is a list of document names/relative paths available under `FEATURE_DIR` (for example `research.md` or `contracts/`). For single quotes in args like "I'm Groot", use escape syntax: e.g 'I'\''m Groot' (or double-quote if possible: "I'm Groot").
   - A new worktree does not know the current feature, and the script stops. Name the feature in front of the call, as [`AGENTS.md`](../../../AGENTS.md#name-the-feature) says.
   - **Approval**: The maintainer has approved plan.md. If not, stop and ask. If a decision that research.md links is still proposed, set it with `tools/backlog decision accept`, or with `tools/backlog decision reject` if the maintainer turned it down. Then tick "The maintainer approved plan.md" on the feature's "Shape" task, with `tools/backlog task edit vigia-N --check-ac <index>`.
   - **No open "Shape" task**: The feature was split before, or it was built before it had one. This run then only adds tasks. It ticks nothing and writes no plan of tasks, and each new task says its own purpose, and the checkpoint or test it is checked against. The tasks go on the branch of the work at hand, or on a `tasks-` branch of their own, as [`AGENTS.md`](../../../AGENTS.md#several-at-once) says. Skip "Write the plan of tasks" and step 8
   - **Tasks that exist**: List the feature's tasks with the command in [`AGENTS.md`](../../../AGENTS.md#the-tasks-of-one-feature). Add what is missing, never a second copy. Then read `tools/backlog draft list --plain`: drafts are work waiting for its moment. If this plan brings that moment, promote the draft in step 6 with `tools/backlog draft promote`, and make it wait on the right task.

2. **Load design documents**: Read from FEATURE_DIR:
   - **Required**: plan.md (tech stack, libraries, structure), spec.md (user stories with priorities)
   - **Optional**: data-model.md (entities), contracts/ (interface contracts), research.md (decisions), quickstart.md (test scenarios)
   - **IF EXISTS**: Load `.specify/memory/constitution.md` for project principles and governance constraints
   - Note: Not all projects have all documents. Generate tasks based on what's available.

3. **Execute task generation workflow**:
   - Load plan.md and extract tech stack, libraries, project structure
   - Load spec.md and extract user stories with their priorities (P1, P2, P3, etc.)
   - If data-model.md exists: Extract entities and constrained fields, including constraints encoded in field types, and map to user stories
   - If contracts/ exists: Map interface contracts to user stories
   - If research.md exists: Extract decisions for setup tasks
   - Generate tasks organized by user story (see Task Generation Rules below)
   - Generate dependency graph showing user story completion order
   - Create parallel execution examples per user story
   - Validate task completeness (each user story has all needed tasks, independently testable)
   - If data-model.md has constrained fields: Verify every constrained field has an explicit, resolving citation to `data-model.md` and its `Entity.field` in at least one implementing task; correct missing or unresolved citations before showing the tasks

4. **Draft the tasks**: Use TASKS_TEMPLATE_CONTENT (from the JSON output above) as the structure. For compatibility with older setup scripts that omit TASKS_TEMPLATE_CONTENT, read TASKS_TEMPLATE instead. Fill with:
   - Correct feature name from plan.md
   - Phase 1: Setup tasks (project initialization)
   - Phase 2: Foundational tasks (blocking prerequisites for all user stories)
   - Phase 3+: One phase per user story (in priority order from spec.md)
   - Each phase includes: story goal, independent test criteria, tests (if requested), implementation tasks
   - Final Phase: Polish & cross-cutting concerns
   - All tasks must follow the strict backlog format (see Task Generation Rules below)
   - Clear file paths for each task
   - Dependencies section showing story completion order
   - Parallel execution examples per story
   - Implementation strategy section (MVP first, incremental delivery)

5. **Show the draft and wait**: Show the maintainer every task (title, milestone, phase, story, file paths, criteria, what waits on what), the dependencies section, the parallel examples, and the implementation strategy. Name the tasks in the backlog that look the same, because somebody else may have made them. Wait for their yes. No answer is not a yes. Until then, write nothing.

6. **Create the tasks**: Create what they approved with `tools/backlog task create`, in execution order, so that each `--dep` can name an id the tool has already given. A question that is still open on the "Shape" task and blocks one of the new tasks moves there: ask it on the new task, and answer the old one with the id of that task.

   A task of the feature that exists already, such as a finding from `/speckit-checklist`, is part of the plan too: name it there before the phases, and link it like the new ones. It keeps the label `finding` and gets no phase label, because findings come first.

   **Write the plan of tasks**: Put the approved draft in a file of its own in a temporary folder, with the structure of TASKS_TEMPLATE_CONTENT: for each phase its purpose or goal, its independent test, its tasks and its checkpoint, then the dependencies, the parallel examples, the implementation strategy and the notes. Each task is its id and title, with no state, no checkbox and no copy of its criteria. Leave out the parts of the template that explain how to fill it. Then create the document, and link every task and the "Shape" task to it in one call:

   ```sh
   tools/backlog doc create "Plan of tasks: NNN-name" -l plan-of-tasks -c "$(cat <file>)"
   tools/backlog task edit vigia-N vigia-M --add-doc doc-N
   ```

   If the feature has a plan of tasks already, leave it as it is: `doc edit` replaces the whole text, and another branch may use it.

7. **Check the result**:
   - Each new task waits for every task it needs, so that of this feature only the ones that can start now have no open dependency
   - Every created task is once in the list of the feature's tasks. Write no tasks.md: tasks live only in `backlog/`
   - Every requirement and every success criterion in spec.md is covered by a task. One that needs building is covered by a build task, and one that somebody only has to try or accept by a criterion of a task the reader tries. Name any that is not

8. **Close the "Shape" task**: Tick "The plan is split into tasks", and each other criterion the spec and the plan meet. A question that is still open on it moves to the task it holds up, or is answered. Then set the task to Done. If a criterion is not met, leave the task open and name it. The spec, the plan, the decisions, the tasks and their plan reach `main` in the pull request of the "Shape" task, so commit them on its branch and push once. Nobody takes a build task of the feature before that pull request is merged. Run `/speckit-analyze` on the same branch, so that what it finds is in there too.

## Mandatory Post-Execution Hooks

**You MUST complete this section before reporting completion to the user.**

Check if `.specify/extensions.yml` exists in the project root.
- If it does not exist, or no hooks are registered under `hooks.after_tasks`, skip to the Completion Report.
- If it exists, read it and look for entries under the `hooks.after_tasks` key.
- If the YAML cannot be parsed or is invalid, do not skip silently: tell the user that `.specify/extensions.yml` could not be read (include the parser error) and that no hooks were checked, including any mandatory (`optional: false`) hooks registered there, then continue to the Completion Report.
- Filter out hooks where `enabled` is explicitly `false`. Treat hooks without an `enabled` field as enabled by default.
- For each remaining hook, do **not** attempt to interpret or evaluate hook `condition` expressions:
  - If the hook has no `condition` field, or it is null/empty, treat the hook as executable
  - If the hook defines a non-empty `condition`, skip the hook and leave condition evaluation to the HookExecutor implementation
- When constructing command invocations from hook command names, replace dots (`.`) with hyphens (`-`). For example, `speckit.git.commit` → `/speckit-git-commit`.
- For each executable hook, output the following based on its `optional` flag:
  - **Mandatory hook** (`optional: false`) — **You MUST emit `EXECUTE_COMMAND:` for each mandatory hook**:
    ```
    ## Extension Hooks

    **Automatic Hook**: {extension}
    Executing: `/{command}`
    EXECUTE_COMMAND: {command}
    ```
    After emitting the block above you MUST actually invoke the hook and wait for it to finish before continuing. Run it the same way you would run the command yourself in this agent/session (the invocation may differ from the literal `{command}` id shown above, e.g. a skills-mode agent runs it as `/skill:speckit-...` or `$speckit-...`). Emitting the block alone does not run the hook.
  - **Optional hook** (`optional: true`):
    ```
    ## Extension Hooks

    **Optional Hook**: {extension}
    Command: `/{command}`
    Description: {description}

    Prompt: {prompt}
    To execute: `/{command}`
    ```

## Completion Report

Output the ids and titles of the created tasks, by phase in execution order, and summary:
- Total task count
- Task count per user story
- Parallel opportunities identified
- Independent test criteria for each story
- Suggested MVP scope (typically just User Story 1)
- The id of the plan of tasks, which has the dependency graph, the parallel examples, and the implementation strategy, as approved
- Format validation: Confirm ALL tasks follow the backlog format (ID, milestone, labels, dependencies, file paths, criteria, reference)

Context for task generation: $ARGUMENTS

The tasks should be immediately executable - each task must be specific enough that an LLM can complete it without context beyond the feature's design documents. This does not require copying those documents into task descriptions.

## Task Generation Rules

**CRITICAL**: Tasks MUST be organized by user story to enable independent implementation and testing.

**Tests are OPTIONAL**: Only generate test tasks if explicitly requested in the feature specification or if user requests TDD approach.

### Backlog Format (REQUIRED)

Every task MUST be created in this form:

```sh
tools/backlog task create "Title" -m "<phase title>" -l phase-N,USn \
  -d "What to do, with the exact file path. Why, and what is not obvious" \
  --ac "something a test or a person can check" \
  --dep vigia-N --ref specs/NNN-name/spec.md
```

**Format Components**:

1. **State**: No checkbox. A new task is To Do, and its status says the rest
2. **Task ID**: The tool gives it (VIGIA-120, VIGIA-121...). Create in execution order, and never pick or reuse one
3. **Parallel**: A task is parallelizable if it touches different files and needs no incomplete task. It then has NO dependency on its neighbours. Every other order is a `--dep`, a shared file included
   - Setup phase: the first task depends on nothing
   - Foundational phase: depends on the setup tasks it needs, and blocks every user story: the first tasks of each story depend on it
   - Polish phase: depends on the stories it covers
4. **Milestone**: `-m` for every task. A milestone is a phase of vigia, listed in `backlog/milestones/`. When none fits, add one after the last
5. **Labels**: `phase-N` for every task you create here, which is the phase inside this feature and not the milestone, and the story label REQUIRED for user story phase tasks only
   - Format: `US1`, `US2`, `US3`, etc. (maps to user stories from spec.md)
   - Setup phase: NO story label
   - Foundational phase: NO story label
   - User Story phases: MUST have story label
   - Polish phase: NO story label
6. **Title**: Short and clear on its own on the board, by the rule for names in [`AGENTS.md`](../../../AGENTS.md#house-rules). A task that adds an invariant has its number in the title
7. **Description**: Clear action with exact file path
8. **Acceptance criteria**: At least one. Each can be checked by a test or by a person
9. **Reference**: `--ref` to the feature's spec.md, before any other. Every later step finds the tasks through it. A `--ref` to another spec is context

**Examples**:

- ✅ CORRECT: `"Create the project structure" -m "..." -l phase-1 -d "Per the implementation plan: ..." --ac "..." --ref ...`
- ✅ CORRECT: `"Implement the authentication middleware" -m "..." -l phase-2 -d "In src/middleware/auth.py ..." --ac "..." --dep vigia-120 --ref ...`
- ✅ CORRECT: `"Create the User model" -m "..." -l phase-3,US1 -d "In src/models/user.py ..." --ac "..." --dep vigia-121 --ref ...`
- ✅ CORRECT: `"Implement UserService" -m "..." -l phase-3,US1 -d "In src/services/user_service.py ..." --ac "..." --dep vigia-122 --ref ...`
- ❌ WRONG: `"Create the User model" --ref ...` (missing milestone, phase and story label, file path, and criteria)
- ❌ WRONG: `- [ ] T001 [US1] Create model` in tasks.md (a second place for the task and its state)
- ❌ WRONG: `"Create the User model" -m "..." -l phase-3,US1 -d "..." --ac "..."` (missing reference: no later step finds it)
- ❌ WRONG: `"Create the model" -m "..." -l phase-3,US1 -d "Create the model" ...` (missing file path)

### Rules of This Repository

- **One pull request.** Each task is one pull request that leaves vigia working. A test that fails until something is built is a criterion of the task that builds it, not a task of its own, also where this file or the template asks for a test task.
- **Invariants.** A task that touches an invariant names it by number in its criteria.
- **What only the reader can try** is a task of its own with the label `waits`, which depends on the build, as [`AGENTS.md`](../../../AGENTS.md#what-can-be-taken) says. Each unchecked fact in the spec's open questions becomes a criterion of one. The task says what to try.

### Task Organization

1. **From User Stories (spec.md)** - PRIMARY ORGANIZATION:
   - Each user story (P1, P2, P3...) gets its own phase
   - Map all related components to their story:
     - Models needed for that story
     - Services needed for that story
     - Interfaces/UI needed for that story
     - If tests requested: Tests specific to that story
   - Mark story dependencies (most stories should be independent)

2. **From Contracts**:
   - Map each interface contract → to the user story it serves
   - If tests requested: Each interface contract → contract test task, parallel to the others, before implementation in that story's phase

3. **From Data Model**:
   - Map each entity to the user story(ies) that need it
   - If entity serves multiple stories: Put in earliest story or Setup phase
   - Relationships → service layer tasks in appropriate story phase
   - data-model.md is the canonical source for field constraints (max/min length, nullable/required, enum values, validation rules), including constraints encoded in field types
   - Cite each constrained field explicitly using `data-model.md` and its exact `Entity.field` in the implementing task description; plain text or links are acceptable when both are unambiguous. A shared implementing task may cite multiple fields
   - Associate each cited field explicitly with its canonical definition. A field mention elsewhere in the task is not a citation merely because other fields in that task cite data-model.md
   - Use citations instead of duplicated constraint prose. Do not require verbatim copies of constraints in tasks. Do not restate unchanged constraints; state a constraint only when the task adds to or narrows the canonical rule, and identify that task-specific addition or narrowing. Task-specific constraints MUST NOT contradict the canonical field definition

4. **From Setup/Infrastructure**:
   - Shared infrastructure → Setup phase (Phase 1)
   - Foundational/blocking tasks → Foundational phase (Phase 2)
   - Story-specific setup → within that story's phase

### Phase Structure

- **Phase 1**: Setup (project initialization)
- **Phase 2**: Foundational (blocking prerequisites - MUST complete before user stories)
- **Phase 3+**: User Stories in priority order (P1, P2, P3...)
  - Within each story: Tests (if requested) → Models → Services → Endpoints → Integration
  - Each phase should be a complete, independently testable increment
- **Final Phase**: Polish & Cross-Cutting Concerns

## Done When

- [ ] The maintainer approved the list, and each approved task is in the backlog once, with its milestone, phase, dependencies, file paths, and criteria
- [ ] The feature's tasks in the backlog have all phases as labels, and their order as dependencies
- [ ] The "Shape" task is Done, and all of it is committed on that task's branch. With no open "Shape" task, the new tasks are pushed on the branch step 1 names
- [ ] Extension hooks dispatched or skipped according to the rules in Mandatory Post-Execution Hooks above
- [ ] Completion reported to user with task count, story breakdown, and MVP scope

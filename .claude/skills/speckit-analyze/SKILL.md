---
name: "speckit-analyze"
description: "Perform a non-destructive cross-artifact consistency and quality analysis across spec.md, plan.md, and the feature's backlog tasks after task generation and before the first task is taken, or when asked to check the spec. Changes nothing, and creates a task only for a finding the maintainer accepts. Not for comparing the code with the spec, which is speckit-converge."
argument-hint: "Optional focus areas for analysis"
compatibility: "Requires spec-kit project structure with .specify/ directory"
metadata:
  author: "github-spec-kit"
  source: "templates/commands/analyze.md"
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

**Check for extension hooks (before analysis)**:
- Check if `.specify/extensions.yml` exists in the project root.
- If it exists, read it and look for entries under the `hooks.before_analyze` key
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

    Wait for the result of the hook command before proceeding to the Goal.
    ```
    After emitting the block above you MUST actually invoke the hook and wait for it to finish before continuing. Run it the same way you would run the command yourself in this agent/session (the invocation may differ from the literal `{command}` id shown above, e.g. a skills-mode agent runs it as `/skill:speckit-...` or `$speckit-...`). Emitting the block alone does not run the hook.
- If no hooks are registered or `.specify/extensions.yml` does not exist, skip silently

## Goal

Identify inconsistencies, duplications, ambiguities, and underspecified items across the three core artifacts (`spec.md`, `plan.md`, and the feature's tasks in the backlog) before implementation. When `data-model.md` exists, also check constrained-field task citations and constraint consistency against it. This command MUST run only after `/speckit-tasks` has successfully produced the feature's tasks.

## Operating Constraints

**STRICTLY READ-ONLY**: Do **not** modify any files or tasks, also when the fix is obvious. The one thing this command may write is a new backlog task for each finding the maintainer accepts in step 8. Output a structured analysis report. Offer an optional remediation plan (user must explicitly approve before any follow-up editing commands would be invoked manually).

**Constitution Authority**: The project constitution (`.specify/memory/constitution.md`) is **non-negotiable** within this analysis scope. Constitution conflicts are automatically CRITICAL and require adjustment of the spec, plan, or tasks—not dilution, reinterpretation, or silent ignoring of the principle. If a principle itself needs to change, that must occur in a separate, explicit constitution update outside `/speckit-analyze`.

## Execution Steps

### 1. Initialize Analysis Context

A new worktree does not know the current feature, and the script stops. Name the feature in front of the call, as [`AGENTS.md`](../../../AGENTS.md#name-the-feature) says.

Run `.specify/scripts/bash/check-prerequisites.sh --json --require-spec` once from repo root and parse JSON for FEATURE_DIR and AVAILABLE_DOCS. Derive absolute paths:

- SPEC = FEATURE_DIR/spec.md
- PLAN = FEATURE_DIR/plan.md
- TASKS = the feature's tasks in the backlog: list them with the command in [`AGENTS.md`](../../../AGENTS.md#the-tasks-of-one-feature), then read each in full
- CONTRACTS = FEATURE_DIR/contracts/ (optional)
- DATA_MODEL = FEATURE_DIR/data-model.md (optional)
- RESEARCH = FEATURE_DIR/research.md (optional)
- QUICKSTART = FEATURE_DIR/quickstart.md (optional)
- CHECKLISTS = FEATURE_DIR/checklists/ (optional)
- Every other file in FEATURE_DIR, read as part of the spec or the plan (optional)
- PLAN_OF_TASKS = the feature's plan of tasks, the document [`AGENTS.md`](../../../AGENTS.md#the-plan-of-tasks) describes (if present)

Optional means that the feature may not have it. **Where it exists, reading it is required.** The script does not list checklists/, so look in FEATURE_DIR yourself.

Note the commit you read. The script checks spec.md and plan.md, so check the tasks yourself. Abort with an error message if any required file is missing or the feature has no tasks in the backlog (instruct the user to run missing prerequisite command).
For single quotes in args like "I'm Groot", use escape syntax: e.g 'I'\''m Groot' (or double-quote if possible: "I'm Groot").

### 2. Load Artifacts (Progressive Disclosure)

Load only the minimal necessary context from each artifact:

**From spec.md:**

- Overview/Context
- Functional Requirements
- Success Criteria (measurable outcomes — e.g., performance, security, availability, user success, business impact)
- User Stories
- Edge Cases (if present)

**From plan.md:**

- Architecture/stack choices
- Data Model references
- Phases
- Technical constraints

**From contracts/ (if present):**

- Numbered rules and table rows

**From the backlog tasks:**

- Task IDs and statuses
- Descriptions and acceptance criteria
- Phase grouping and story (labels)
- Dependencies, which are the order (none between two tasks: they are parallel)
- Referenced file paths

**From data-model.md (if present):**

- Entity and exact field names, canonical source locations, and explicit constraints (max/min length, nullable/required, enum values, validation rules), including constraints encoded in field types
- If absent or no constrained fields exist, constrained-field checks are not applicable; do not invent fields or constraints or fail analysis for the missing optional document

**From research.md, quickstart.md and checklists/ (each one that exists):**

- research.md: the decisions, their rationale, and the alternatives that were turned down
- quickstart.md: the scenarios, what they need, and the results they expect
- checklists/: the items still unticked, and what each one asks about

**From the plan of tasks:**

- The goal, independent test and checkpoint of each phase, the dependencies, and the implementation strategy

**From constitution:**

- Load `.specify/memory/constitution.md` for principle validation

### 3. Build Semantic Models

Create internal representations (do not include raw artifacts in output):

- **Requirements inventory**: For each Functional Requirement (FR-###) and Success Criterion (SC-###), record a stable key. Use the explicit FR-/SC- identifier as the primary key when present, and optionally also derive an imperative-phrase slug for readability (e.g., "User can upload file" → `user-can-upload-file`). Include every Success Criterion. One that needs building is covered by a build task, and one that somebody only has to try or accept is covered by a criterion of a task the reader tries.
- **User story/action inventory**: Discrete user actions with acceptance criteria
- **Task coverage mapping**: Map each task to one or more requirements or stories (inference by keyword / explicit reference patterns like IDs or key phrases)
- **Constrained-field inventory** (when applicable): Record each canonical `Entity.field`, its constraints, and its location in data-model.md; keep identically named fields on different entities distinct
- **Field citation mapping** (when applicable): Map explicit data-model.md references with exact `Entity.field` identities to implementing task IDs and task locations; retain unresolved references and task-stated constraints for the detection passes
- **Constitution rule set**: Extract principle names and MUST/SHOULD normative statements

### 4. Detection Passes (Token-Efficient Analysis)

Focus on high-signal findings. Limit to 50 findings total; aggregate remainder in overflow summary.

#### A. Duplication Detection

- Identify near-duplicate requirements
- Mark lower-quality phrasing for consolidation

#### B. Ambiguity Detection

- Flag vague adjectives (fast, scalable, secure, intuitive, robust) lacking measurable criteria
- Flag unresolved placeholders (TODO, TKTK, ???, `<placeholder>`, etc.)

#### C. Underspecification

- Requirements with verbs but missing object or measurable outcome
- User stories missing acceptance criteria alignment
- Tasks referencing files or components not defined in spec/plan

#### D. Constitution Alignment

- Any requirement or plan element conflicting with a MUST principle
- Missing mandated sections or quality gates from constitution

#### E. Coverage Gaps

- Requirements with zero associated tasks
- Tasks with no mapped requirement/story
- Success Criteria that no task covers: no build task for one that needs building, or no criterion of a task the reader tries for one that somebody has to try or accept
- Each constrained field without an explicit `data-model.md` + `Entity.field` citation in at least one implementing task. Generic document/entity references, bare field names, and test-only references do not count; a shared implementing task may cite multiple fields, including fields implemented before later stories
- Require an explicit association between each cited field and its canonical definition. Mere co-occurrence of a document reference and a field mention is not a citation; for example, task prose setting `Request.SuspendReason` to 500 is not a citation just because the task cites data-model.md for `Request.Remark`
- Report unresolved field citations with their task IDs and locations; they must not be guessed as aliases or counted as coverage for another field. Also report any canonical field left uncovered

- In this repository, also count as a requirement every non-functional requirement, acceptance scenario, edge case and table row, in spec.md and in contracts/. Split one that asks for several things into its parts
  - A part is covered when a task's criterion asks for it, or when a task names its number or its story and the part belongs to what that task's title says
  - An edge case or table row is also covered by a covered requirement that says the same
  - A task that only checks the finished program does not cover what has to be built
- Steps of the plan without a task, and tasks that serve no requirement, no invariant and no step of the plan
- Invariants no task names: for each invariant in §3 of the constitution, find the tasks whose work could break it. Each names it by number in its criteria, because the test of an earlier task covers only what existed then, and one in a later task comes too late. The exception is a test that by its own words covers all code to come, such as one that reads every import

#### F. Inconsistency

- Terminology drift (same concept named differently across files)
- Data entities referenced in plan but absent in spec (or vice versa)
- Task ordering contradictions (e.g., integration tasks before foundational setup tasks without dependency note)
- Conflicting requirements (e.g., one requires Next.js while other specifies Vue)
- Task-stated field constraints that contradict data-model.md, even when a valid citation is present. Compare any clearly identified field's task prose even when its citation is missing; check length, nullable/required status, enum values, and validation rules
- For each field mismatch, identify the exact `Entity.field`, task ID, canonical and task-stated restrictions, and both source locations. Do not flag citation-only tasks or semantically matching paraphrases for omitting/rewording constraint values. Do not invent canonical values when the source restriction is unclear; use the existing ambiguity/underspecification passes for unclear definitions

- Two places that cannot both be true, in the spec, its contracts, the plan, any other file of the feature, the constitution, the tasks or their plan
- A task that promises something which needs work from a task it does not wait for

#### G. Refute Each Finding

- Read both places again and search for the answer elsewhere, the other sections of the spec and [`backlog/decisions/`](../../../backlog/decisions/) included
- Look in `gh pr list --base main` for an open pull request that settles it, and name it
- Drop what does not hold. A finding has evidence: the words that clash or are missing. A matter of taste or a better idea is not a finding

### 5. Severity Assignment

Use this heuristic to prioritize findings:

- **CRITICAL**: Violates constitution MUST, missing core spec artifact, or requirement with zero coverage that blocks baseline functionality
- **HIGH**: Duplicate or conflicting requirement, ambiguous security/performance attribute, untestable acceptance criterion, missing/unresolved constrained-field citations (Coverage), or contradictory task constraints (Inconsistency); retain CRITICAL escalation above
- **MEDIUM**: Terminology drift, missing non-functional task coverage, underspecified edge case
- **LOW**: Style/wording improvements, minor redundancy not affecting execution order

In this repository, the principles and the invariants of the constitution each count as a MUST. For the checks it adds: a requirement part or a step of the plan without a task, an invariant no task names, and a promise without its dependency are **HIGH**, unless CRITICAL applies. A task that serves nothing is **MEDIUM**. An ambiguity is **HIGH** when two people could follow every word and build things so different that the maintainer would send one back, and nothing in the spec, the plan, the tasks or what they point to settles it.

### 6. Produce Compact Analysis Report

Output a Markdown report (no file writes) with the following structure:

## Specification Analysis Report

Start with the commit that was read. Within a severity, contradictions with an invariant come first, then other contradictions, work without a task, invariants not named, tasks without a requirement, and wording.

| ID | Category | Severity | Location(s) | Summary | Recommendation |
|----|----------|----------|-------------|---------|----------------|
| A1 | Duplication | HIGH | spec.md:L120-134 | Two similar requirements ... | Merge phrasing; keep clearer version |

(Add one row per finding; generate stable IDs prefixed by category initial. One cause is one finding, with every task it touches; for invariants not named, that is one finding for each invariant. The location names the requirement, task and criterion, or invariant by number, with the words that clash or are missing. The summary also says what happens if it stays.)

**Coverage Summary Table:**

| Requirement Key | Has Task? | Task IDs | Notes |
|-----------------|-----------|----------|-------|

**Constrained-Field Coverage (when applicable):**

| Field (`Entity.field`) | Canonical Location | Implementing Task IDs | Coverage / Consistency Notes |
|------------------------|--------------------|-----------------------|------------------------------|

Use the existing finding table for field findings, including source locations and actionable recommendations. Field findings share the 50-finding limit and overflow summary; do not change the existing requirement coverage denominator or FR/SC coverage table semantics.

**Constitution Alignment Issues:** (if any)

**Unmapped Tasks:** (if any)

**Metrics:**

- Total Requirements (before splitting)
- Total Tasks
- Principles and invariants checked
- Coverage % (requirements with >=1 task)
- Ambiguity Count
- Duplication Count
- Critical Issues Count

### 7. Provide Next Actions

At end of report, output a concise Next Actions block:

- If CRITICAL issues exist: Recommend resolving before `/speckit-implement`
- If only LOW/MEDIUM: User may proceed, but provide improvement suggestions
- Provide explicit command suggestions: e.g., "Run /speckit-specify with refinement", "Run /speckit-plan to adjust architecture", "Run /speckit-tasks to add a task that covers 'performance-metrics'"

### 8. Offer Remediation

Ask the user: "Would you like me to suggest concrete remediation edits for the top N issues?" (Do NOT apply them automatically.)

Ask also which findings should become tasks. Show the tasks you would create (title, criteria, finding) and wait for the maintainer's yes. No answer is not a yes. A finding that a task already covers gets no second copy: name that task. Then create one task for each accepted finding:

```sh
tools/backlog task create "<imperative title>" -m "<phase title>" -l finding \
  -d "Finding A1 (HIGH), read at <commit>. Evidence: ... What happens if it stays: ... Purpose: ... Checked against: ..." \
  --ac "something a test or a person can check" \
  --ref specs/NNN-name/spec.md --doc doc-N --ordinal <n>
```

The title and the milestone follow the rules of `/speckit-tasks`. It gets no phase label. Give it an `--ordinal` below the feature's first open task, so that it is taken first. `--doc` is the feature's [plan of tasks](../../../AGENTS.md#the-plan-of-tasks), if it has one. Do not edit that document: the task itself says its purpose, and the checkpoint or test it is checked against. A CRITICAL or HIGH finding also gets `--priority high`. Findings nobody accepted create nothing. The new tasks go on the branch of the "Shape" task and reach `main` in its pull request. If that is merged, they go on the branch of the work at hand, or on a `tasks-` branch of their own, as [`AGENTS.md`](../../../AGENTS.md#several-at-once) says.

### 9. Check for extension hooks

After reporting, check if `.specify/extensions.yml` exists in the project root.
- If it exists, read it and look for entries under the `hooks.after_analyze` key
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

    **Optional Hook**: {extension}
    Command: `/{command}`
    Description: {description}

    Prompt: {prompt}
    To execute: `/{command}`
    ```
  - **Mandatory hook** (`optional: false`):
    ```
    ## Extension Hooks

    **Automatic Hook**: {extension}
    Executing: `/{command}`
    EXECUTE_COMMAND: {command}
    ```
    After emitting the block above you MUST actually invoke the hook and wait for it to finish before continuing. Run it the same way you would run the command yourself in this agent/session (the invocation may differ from the literal `{command}` id shown above, e.g. a skills-mode agent runs it as `/skill:speckit-...` or `$speckit-...`). Emitting the block alone does not run the hook.
- If no hooks are registered or `.specify/extensions.yml` does not exist, skip silently

## Operating Principles

### Context Efficiency

- **Minimal high-signal tokens**: Focus on actionable findings, not exhaustive documentation
- **Progressive disclosure**: Load artifacts incrementally; don't dump all content into analysis
- **Token-efficient output**: Limit findings table to 50 rows; summarize overflow
- **Deterministic results**: Rerunning without changes should produce consistent IDs and counts

### Analysis Guidelines

- **NEVER modify files** (this is read-only analysis; step 8 only creates the tasks the maintainer accepted)
- **NEVER hallucinate missing sections** (if absent, report them accurately)
- **Prioritize constitution violations** (these are always CRITICAL)
- **Use examples over exhaustive rules** (cite specific instances, not generic patterns)
- **Report zero issues gracefully** (emit success report with coverage statistics, and say "Nothing found")

## Context

$ARGUMENTS

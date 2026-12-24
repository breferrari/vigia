---
id: decision-1
title: Backlog tasks, user issues
date: '2026-12-24T17:28:31Z'
status: accepted
---
## Context

<!-- SECTION:CONTEXT:BEGIN -->
Tasks were kept twice: as GitHub issues and as rows in a roadmap file that mirrored them. The two disagreed often enough that a check and a repair pass existed only to compare them.
<!-- SECTION:CONTEXT:END -->

## Decision

<!-- SECTION:DECISION:BEGIN -->
Tasks, their order, their state and their questions live in backlog/, one file per task, changed through tools/backlog. A milestone is a phase. A GitHub issue is a report or a request from a user. One the maintainer approves becomes a task that links back, and the issue closes when the task ships. A finding made while working becomes a task, never an issue.

Ruled 2026-12-24, reader. User-facing: none
<!-- SECTION:DECISION:END -->

## Consequences

<!-- SECTION:CONSEQUENCES:BEGIN -->
The roadmap file is gone. Its principles and permanent non-goals are in .specify/memory/constitution.md, and its shelf, pull-forward log and done rows are in backlog/docs/. take-next reads the ready list, and its pre-flight no longer compares two lists. Two checkouts that have not fetched each other can give two tasks one id: a test fails on it and tools/backlog doctor --fix renumbers. Backlog.md is pinned in tools/backlog and needs Node through npx. SPEC.md stays one file for now; splitting it is a later step with its own plan.
<!-- SECTION:CONSEQUENCES:END -->

## Alternatives

<!-- SECTION:ALTERNATIVES:BEGIN -->
Keep the issues as the task list and delete only the roadmap file: one list, but a user's report and an internal task stay mixed in one inbox, and order needs milestones plus labels.
<!-- SECTION:ALTERNATIVES:END -->


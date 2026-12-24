---
id: VIGIA-32
title: Clear agents left listed by older versions
status: To Do
assignee: []
created_date: '2026-12-24T17:14:48Z'
labels:
  - bug
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/1104
type: bug
ordinal: 32000
workflow_history:
  - at: '2026-12-24T17:14:50Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
An agent that finished under 1.7.0 or 1.8.0 can stay listed as working until its session ends, also after vigia is updated. #1101 stops new ones. It does not clear the ones already there. A Claude Code session can run for days.

## Why #1101 left this out

- The record holds nothing that tells such an agent from one at work. A working agent's tool calls do not touch its record either.
- `SubagentStop` and `Stop` carry `background_tasks`, the agents running in the background, by id. An agent running in the foreground is not in it (measured on Claude Code 2.1.357, macOS, 2026-12-23: `[]` while two foreground agents ran). So one that is missing there can still be at work.

## Leads, not checked

- `Stop` of the session itself. No foreground agent of the session can be running then, so an agent missing from `background_tasks` may be done. vigia has no `Stop` hook today, so it needs one more hook in the setup. An agent started by another agent has to be checked.
- The agent's transcript, which Claude Code documents at `subagents/agent-<id>.jsonl` beside the session's. A last entry that is the answer to `SubagentHandback`, with nothing after it for some minutes, looks like the end. vigia reads no transcript today, and the shape of the entries is not documented.

## Done when

- A record left by an older version is finished soon after the update, or this issue says why it cannot be.
- An agent at work is never marked as finished, in the foreground, in the background, or started by another agent.

**From the roadmap** (Phase 12 — correct at the edges): Clear agents left listed by older versions. **Left out of #1101**
<!-- SECTION:DESCRIPTION:END -->

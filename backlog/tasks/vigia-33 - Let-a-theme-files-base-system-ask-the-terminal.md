---
id: VIGIA-33
title: Let a theme file's base = system ask the terminal
status: To Do
assignee: []
created_date: '2026-12-24T17:14:50Z'
labels:
  - enhancement
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/717
type: enhancement
ordinal: 33000
workflow_history:
  - at: '2026-12-24T17:14:52Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
A theme file that says `base = system` gets the `ansi` palette, not `system`, so a reader can't keep `system` without exporting `VIGIA_THEME=system` in their shell profile. Found while rewriting the README's theme section, 2026-10-20. Read in `docs/THEME.md` on main.

## What happens

- `docs/THEME.md`, "Choosing a palette": "`base = system` in a theme file starts from `ansi` too, because a file is read without the answer." The theme file is read before the terminal is asked for its background, its foreground and its sixteen colours, so `system` has nothing to mix from.
- `VIGIA_THEME=system` does ask, because the variable is resolved after the query.
- So the one palette that both matches the reader's own terminal colours and keeps the row washes can't be chosen from the file the README now teaches as the way to set a theme.

## Why it matters

The reader asked that the README guide people to the file rather than to a per-run variable ("we must guide the user to do it proper, with the file"). `system` is the palette a reader who wants vigia to look like their terminal would pick, and today it needs a shell-profile export: the exact workaround the file exists to avoid.

## Constraints

- I7: the terminal query already runs once, after the first paint and before the event reader. Resolving `base = system` must ride that same query and add no second round trip.
- A terminal that doesn't answer, and Windows (where nothing is asked), keep today's behaviour: `system` falls back to `ansi`, stated once.
- Keys a file sets after `base = system` still override the mixed colours. The file says only what it changes.
- No change for a file whose base is `dark`, `light` or `ansi`, or for one with no `base`.

## Done when

- `base = system` in `~/.config/vigia/theme` draws the same palette as `VIGIA_THEME=system` on a terminal that answers, with the file's other keys applied on top.
- A test drives a file with `base = system` plus one override through the query's answer, and asserts both the mixed washes and the override.
- `docs/THEME.md`'s sentence is replaced by the new behaviour, and the README's theme section can name `system` as a base.

**From the roadmap** (Phase 12 — correct at the edges): Let a theme file's `base = system` ask the terminal
<!-- SECTION:DESCRIPTION:END -->

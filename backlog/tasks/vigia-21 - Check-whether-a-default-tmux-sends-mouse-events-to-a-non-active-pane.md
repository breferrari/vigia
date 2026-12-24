---
id: VIGIA-21
title: Check whether a default tmux sends mouse events to a non-active pane
status: To Do
assignee: []
created_date: '2026-12-24T17:14:23Z'
labels:
  - bug
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/188
type: bug
ordinal: 21000
workflow_history:
  - at: '2026-12-24T17:14:24Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Under tmux's default `mouse off`, `vigia` may receive no mouse events at all while it is not the active pane, which is the ordinary arrangement. Read from tmux's source on 2026-08-16 while reversing [#123](https://github.com/breferrari/vigia/issues/123), and **not reproduced**. Spec §11.1 lists "mouse wheel | scroll the region under the pointer" among the shell's gestures, with clicks on a listed file and drags on both scrollbars, and none is qualified by a multiplexer.

## What happens (read, not run)

In tmux's `server-client.c`, `server_client_reset_state` takes its mode from the **active** pane:

```
wp = w->active; s = wp->screen; mode = s->mode;
```

The loop that unions `MODE_MOUSE_ALL` across every pane in the window sits inside a guard on the session's `mouse` option:

```
if (options_get_number(oo, "mouse")) {
        ...
        TAILQ_FOREACH(loop, &w->panes, entry) {
                if (loop->screen->mode & MODE_MOUSE_ALL)
                        mode |= MODE_MOUSE_ALL;
        }
```

And `mouse` defaults to off: `tmux.h` has `#ifndef TMUX_MOUSE` / `#define TMUX_MOUSE 0`.

`vigia` asks for mouse reporting with `crossterm`'s `EnableMouseCapture` (`crates/vigia/src/terminal.rs:73`), which writes `?1000h ?1002h ?1003h ?1015h ?1006h` (`terminal.rs:960-968`). If the reading is right, under a default tmux the outer terminal is never asked for those modes on `vigia`'s behalf while another pane is active. Spec §1 puts `vigia` in a pane beside an AI coding agent and asks for "the live diff, fullscreen, auto-updating, scrollable, mouse-driven, and beautiful." A reader typing to the agent makes the agent's pane active, so `vigia` is the inactive one.

Routing is not in doubt: with `mouse on`, `server_client_key_callback` resolves a mouse key through `cmd_find_from_mouse`, so events go to the pane under the pointer, not the active one. The question is only whether the outer terminal is asked to send them.

## Why it matters

A reader whose wheel, click and drag do nothing in the pane has no way to tell that a multiplexer setting is the reason. It reads as a broken tool.

## Done when

- Reproduced by a person at a terminal, twice: `tmux new-session`, `vigia` in the right-hand pane, focus in the left pane, wheel over the right-hand pane; once at the default and once with `set -g mouse on`. The tmux version and outer terminal are recorded with the result.
- If it holds: spec §11.1 says which mouse gestures survive a default tmux, and the README's mouse paragraph (`README.md:301` area) says that tmux needs `set -g mouse on` for the pane's mouse to work while it is not focused.
- If it does not: the B10 entries in `backlog/decisions/`, which record the reading and point here, record the result instead.

## Background

**Why it is an issue rather than a paragraph.** It was read from source, not reproduced. One `tmux new-session` settles it in a minute.

**Why it was not folded into #123.** The B10 reversal is a ruling about a hover mark. Asserting an unverified mechanism about shipped mouse behaviour inside it would have been the error that ruling exists to correct, and sizing it needs the measurement above. The B10 entries in `backlog/decisions/` record the reading and point here, beside the `focus-events` default (off, `options-table.c`) that ruling was about.

**If it holds**, the honest form is a line in §11.1 saying which gestures survive a default tmux, and possibly a note in the README. Whether anything is done about it is a separate question from whether it is written down: tmux's defaults are not this program's to change.

It is a larger claim than the hover question it was found next to, and it predates B10.

**From the roadmap** (Phase 12 — correct at the edges): Check whether a default tmux sends mouse events to a non-active pane / Under a default tmux, a non-active pane may get no mouse events at all. **Moved to Phase 12, 2026-10-19**
<!-- SECTION:DESCRIPTION:END -->

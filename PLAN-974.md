# Parked plan: #974 (remove this file before the PR)

Not sent yet. Nothing built. The timing probe was a throwaway and is deleted.

## Findings

- `refresh_places` (lib.rs) walks the head page, resolves the branch point, and advances and counts the aside frame, all in `paint`. `extend_places` walks a page in the input handler on the same thread, so it has to move too: the kept walk lives on one `Worktree`.
- Probe, release, this repository, 30 commits: thread spawn plus open 0.5 to 1.8 ms, first page landed 2.8 to 8.2 ms after the press, warm page 1.9 to 3.9 ms, point 0.4 to 0.7 ms, point facts mostly 20 to 46 ms, one read 5.4 ms.
- The point's facts are seen only on the `show` line with the caret on the point row, and in the changes column's width.

## Shape

- A second worker (`vigia-places`) with its own open, owning the page walk and the aside frame. `Counter` unchanged. Started on first open, blocked on `recv` when idle.
- Asks: page (head or resume), facts (standing, staged, hide, svg), close (drop the frame, and the walk only where `Places::frees` says so). Page goes before facts.
- One page ask and one facts ask in flight at a time. A tick while one is in flight leaves `places_stale` set, so nothing queues and list and walk cannot cross.
- Page answers carry a generation bumped on close and on a worktree switch. Facts answers carry the standing and settings they were counted under. An answer that does not match is dropped.
- The held branch point goes with the ask, and the shell keeps the one it already has.
- `current` stays the header's own facts while the pane is live.

## Edges

- `hold_newest` and `mark_seen` must wait for this open's first page, or `new` marks the wrong rows.
- `caret_owed` is spent by `set_places` even when the row is absent: keep it owed until the page lands, unless the reader moved.
- Closing while standing at a commit keeps the walk, or the reopened list restarts and loses that row.
- A failed open in the worker must answer with an error, or the list waits forever.
- The source-text gate in lib.rs over `refresh_places` needs its rules moved.
- SPEC: I4's third exception and the history menu paragraphs in 11.1.

## UI question for the coordinator

On most opens the list is empty until the page lands. Frame one can draw now (with the header's counts) and the branch point row when its name is held, then the commits appear and the box grows about 3 to 8 ms later. Options: (a) exactly that, no word; (b) a dim line where the commits go, so a slow read does not look like a branch with no commits; (c) keep the last first page across a close and correct it, which changes the 2026-12-14 ruling.

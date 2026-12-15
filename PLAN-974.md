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

## Large repositories (2026-12-15, release, warm disk cache, 30 rows, 15 opens each)

| Repository | Commits | First page, first / p50 | Branch point, p50 |
|---|---|---|---|
| vigia | 710 | 19.4 / 2.1 ms | 0.4 ms |
| git/git at master | 83281 | 2.8 / 1.5 ms | 0.2 ms |
| git/git, branch at v2.20.0 | 54132 | 2.7 / 2.6 ms | 249 ms |
| generated, linear | 1000000 | 9.2 / 6.9 ms | 0.1 ms |
| generated, branch 400000 behind | 600000 | 8.9 / 8.5 ms | 979 ms |

The page does not grow with the history. The branch point does, with how far behind the branch is. A cold disk cache was not measured.

## Recommendation

No loading line. Frame one draws now; the page lands within a frame or so. The branch point gets its own ask, so a slow one never holds the commits back, and its row appears when it lands.

## Approved 2026-12-15, with these changes

- The menu's first draw is held for the first page, up to about 50 ms after the key, so the box does not open short and then grow. It is a deadline on the draw: the frame thread does not wait and keys are still read. Dropped if it takes more than a few lines.
- A late branch point row only adds below. The caret and the rows above it do not move.
- Quitting, or the worktree being removed, does not wait for a walk that is running.
- `b` stays as it is here, and moves to the same worker right after, as #989.

## Tests

- `closed_before_answer`: a page that lands after the menu closed changes nothing.
- `head_moved_mid_read`: rows walked from the old `HEAD` are replaced, not kept.
- `late_rows_keep_caret`: the caret stays on its row when the page or the branch point lands.
- `late_page_marks_new`: "new" marks the same commits when the first page is late.
- `standing_walk_kept`: closing while standing at a commit keeps that row.
- `open_failure_said`: a repository that cannot be opened shows its error and does not wait.
- `quit_not_held`: quitting during a slow walk returns at once.
- `slow_point_holds_nothing`: commits land while the branch point is still being found.
- The frame thread makes no history read: the source gate over `refresh_places`, moved to the new rule.

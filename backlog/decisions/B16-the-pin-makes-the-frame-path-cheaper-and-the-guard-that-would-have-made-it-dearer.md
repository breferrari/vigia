---
id: decision-21
title: >-
  B16 — the pin makes the frame path cheaper, and the guard that would have made
  it dearer
date: '2026-12-24T20:33:20Z'
status: accepted
---
The ruling is `SPEC.md` §11.2 B16, and the behaviour is in §11.1. This entry records one defect found by reading, one premise checked instead of inherited, and what a thirteenth key did to the sheet.

**The defect is a literal that stopped meaning what it says.** `View::collect` backs a short screen up so that the diff's last row rests on the bottom. It skips that when the position is already the first one the walk can reach. The test is spelled `view.top != Position::default()`, and `Position::default()` is *file zero, row zero*. That was correct while the walk always started at the first changed file. Under a pin it is wrong, because the first position a pinned walk can reach is the pinned file's own row zero. So on any pinned file but the first, the guard never fires. A pinned file shorter than the pane is `short` on every frame and restarts on every frame. It pays what the guard's own paragraph records: **three walks and six `Frame::diff` calls a frame, against two**. That lands on the file an agent is writing to, which `Frame::diff` re-reads inside the settle margin by design.

Both walks resolve to the same position and draw the same rows. Nothing on screen shows it and no snapshot moves. The only instrument is the frame's own read count, which `tests/single.rs::a_pinned_file_shorter_than_the_pane_walks_once` asserts. It was found by reading the guard's docblock while working out what the pin had to bound. That was luck, not method: nothing was going to go red.

**The general lesson.** A bound written as a type's `default()` reads as *the floor*, but it means *the floor of the old walk*. When a feature narrows what a walk can reach, every such literal is part of the change. Reviewers rarely look twice at the ones spelled `Default::default()`.

**B14's premise was checked, not inherited.** B14 ranks `r` outside the sheet's keep-set, and its **first** stated reason was false: it said `r` cannot fire on the pane that drops it, when no drawable pane drops it at all. The correction is in B14. Ranking `s` at nine raised the same question. This time the answer came from drawn output, not from B14's conclusion. Swept over every width from 20 to 45, the deepest rung a drawable pane reaches is still `from = 7`. So the `NARROW` table now shows both `r` and `s` **kept** at thirty columns, and both reorders remain defence, not behaviour.

**What a key costs, measured twice.** `r` and `s` are the same shape of change with the same shape of cost: every row count moves and no width does. The four reachability boundaries sit at 30, 32, 35 and 38 columns, and neither key moved them. The counts behind them went from 16, 11, 8, 4 to 17, 12, 9, 5, then to 18, 13, 10, 6. Both times they were re-derived from a swept pane, not incremented, because only that notices a boundary that *did* move.

**One number goes the other way.** Every feature added to this pane before had cost the frame path something. A pin removes one of I4's two exceptions from the frames it is on. That exception is the diff's height, counted for every changed file once per tick, and it is the only one a frame with nothing anchored meets. A pinned frame reads its total from the pinned file's span instead. The gate asserts that the **unpinned** frame counted something before it asserts that the pinned frame counted nothing, because a zero over a fixture with nothing to count is not evidence. That is the two-fixture rule §7 states for every other cost claim here.

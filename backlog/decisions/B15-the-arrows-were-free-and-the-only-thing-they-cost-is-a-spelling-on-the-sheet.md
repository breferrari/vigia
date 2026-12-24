---
id: decision-20
title: >-
  B15 — the arrows were free, and the only thing they cost is a spelling on the
  sheet
date: '2026-12-24T20:33:18Z'
status: accepted
---
The ruling is `SPEC.md` §11.2 B15, and the behaviour is in §11.1. This entry holds the trade and a correction.

**The issue's own body made a false claim, and I wrote it.** [#296](https://github.com/breferrari/vigia/issues/296) was filed on 2026-08-24. It said [#272](https://github.com/breferrari/vigia/issues/272) *"would want those arrows if horizontal reading ever lands"*, and offered that as the thing to rule against. #272 asks for **`w`**, a wrap toggle, and needs no arrows. The real conflict is with a **horizontal pan**, which §11.1 declined in the sentence after the one that ruled a long line clipped, not wrapped. (The first draft of this section said "the same sentence". It is the next one.) So the arrows were contested by a rejected alternative, not by an open row, and the ruling was cheaper than the issue suggested. A premise written into an issue reads as settled the next day, and the issue's author is the least likely person to re-check it.

**The one measured cost is the tight spelling of one keys cell.** The sheet's tight keyboard keys field is eleven columns, set by `Space  PgDn`. The arrowed cell `n  →  /  p  ←` is thirteen. Carried at the tight spelling, it would move the keyboard-only rung from **35 columns to 37**, so panes of 35 and 36 would fall to the next rung down and lose their twelve gestures. The whole-table rung does not move either way, because the mouse group's `click a track` is already thirteen.

Losing gestures on two columns of pane for an **alias** is the wrong trade, so the arrows appear at the wide spelling only. That matches the existing convention: `q  Esc  Ctrl+C  Ctrl+D` becomes `q  Esc`, and `g  Home  /  G  End` becomes `g  /  G`. `j  k  ↓  ↑` keeps its arrows because there they cost nothing. The test is the same, and it gives a different answer there.

**No row was added, which is why this diff is small and #295's was large.** An alias goes into an existing cell. So `KEYBOARD` stayed at twelve rows, the counter still counted to seventeen, and every rung height and reachability boundary in §11.1 was untouched. #295 added a row and moved all of them. (**Those numbers are B15's own and are not current.** B16 added `s` the next day and moved them again. The current ones are in §11.1.)

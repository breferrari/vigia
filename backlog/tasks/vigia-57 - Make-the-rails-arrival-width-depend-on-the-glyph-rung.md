---
id: VIGIA-57
title: Make the rail's arrival width depend on the glyph rung
status: To Do
assignee: []
created_date: '2026-12-24T17:15:57Z'
labels:
  - enhancement
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/284
type: enhancement
ordinal: 57000
workflow_history:
  - at: '2026-12-24T17:15:59Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The width from which `r` can draw the file list as a left rail is derived for the block glyph rung only, so on a terminal drawing braille or octants, opening the rail halves the heat strip in both regions. `RAIL_FROM` is 139 (`crates/vigia/src/render.rs:389`), one constant for every rung. `SPEC.md` §11.1: "**The derivation is for the block rung. That is a limit, not a caveat.** … No arrival width is loss-free at every rung. That is arithmetic, not a choice, because the braille plateau that would allow one is empty. [#284] is the row for an arrival width that knows its rung." Found in the fourth audit round of [#252](https://github.com/breferrari/vigia/issues/252), 2026-08-23; checked against main on 2026-10-19.

## What happens

- Both regions read one glance ladder, so a split costs no rung only where both halves, and the undivided pane one column narrower, sit on the same plateau. At `Glyphs::Block` the settled plateau ends at a pane of 138, so the rail is offered from 139 (`SPEC.md` §11.1).
- `Columns::plan` takes the glyph rung. A braille or octant cell draws two buckets per column, so the same table is reached at narrower widths. Per `SPEC.md` §11.1, on such a terminal the stacked ladder climbs at a pane of 119 and is past the settled rung by 133. So at 139 the stacked list is already drawing the wider strip, and pressing `r` there costs twenty-four heat slices for twelve in both regions.
- Measured on 2026-08-23, when the rail arrived on its own at 134:

| pane | Block | Braille | Octant |
|---|---|---|---|
| 133 | 12 slices | **24 slices** | **24 slices** |
| 134 | 12 slices | **12 slices** | **12 slices** |

Not re-measured at 139.

## Why it matters

A reader on a terminal that renders braille, the terminals that render best, loses half the heat strip's resolution the moment they ask for the rail, and nothing on screen says why.

## Ask

Make `RAIL_FROM` depend on the glyph rung, which means the rung has to reach the layout. Today it does not: `Glyphs` is a parameter of `render` and `Painter`, deliberately, and [#159](https://github.com/breferrari/vigia/issues/159) settled that it is a property of the terminal resolved once for the session rather than per-frame chrome. `Body::split` (`render.rs:1839`), `body_layout` (`render.rs:2124`), `diff_height` (`render.rs:2149`) and `App::view` (`crates/vigia/src/app.rs:1311`) would all have to carry it. At filing that was about ninety call sites across fourteen test files (not re-counted). It is an expand-then-contract refactor.

There is no single width that is loss-free at every rung. At braille the settled plateau runs from 48 to 114 planning columns; the rail needs 48 and so does the diff, which is a pane of at least 122, but the stacked layout has already climbed by 119, so the loss-free band is empty. The next braille plateau is the ladder's top, which needed 130 planning columns in each half, a 268-column pane (2026-08-23 figures, derived for the old 134 arrival).

Since [B14](https://github.com/breferrari/vigia/issues/295) (ruled 2026-08-24) the rail is asked for on `r` rather than arriving on its own, so this decides where the gesture can be honoured per rung, not whether a reader is pushed into the rail by widening a pane.

## Done when

- The width from which `r` can draw the rail is a function of `Glyphs`, and at each rung it is a width where crossing into the rail costs neither region a glance rung, or where no such width exists, the cost is stated per rung in `SPEC.md` §11.1.
- `tests/rail.rs::crossing_into_the_rail_keeps_the_pictured_complement_at_every_rung` (`crates/vigia/tests/rail.rs:823`) asserts that no rung falls at the arrival width of each rung, where it now asserts how many fall.

## Background

- What #252 shipped instead: the cost is stated rather than hidden. `SPEC.md` §11.1 records that the derivation is the block rung's and what a dense rung pays, and `crossing_into_the_rail_keeps_the_pictured_complement_at_every_rung` sweeps all three rungs and pins the floor that holds everywhere: no element is taken away, and neither region falls below the complement `assets/preview.svg` draws. Twelve slices is the pictured strip, and twelve is where a dense terminal lands. That gate also asserts the number of rungs that fall, so if the ladder moves, this issue's premise reddens rather than rotting.
- At filing the arrival was 134, "the one width below 328 columns" where splitting cost no rung at `Glyphs::Block`, and the rung above the settled ladder cost 46 columns at braille rather than 52. `SPEC.md` §11.1 now gives 139 as the arrival, 138 as the end of the settled plateau and 338 for the table's top rung.
- Why it is its own row rather than folded into #252: the arrival width is one line, and the signature it needs is not.
- `ROADMAP.md` carries a task row and a deferral-shelf row; the Shelf milestone was retired on 2026-10-19 and this issue is now in Phase 13.

**From the roadmap** (Phase 13 — testable by construction): Make the rail's arrival width depend on the glyph rung / The rail's arrival width is derived at the block rung, and a dense rung climbs earlier. **Moved to Phase 13, 2026-10-19**
<!-- SECTION:DESCRIPTION:END -->

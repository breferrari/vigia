---
id: VIGIA-3
title: Hold the three overlays in one Option<Overlay>
status: To Do
assignee: []
created_date: '2026-12-24T17:13:40Z'
labels:
  - process
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/515
type: task
ordinal: 3000
workflow_history:
  - at: '2026-12-24T17:13:42Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The pane has three overlays (the gestures sheet, the config menu and the position list), and the rule that only one is up at a time is kept by hand in every place that touches them, because each is its own `Option` field. `SPEC.md` §11.1: "**Only one overlay is drawn at a time**: `m` over the sheet replaces the sheet, and `?` over the menu replaces the menu." Nothing in the types says so. Found by the altitude reviewer on [#514](https://github.com/breferrari/vigia/pull/514), 2026-09-11, again on [#518](https://github.com/breferrari/vigia/pull/518) the same day; checked against main on 2026-10-19.

## What happens

The three fields and where they are kept apart:

- `App` holds `sheet: Option<usize>`, `menu: Option<Caret>` and `positions: Option<positions::Caret>` as independent fields (`crates/vigia/src/app.rs:190`, `:193`, `:197`). Each toggle arm clears the other two by name (`app.rs:952-953`, `:1007-1008`, `:1031-1032`).
- `App::apply`'s `Escape` ladder checks `menu` before `sheet` (`app.rs:872-873`).
- `Chrome` repeats the three (`crates/vigia/src/render.rs:551`, `:553`, `:561`).
- `Regions` repeats them again (`crates/vigia/src/input.rs:151`, `:154`, `:156`), with comments ("Never beside the sheet", "Never beside either of the others") where a guarantee should be.
- `Regions::covered` chains three `Option<Sheet>` (`input.rs:230`) and `Regions::selectable` asks three times whether each is `None` (`input.rs:257`). `Regions::hover_at` (`input.rs:300`) repeats the ordering.
- `render` plans three boxes and paints them in a fixed order so a later one cannot cover an earlier one. Nothing asserts that order.
- Two behavioural tests stand in for one compiler guarantee: `crates/vigia/tests/menu.rs:433` `the_menu_and_the_sheet_are_never_both_drawn` and `crates/vigia/tests/standing.rs:1084` `only_one_overlay_is_ever_up`. A fourth overlay needs a third.
- `crates/vigia/src/positions.rs`'s `key_route` (`:283`) and `mouse_route` (`:311`) are near-verbatim copies of `crates/vigia/src/menu.rs`'s (`:305`, `:334`), differing in the route enum's name and in `Flip` against `Pick`. A change to the bounded-mode contract (a new pass-through key, or what a press outside does) is a three-way edit.

## Why it matters

A change that opens a fourth overlay, or edits how one closes, has to find every site above by hand, and the only thing that catches a miss is a regression test written after the fact.

## Ask

One field: `Option<Overlay>`, where `Overlay` is `Sheet(usize)`, `Menu(Caret)` or `Positions(positions::Caret)`, stored once on `App`, once on `Chrome` and once on `Regions`. It collapses the toggle arms to one assignment each, the `Esc` ladder to one guard, `hover_at`'s ordered checks to one match, and `covered` and `selectable` to a direct read. In the same pass, one generic route over a commit type for the bounded modes, mapped to each box's enum at the edge, replaces the duplicated `key_route` and `mouse_route`.

Cost: `App`, `Chrome` and `Regions` each lose fields and gain one. Every test literal that names `sheet:`, `menu:` or `positions:` moves, which is most of `crates/vigia/tests`. `sheet.rs` reads `laid.sheet` throughout and would read `laid.overlay`.

Risk to guard against: #507's most expensive failure mode was three consecutive audit rounds finding defects inside the previous round's fix, all of one class, a recovery path not doing everything the keyed path does. Three fields collapsing into one is that shape exactly.

## Done when

- `App`, `Chrome` and `Regions` each hold one `Option<Overlay>`, and two overlays being up at once cannot be expressed.
- `the_menu_and_the_sheet_are_never_both_drawn` and `only_one_overlay_is_ever_up` are deleted or reduced to a check of the drawing order, because the type now carries the rule.
- `menu.rs` and `positions.rs` share one key route and one mouse route.
- Every existing overlay test passes unchanged in what it asserts.

## Background

- Since [#511](https://github.com/breferrari/vigia/issues/511) the pane had two overlays to choose between; #511 added a second field beside each and kept the invariant by hand, which was the cheapest correct thing in a branch about the menu. Unifying there would have churned `Chrome` and `Regions` across twenty test files and changed the sheet's own published surface inside a PR about something else, which is how a refactor picks up a defect from the change it was folded into.
- The original body predicted: "A third overlay is a shape this spec already invites, and it would multiply all eight sites again." [#508](https://github.com/breferrari/vigia/issues/508) added the position list and it did (comment, 2026-09-11).
- Deferred again out of #508 on this issue's own reasoning: the refactor rewrites the sheet's and the menu's state, neither of which #508 touches.
- One thing #508 shared rather than copied, so the count stayed at eight sites: `MENU_FRAME` and `POSITIONS_FRAME` were the same number under two names with a duplicated hit-test between them, and both are `input::OVERLAY_FRAME` (`input.rs:200`) and `Sheet::row_at` now. The three `target()` copies and the two counters went the same way.
- [#519](https://github.com/breferrari/vigia/issues/519) was filed before this issue was found and is closed as its duplicate.
- `ROADMAP.md` carries a task row and a deferral-shelf row ("A structural refactor across the Shell. Nothing is broken: B22 holds today, by hand."); the Shelf milestone was retired on 2026-10-19 and this issue is now in Phase 13.

**From the roadmap** (Foundation, right after 1.2.0): Hold the three overlays in one Option<Overlay> **Moved from Phase 13** / Three overlays are kept apart by hand in eight places. **Deferred by [#511](https://github.com/breferrari/vigia/issues/511) and again by [#508](https://github.com/breferrari/vigia/issues/508): a refactor of the two that predate the branches that found it.** [#519](https://github.com/breferrari/vigia/issues/519) is its duplicate, filed before this row was found and closed against it. **Moved to Phase 13, 2026-10-19**

**Comments on the issue**

*2026-09-11, breferrari:*

The third overlay arrived. #508 added the position list, and this issue's last line predicted what it would cost: *"A third overlay is a shape this spec already invites, and it would multiply all eight sites again."* It did.

What is now three rather than two:

- `App` holds `sheet`, `menu` and `positions` as independent fields, and each of the three toggle arms clears the other two by name.
- `Chrome` repeats the three. `Regions` repeats them again, and `Regions::covered` chains three `Option<Sheet>` while `Regions::selectable` asks three times whether each is `None`.
- `render` plans three boxes and paints them in a fixed order so a later one cannot cover an earlier one. Nothing asserts that order.
- `crates/vigia/tests/standing.rs::only_one_overlay_is_ever_up` joins `menu.rs`'s equivalent: two behavioural regression tests now stand in for one compiler guarantee, and a fourth overlay needs a third.

And one duplication this issue did not name, because with two boxes it was not yet a pattern: `crates/vigia/src/positions.rs`'s `key_route` and `mouse_route` are near-verbatim copies of `crates/vigia/src/menu.rs`'s, differing in the route enum's name and in `Flip` against `Pick`. A change to the bounded-mode contract, a new pass-through key or a change to what a press outside does, is now a three-way edit. One generic route over a commit type, mapped to each box's enum at the edge, is the same consolidation one layer up and belongs in the same pass.

Deferred again out of #508 on this issue's own reasoning rather than a fresh one: the refactor rewrites the sheet's and the menu's state, neither of which #508 touches. It also carries #507's most expensive failure mode, three consecutive audit rounds finding defects inside the previous round's fix, all of one class, a recovery path not doing everything the keyed path does. Three fields collapsing into one is that shape exactly.

One thing #508 did share rather than copy, so the count is eight sites and not more: `MENU_FRAME` and `POSITIONS_FRAME` were the same number under two names with a duplicated hit-test between them, and both are `input::OVERLAY_FRAME` and `Sheet::row_at` now. The three `target()` copies and the two counters went the same way.

Found again by the altitude reviewer on [#518](https://github.com/breferrari/vigia/pull/518), 2026-09-11. #519 was filed before this issue was found and is closed as its duplicate.
<!-- SECTION:DESCRIPTION:END -->

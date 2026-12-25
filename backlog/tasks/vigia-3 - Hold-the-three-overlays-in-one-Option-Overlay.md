---
id: VIGIA-3
title: Hold the three overlays in one Option<Overlay>
status: Done
assignee:
  - '@breferrari'
created_date: '2026-12-24T17:13:40Z'
updated_date: '2026-12-25T08:29:00Z'
field_updated_at:
  status: '2026-12-25T08:29:00.471Z'
  assignee: '2026-12-25T07:01:39.703Z'
  content: '2026-12-25T08:29:00.471Z'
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
  - at: '2026-12-25T07:01:39Z'
    from: To Do
    status: In Progress
  - at: '2026-12-25T08:29:00Z'
    from: In Progress
    status: Done
    checked: {ac: [1, 2, 3, 4, 5]}
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The pane has three overlays (the gestures sheet, the config menu and the position list), and the rule that only one is up at a time is kept by hand in every place that touches them, because each is its own `Option` field. Spec §11.1: "**Only one overlay is drawn at a time**: `m` over the sheet replaces the sheet, and `?` over the menu replaces the menu." Nothing in the types says so. Found by the altitude reviewer on [#514](https://github.com/breferrari/vigia/pull/514), 2026-09-11, again on [#518](https://github.com/breferrari/vigia/pull/518) the same day; checked against main on 2026-10-19.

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
- `backlog/docs/Shelf.md` carries a deferral row ("A structural refactor across the Shell. Nothing is broken: B22 holds today, by hand."); the Shelf milestone was retired on 2026-10-19 and this issue is now in Phase 13.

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

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 App, Chrome and Regions each hold one Option of an enum with the five overlays, so two being up at once cannot be expressed
- [x] #2 menu.rs and positions.rs share one key route and one mouse route in bounded.rs
- [x] #3 render and regions plan the open overlay through one function
- [x] #4 Tests pin the seven close paths, both key tables and the drawn box, and each goes red under a mutant
- [x] #5 Every existing overlay test keeps its assertions, apart from the two the type replaces
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
### Stale task text

1. **Five overlays.** The task counts three. The worktree menu and the notes list were added after the task was written. Spec 011 §11.1 says "It is one overlay among five". The Done-when line "two overlays being up at once cannot be expressed" is only true if all five go in the enum, so all five do. This adds to the task; nothing is dropped.
2. **Three enums.** One `Overlay` type cannot sit on all three structs: `App` holds carets, `Chrome` holds what is drawn (the rows, the settings, the notes), `Regions` holds screen cells. The plan has one enum per struct, with the same five variants. The guarantee is the same on each.
3. **Diverged key routes.** They are no longer near-copies. The reader made the config menu modal (§11.2 B22: "while it is open a key acts on the menu or does nothing"), and the history list still passes other keys through. The mouse routes are still copies. One shared key route is still possible, with a small function per box for the keys only it owns. Proven below.

The line numbers in the task are also old. The current ones are used here.

### The build

**`App`** (`crates/vigia/src/app.rs`): the fields `sheet`, `menu`, `positions`, `worktrees`, `notes_list` become `overlay: Option<Open>`.

```rust
/// The overlay that is up, with what the pane remembers of it.
enum Open {
    Sheet(usize),
    Menu(Caret),
    Positions(positions::Caret),
    Worktrees(positions::Caret),
    Notes(NotesList),
}
```

- `fn put_up(&mut self, next: Option<Open>)` is the only place that opens or closes one. It runs `outbox.show(false)` when a notes list goes, which today only `close_notes_list` does. Moving a caret inside the open overlay goes through private `menu_mut`, `positions_mut`, `worktrees_mut`.
- `Escape` becomes one arm: `put_up(None)`.
- The public readers keep their names and signatures: `sheet_page`, `menu_open`, `positions_open`, `worktrees_open`, `notes_list_open`, `notes_list`, `positions_caret`, `menu_row`, `close_notes_list`.

**`Chrome`** (`render.rs`): five fields become `pub overlay: Option<Overlay>`, `Overlay::{Sheet(usize), Menu(Menu), Positions(Positions), Worktrees(WorktreeMenu), Notes(NotesMenu)}`, with readers `sheet()`, `menu()`, `positions()`, `worktrees()`, `notes_list()`, each an `Option`.

**`Regions`** (`input.rs`): five fields become `pub overlay: Option<OverlayCells>`, `OverlayCells::{Sheet(Sheet), Menu(Sheet), Positions(Sheet), Worktrees(Sheet), Notes(NotesCells)}`, still `Copy`, with readers of the same names (`notes()` for the notes list) and `OverlayCells::covers`. `covered`, `selectable` and `hover_at` read it once.

**`render` and `regions`**: one `Drawn` enum (a plan per overlay) from one function that both call. `render` paints it and takes `covered` from it; `regions` takes the cells from it. The two lists of plans that must agree today become one, and the paint order between overlays stops existing. The quit question is still painted after it.

**The routes**: new `crates/vigia/src/bounded.rs` with one `Route<T>`, one key route and one mouse route. `menu_route` and `positions_route` keep their signatures and enums and map at the edge. The worktree menu already uses `positions_route`.

**Left out.** The quit question and the note box are not in the enum. §11.1 draws the question "over whatever is drawn", so it is up together with an overlay by rule. The note box is a mode inside the diff (B21), not a box over it.

### What it rests on

- Spec 011 §11.1: "Only one overlay is drawn at a time". §11.2 B22, reader, 2026-09-11 and 2026-12-12: "One overlay at a time, because both are the frontmost drawn thing."
- §11.1 on `q`, reader, 2026-12-15: the question is drawn over whatever is drawn.
- `backlog/docs/Shelf.md:186`: deferred because "Nothing is broken: B22 holds today, by hand". Still true. This is work for the next overlay and fixes no defect. The reader moved it to Phase 13 on 2026-10-19, so the deferral is over.
- vigil: `projects/vigia/README.md` lists the task, `projects/vigia/decisions/b12-the-keymap-moves-to-a-sheet-over-the-pane-not-a-longer-h.md` rules the sheet an overlay, `projects/vigia/notes/vigia Ideas — Config Menu.md` repeats the one-overlay rule. Nothing recorded for or against this refactor. `recall` had no lesson about it.

**Against:** no reader sees a change, and about 25 files move. It continues because the hand-kept list has grown from three to five since the task was filed: `close_overlays`, `worktrees_found`, `covered`, `selectable`, `hover_at`, `render` and `regions` each name all five.

### Prior art

**1. Precedents.** How do other terminal programs hold their overlays, and does one field have a precedent?
- `bottom` 0.16.0, `src/app.rs`: a separate state per dialog and an ordered `if` ladder, `is_in_dialog` being `command_dialog.is_open() || is_showing_help || process_kill_dialog.is_open()`. The same ladder is repeated in the key handlers. That is vigia's present shape and its cost.
- `helix` 25.07.1, `helix-term/src/compositor.rs`: `layers: Vec<Box<dyn Component>>`, events from the front layer back.
- `gitui` v0.28.1, `src/popup_stack.rs`: `stack: Vec<StackablePopupOpen>`, an enum of what to reopen.
- No pinned project was found that holds exactly one optional enum. Only these three were read.
- Changes the plan: a stack is the known alternative, so question 2 had to be asked.

**2. Single slot.** What breaks one? A program that must return to the overlay underneath. gitui moved to a stack for that: PR #1124, merged 2022-02-06, "blame popup can be returned to" and four more. vigia's rule is the opposite, "`m` over the sheet replaces the sheet", and a stack would allow the state this task forbids. Confirms one slot. If the reader ever wants an overlay to return to the one before, this shape has to change.

**3. Variant sizes.** Does an enum with uneven variants fail the lint CI denies? `clippy::large_enum_variant` at 1.100.1 fires when the largest variant exceeds the second largest by more than `enum_variant_size_threshold`, and its docs say "Always measure the change this lint suggests". Measured: no warning on any of the three enums, so nothing is boxed.

### Premises

| Must be true | Answer | Source |
|---|---|---|
| One route can give both boxes exactly today's answers | Yes. The new route equals `menu_route` and `positions_route` on 130,828 events: 112 keys with all 64 modifier sets, 3 key kinds, 14 mouse kinds on a 40 by 20 grid, undrawn, and with no strip, a whole strip and a collapsed strip | measured, in a scratch probe |
| The enums pass clippy unboxed | Yes. `Menu` 216 bytes, `Positions` 488, `WorktreeMenu` 88, `NotesMenu` 440; `Sheet` 46, `NotesCells` 152 | measured, in a scratch probe, with clippy 0.1.100 |
| The structs do not grow | The one field is 488 bytes on `Chrome` (1680 today) and 152 on `Regions` (464 today), in place of five each | measured |
| `hover_at` can ask for the overlay before the header tokens | Yes. Today the worktree menu and the sheet are asked after them. Both boxes start at `area.y + 1` or lower and the tokens are on the header row, so no cell is in both | read: `sheet_plan`, `worktrees_plan`, `name_token` |
| `render` and `regions` can share the worktree plan | Yes. They pass a different notch, and the notch changes only the drawn edge, not the box, the lines or the cells | read: `worktrees_plan`, `WorktreesPlan::target` |
| No test sets two overlays at once | None found among the direct assignments. The compiler refuses the rest | read, then settled by the build |
| Changing public fields of `Chrome` and `Regions` is allowed | On this project a breaking public change goes in a minor release (AGENTS.md, Releasing). The coordinator needs this when picking the next bump | recorded |

**Close paths.** Behaviour the collapse could change by accident. This is the task's own warning, a recovery path that does less than the keyed path. Each stays as it is and gets a test where it has none:

1. `CloseMenu`, `CloseSheet`, `ClosePositions` and `CloseWorktrees` close only their own overlay. A plain `overlay = None` would close another one.
2. `set_listable(false)` closes only the worktree menu. It runs when the last other worktree goes, whatever is open.
3. `-` (`WorktreesPrevious`) switches worktree and closes only the worktree menu, so an open history list or notes list stays up today.
4. Every way out of the notes list ends the agent choice (`outbox.show(false)`).
5. `ToggleMenu` uses up `claude_next` only when it opens, and `?` turns its page before it closes.
6. `PositionsPick` closes the list before `stands`, so no caret is owed.
7. `worktrees_found` opens nothing over another overlay or a note box.

### Checks on the record

- "Only one overlay is drawn at a time" applies word for word. It keeps its sentence; the spec's meaning does not change and no spec edit is planned.
- I1, I2a, I2b and I4 are not touched: no new wake, diff, highlight or read. The frame path does fewer checks. AGENTS.md gives 2.4 ms p50 of 16 ms; I took no measurement in part 1.
- For the coordinator to run alone in part 2: `cargo test --release --test budgets`. It decides whether the frame budget still holds after the change to `render` and `regions`.
- Refusal cited: the Shelf row above, dated 2026-09-11, checked, its reason still true, overruled by the 2026-10-19 move.

### Promises to diff

**Source files**

| File | Change |
|---|---|
| `crates/vigia/src/app.rs` | one field, `put_up`, the arms, `chrome` |
| `crates/vigia/src/input.rs` | `OverlayCells`, `Regions`, `mouse_action` |
| `crates/vigia/src/render.rs`, `render/layout.rs`, `render/overlay.rs` | `Overlay`, `Drawn`, one plan for both callers |
| `crates/vigia/src/render/header.rs`, `render/overlay/{menu,history,worktrees,notes_list}.rs` | read through the readers |
| `crates/vigia/src/bounded.rs` | new, the shared routes |
| `crates/vigia/src/{menu,positions}.rs` | own keys and the mapping; the four private routes and `OUTSIDE_CLOSES` go |
| `crates/vigia/src/lib.rs` | exports, the reads of `regions.*` and `chrome.worktrees` |

**Commits**, each green alone: the pinning tests, the routes, `Regions` with `Chrome` and `Drawn`, `App`, then the backlog file.

**New tests.** Written first, green on today's code. A refactor has no red test for behaviour, so these pin what must not move. Each is then shown red by a mutant in step 6.

- `menu.rs::close_is_its_own`: for every pair of the five overlays, the close action of one leaves the other up (hazard 1).
- `menu.rs::unlisted_leaves_others`: `set_listable(false)` closes the worktree menu and leaves each other overlay up (2).
- `menu.rs::previous_leaves_list`: `-` over the history list switches and leaves the list up (3).
- `notes_list.rs::every_exit_forgets_choice`: `Esc`, `N`, each other overlay's key and `close_notes_list` all set the choice back to Auto (4).
- `menu.rs::menu_keys` and `standing.rs::list_keys`: tables of key, modifier and drawn against the route, covering Shift and Ctrl with arrows, `Esc`, `Tab` and `BackTab`, and undrawn boxes.
- `menu.rs::drawn_box_is_pointed_box`: for each of the five, the cells `render` paints are the cells `regions` reports, at three pane sizes.

**Existing tests**

- `the_menu_and_the_sheet_are_never_both_drawn` and `only_one_overlay_is_ever_up` are deleted: the type now carries what they assert.
- `one_overlay_at_a_time` stays and gains the notes list. It still proves that each key opens its own overlay over another.
- Every other test keeps its assertions. Literals become `overlay: None` and reads become calls, `laid.menu` to `laid.menu()`. Files: `render`, `sheet`, `menu`, `input`, `legibility`, `standing`, `notes_list`, `frames`, `palette`, `marks`, `list`, `rail`, `paint`, `select`, `pictures`, `config`, `quitting`, `notes`, `switch`, `budgets`, as the compiler asks.

**Deviations**: five variants instead of three, three enums instead of one, both explained at the top. None from the spec. Ruled 2026-12-25, session. User-facing: none.

**Out of scope**

- The notes list's own `route` and `quit_route`. The first is a state machine with a picker and a question inside it, and the task names neither.
- `Shell::overlays` in `lib.rs`. It notices that a layout changed and keeps nothing exclusive.
- The event ladder in `lib.rs::run`. Its arms call different `Shell` methods, and `sync_others` runs between two of them.
- Any change in what the pane draws or what a key does.

### Size, review, label

- Estimate: about 450 changed lines in `src`, about 450 in tests, most of them one-word edits. One PR. Not two tasks: the routes are about 150 lines, and the Done-when lists them.
- Review: the full sequence of step 6, because `render` and `regions` are the frame path. About 10 mutants on the seven hazards and the two routes.
- `release`, because paths under `crates/vigia/src/` change. Title: `fix: hold the open overlay in one field`. Release note: `The menus, the lists and the keys sheet now share one way of opening and closing. Nothing changes on screen.`
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Deviation, 2026-12-25: five overlays go in the enum, not three. The worktree menu and the notes list were added after this task was written, and leaving them out would leave two overlays at once expressible.

Deviation, 2026-12-25: one enum per struct, not one shared Overlay type. App holds carets, Chrome holds what is drawn, Regions holds cells. The five variants are the same.

Deviation, 2026-12-25: the shared key route takes a small function per box for its own keys, because the config menu became modal (B22) and the history list still passes other keys through.

Finding, 2026-12-25: the Escape arm in App::apply never named the history list, so Shift+Esc over it did nothing while Esc closed it through the route. close_is_its_own was written first and failed on it. One arm for every overlay fixes it. The tests commit is therefore red on that one test by design, a deviation from 'each commit green alone'.

Deviation, 2026-12-25: notes_list.rs's one_overlay is deleted, because every_exit_forgets_choice asserts the same two things for the menu and for five more exits. undrawn_menu_keys and found_opens_over_nothing are new tests the plan did not name. The header's ladder is now built once per frame in render and once in regions, so opening the worktree menu costs no extra build.

Review, 2026-12-25: /simplify, two-axis and code-review high ran on the branch before the rebase over VIGIA-1. Later code edits were three deleted comments and one renamed parameter. Mutation: 11 of 11 killed, covering the close paths, both routes and the drawn box.

Budgets, 2026-12-25: 48 passed and arrival_holds_the_budget failed at load 98, where its own prose baseline read 17.8ms p50. Alone at load 32 it passed, p99 10.1ms against 16ms.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
**One field**: App, Chrome and Regions each hold one Option of the five overlays.

**One plan**: render and regions both call Drawn::plan, and the header's ladder is built once in each.

**Shared routes**: bounded.rs holds the key route and the mouse route of the config menu and the history list.

**Visible fix**: Shift+Esc closes the history list.

**Public API**: Chrome and Regions lose five fields each and gain overlay. menu::OUTSIDE_CLOSES is gone. The next release is at least a minor.

**Evidence**: workspace suite 3527 passed, 16 skipped. Clippy, doctests and docs clean. 11 of 11 mutants killed. PR #1175.
<!-- SECTION:FINAL_SUMMARY:END -->

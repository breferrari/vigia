---
id: decision-14
title: B10 — what the mark is drawn in, and the contradiction it shipped with
date: '2026-12-24T20:33:04Z'
status: accepted
---
> [!NOTE]
> **Read 2026-08-16 while ruling [#193](https://github.com/breferrari/vigia/issues/193).** The entry above asks whether a hover mark can be *cleared*. This one covers what it is *drawn in*, which the adoption pass got wrong in a way no gate could see. It is here and not in `SPEC.md` because contrast numbers date.

**§5.3 shipped two sentences that contradict each other, written one day apart in the same section.** B10's derivation rules that a mark about an input device *"must be the quietest thing still visible in that region"*. Its reason is *"a glance has to reach the worktree first and the pointer never"*, because the mark can go stale where a recency cannot. The colour paragraph two below it ruled that `Theme::path_hover` sits *"above all three"* recency weights, *"brighter than `Theme::path`'s pulse weight"*. The shell implemented the second sentence, so the pane's most perishable claim was its loudest text. Nothing failed. Every gate over it asserted **separation** from the recency ladder, and the loud form satisfies that perfectly. So eleven green assertions missed the defect, and one reader looking at the screen saw it.

**The correction keeps the sentence that had a reason and drops the one that only had a placement.** Quietness follows from staleness. *Above all three* followed from anti-collision, and the brightness was never what prevented collision. `SPEC.md` §5.3 already named the real channel in the same paragraph: *"it underlines, which is what keeps the two apart where colour runs out"*. It also observed that on `ansi` the brightest path *"has nowhere further to go"*. That observation was treated as a difficulty the brightness had to survive. It is the proof that the brightness was not doing the work.

**The value is `Theme::bar_hover`'s, so the pointer reads as one mark, not two.** A step button, a thumb and a listed path are three surfaces one gesture crosses. Until this ruling, they answered it in two visual languages.

**Measured, not adjusted by eye**, on the same instrument `tests/palette.rs` uses:

| palette | value | against the pane | for comparison |
|---|---|---|---|
| `dark` | `#a8b1bb` | **8.71:1** on `#0d1117` | `path_live`'s `#e6edf3` is brighter, `path_cold`'s `#7d8590` dimmer |
| `light` | `#3d4650` | **9.59:1** on white | quieter here means *lighter* than `path`'s `#1f2328`, which is the same rule pointed the other way |
| `ansi` | `Gray` | not measurable, and that is the point | it **equals** `path_cold`'s foreground, so the underline is the whole separation |

Read the `ansi` row carefully. The sixteen names hold nothing between colour 8 and `Gray`, so a quiet mark on that palette is exactly the cold rung's colour. A reader hovering an already-cold file sees only the underline change. That is a real narrowing, and it is accepted openly. It is the case §5.3 names the underline for, and the alternative is the loud form that ranked the pointer above the worktree.

**This is the third time B10 teaches the same lesson, in a new shape.** The first two times, a *reason* expired. This time, two reasons never agreed. A section can contradict itself while every test passes, because tests assert against the implementation, and the implementation can follow only one of the sentences. **When a document rules twice on one thing, read the second ruling as a claim to check, not as a restatement.**

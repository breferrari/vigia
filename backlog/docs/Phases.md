---
id: doc-5
title: Phases
created_date: '2026-12-24T20:44:09Z'
---
## 8. Phases

Live status is in [`backlog/`](backlog/), one file per task. This section is the shape. The backlog is the state. Work is taken one task at a time via `.claude/skills/next-task/`.

**Phase 1 — core engine.** `vigia-core` plus a `main` that prints frame timings. Prove `gix` gives working-tree-vs-index diffs at the fidelity and speed needed. It is the least-precedented dependency in the stack and everything sits on it. Land **I1, I2a, I4, I7, I9**, each gated. No TUI.

**Phase 2 — minimum monitor.** ratatui + crossterm shell. Follow mode (I5), scroll, mouse, exit safety (I8), 40-column layout (I6). Plus **I2b** (needs `syntect`) and **I3** (soak). Snapshot suite.

**Phase 3 — glanceability.** Section 5, plus theming.

**Phase 4 — the artifacts tell the truth.** The public surfaces (README, mockup, spec, tracker) agree with the code and with each other.

**Phase 6 — measured, not assumed.** Claims that outran their evidence get their measurement: the workload the thesis is about, the window I3's budget names, the default-view ruling a week of use decides. **Closed 2026-08-07, with the two rows that need a *duration* moved to the Shelf rather than finished**. The workload's own window accrues one session at a time, and the default-view ruling waits on it. A milestone that cannot close until somebody has used the tool for a week is a calendar rather than a queue. The measurement each row was blocking has been taken. What neither row has is repetition.

**Phase 7 — distribution.** `cargo-dist`, crates.io publish, personal Homebrew tap, prebuilt binaries on GitHub releases.

**Phase 8 — look and feel.** Layout, colour, keys and chrome. It comes after distribution on purpose: the minimal real thing ships first, and polish lands as post-release momentum guided by the real-use evidence rather than ahead of it. **Missing from this list until 2026-08-09**, when [#12](https://github.com/breferrari/vigia/issues/12) corrected the README's phase table and found the same gap here. That is the drift the parenthetical below already records, one phase later: this section is the shape and the backlog's milestones are the authority on numbering, so a phase that exists there and not here means this file is behind again.

**Phase 9 — pictures.** A changed image, SVG or PDF shows what changed, in any terminal, without the pane stopping being a monitor.

**Phase 10 — current Rust.** The code uses what the latest stable Rust offers, where that is simpler, faster or more exact.

**Phase 11 — off the paint.** Work whose cost grows with a file's or the repository's size moves off the frame path, and every number is measured on a real repository.

**Phase 12 — correct at the edges.** Every file, path, terminal, theme and note a reader meets is drawn and reported right.

**Phase 13 — testable by construction.** Every gesture, table and status seam can be tested and is derived rather than audited.

**Phase 14 — the instruments.** The take-order, the workflow gates and publishing hold by mechanism, not by reading.

**Every open task sits in a phase**, so the take-order reaches all of it. A phase's milestone says which release ships it. *Ruled 2026-10-19, reader.* User-facing: none.

*(This list said "Phase 4 — distribution, Phase 5 — deferred items" until 2026-08-05, a whole phase-numbering behind the roadmap it defers to. The pre-flight cannot see this file's own phase prose, because it compares invariant tokens. So the drift sat here across two renumberings. This section is the shape. The backlog is the state and the authority on numbering.)*


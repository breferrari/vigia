# vigia Constitution

## Principles

Each of these is a filter you can quote back at a proposal to kill or delay it. If a line here cannot do that, it is ornament and is to be cut.

1. **Monitor, not reviewer.** If a change makes vigia a better tool to *sit down and review with*, at the cost of being correct-while-ignored, it is wrong.
2. **The budgets are the product.** A feature that cannot hold the frame budget is not a feature, it is a regression with a changelog entry.
3. **An invariant without a failing test is a wish.** Nothing counts as landed until a test fails when it is violated.
4. **Pure Rust, no C toolchain.** Any dependency pulling `cc`, `cmake` or `bindgen` breaks static Linux builds and Windows tier-1. That is a spec change, argued in the spec, never an implementation detail.
5. **Measure, never assume.** A type signature is not evidence. A single green run is not evidence. Numbers or it did not happen.

## Non-goals, permanent

Not "later". Never. Listed so the debate does not have to recur.

- **Staging, committing, rebasing.** Reviewer-class, and each, if built, costs an invariant. Use a git client.
- **AI features of any kind.** The tool watches files, and it carries the reader's own words to the agent beside it. It never calls a model, and it does not summarise, explain or judge what it watches.
- **Remote git operations.** No fetch, no push.
- **A GUI.** Terminal only.

## 0. How to read this document

Source of truth means: **what must hold now**. It does not mean every sentence is beyond question. The difference has cost real features more than once, so it is written down here where every reader passes.

- **A ruling is its reason plus a date.** The reason, not the sentence, is the authority. Before citing a ruling to refuse or constrain something, re-read the reason and check that it is still a fact. A citation without that check is only an opinion.
- **A refusal that names an absence expires fastest.** *"No API reports that"*, *"the takeover does not enable X"*, *"no font carries it"*. Dependencies add things, terminals add things, and nobody re-reads a refusal when they do. Two features here were declined for a year on absences that had stopped being true (§11.2 B10 is one). One more was declined on a fact about fonts that was quoted as a fact about rendering (§5.3, corrected by [#318](https://github.com/breferrari/vigia/issues/318)). Check the world, not the memory of it. Read the dependency's source in the registry cache, and search the web.
- **An invariant is load-bearing, and whether it reaches the case in front of you is a fresh question every time.** Quote the row's own words. I1's budget is *0 wakeups while idle*. Nothing a reader's hand is doing is idle.
- **A budget cited as a reason arrives with its current headroom** or it is not an argument. "This costs a wake" means nothing beside "2.4ms of a 16ms frame".
- **Research rows start from the world and then diff against this file**, not the other way round. Reading the rulings first anchors the survey to what was already decided, which is how a document that records yesterday's ceiling becomes tomorrow's.
- **When a reason collapses, the question reopens.** It does not get a fresh reason for the same conclusion ([#123](https://github.com/breferrari/vigia/issues/123) is the case that taught this).
- **A ruling can be withdrawn, and `backlog/docs/Revocations.md` is where that is said.** If a ruling is deleted silently, the next reader cannot tell a reversal from an accident. So a withdrawal keeps the old text verbatim and names who ended it.

---

## 1. Problem

Running a full git TUI in a pane beside an AI coding agent, to watch changes as they land, is the wrong tool. A multi-panel git client spends the pane on branches, commits, stashes and status. In a pane already halved against the agent, every panel is a few lines tall and names truncate.

What is wanted: **the live diff, fullscreen, auto-updating, scrollable, mouse-driven, and beautiful.** Nothing else.

## 2. Product class — the load-bearing decision

`vigia` is a **monitor**, not a reviewer. That single distinction generates every budget below, and the budgets are the product.

| | Reviewer | **Monitor (`vigia`)** |
|---|---|---|
| How it starts | Launched per review | Already open |
| Interaction | The point | Rare or never |
| Correct when untouched | No | **Required** |
| Runtime | Minutes | **Days** |
| Latency budget | Seconds | **A frame** |

`btop` is the reference for what monitor-class feels like: you read state from shape and colour, glance away, glance back, and never configure anything.

Design rationale beyond this section is recorded outside the codebase. Call `recall` when a decision needs it.

## 3. Invariants

Tests refer to these invariants by number. Each invariant has a test that fails when it is violated. An invariant without such a test does not count.

Budgets are **absolute**. Each one is set on its own terms, not relative to another tool.

| # | Invariant | Budget | How it is proven |
|---|---|---|---|
| **I1** | Redraw is **event-driven**, never driven by a timer that runs on its own. No filesystem event and no git index change means no work. See the I1 paragraph below. | **0 wakeups** while the history window is empty, the state of a monitor left open overnight. While the window holds a sample: **at most one wake per `HISTORY_SAMPLE`**, and at most `HISTORY_SAMPLES` wakes after any burst, because the window drains. While a file that moved is inside the settle margin: **one wake**, at the margin's end after the last move | CPU sampled over a 60s idle window, **entered with the history window already empty**. Assert no render calls. Each clock also has a structural gate that asserts the loop's wait has no timer when nothing is held: `nothing_held_means_no_timer_at_all` for the loop, `an_empty_window_and_nothing_held_means_no_timer_at_all` for the ageing clock, and `a_settled_worktree_and_nothing_held_means_no_timer_at_all` for the settle clock |
| **I2a** | **Re-diffing is incremental.** The frame path never re-diffs a file that did not change. | Re-diff cost is proportional to what changed, **not** to worktree size | Assert the re-diff count and byte count for a single-line edit, across **two** fixtures that differ only in changed-file count. One fixture cannot prove it: see §7 |
| **I2b** | **Re-highlighting is incremental.** Only changed hunks are re-parsed. | Re-parse cost is proportional to edit size, **not** to file size | Assert the re-parse count and byte count for a single-line edit, across **two** fixtures that differ only in file size. One fixture cannot prove it, for the same reason as I2a: see §7 |
| **I3** | **Resources stay flat over days.** RSS, file handles and temp files do not grow without bound. | **RSS drift < 5%** over 24h. **Zero** temp files retained | A soak drives synthetic edits through the whole pipeline and samples RSS a fixed number of times across the window. It runs on a schedule, not per commit. The scheduled window is shorter than 24h for a reason outside this project: see [`backlog/decisions/`](backlog/decisions/) and §7 |
| **I4** | **Streams, never buffers.** A frame **builds** only what it draws. Diffs, highlighting and reads of file *content* follow the window, never the worktree. See the I4 paragraph below for the exceptions. | **First paint < 100ms** on a 100k-line diff. **Counting the height < 16ms** on the same fixture | `criterion`, gated in CI. The counting bound is in `crates/vigia/tests/reads.rs`. `what_a_row_exact_scrollbar_would_cost` records the measurement the third exception was admitted on |
| **I5** | **Correct with zero interaction.** The pane follows the newest change and scrolls to it, untouched. | — | Scripted edit sequence, snapshot of the frame, no input given |
| **I6** | **Legible at 40 columns.** No horizontal overflow, and no label truncated until it is useless. | — | Snapshots at 40, 80 and 120 columns. Structural gates in `crates/vigia/tests/legibility.rs` sweep every width from 1 to 120: no row over-occupies, no hint is cut in half, and every label that lost characters says so |
| **I7** | Startup to first paint is imperceptible. **The first frame draws the diff without colour.** No frame ever parses under a grammar that has not been compiled. | **< 50ms** to first paint, and **< 16ms** for the frame that meets a new grammar | `crates/vigia/tests/first_paint.rs` for the first paint, and `crates/vigia-core/tests/warm.rs` for the grammar rule. See the I7 paragraphs below |
| **I8** | The terminal is restored on **every exit the process can observe**. See the I8 paragraph below. | — | The takeover order and its exact inverse, the partial-failure unwinding, a panic-hook test, escape sequences checked against DEC's own numbers, and a two-process gate that signals a child and reads back what its guard wrote |
| **I9** | Steady-state frame time holds 60fps under continuous edits. | **< 16ms** p99 | Gated over the **frame path**, not the primitives: a settled frame, one line rewritten before each frame, every file materialised. The caller-side gate **paints as well as collects**, for the reason §7 gives. `criterion` tracks the same shape |
| **I10** | **Glanceability history is bounded.** Churn history has a fixed window and a fixed cap on tracked paths. A path that ages out of the window is dropped entirely. | **≤ 256 paths**, **≤ 120s**, whatever the session changed | Structural, in `crates/vigia-core/tests/history.rs`. A fixture records **10,000** distinct paths and asserts that the store sits *at* the cap and that eviction ran. A window of silence empties it. The soak asserts the same over the real process, and **refuses to assert** in a window that reached neither rule. It is not in `tests/budgets.rs`, whose gates are all ratios or durations. This one is a count |

A regression past any budget **fails the build.**

**I1 clocks.** A clock may run only while the thing that armed it is still on screen and still changing. It must meet three conditions, and nothing more is required. It does not start on its own. It does not outlive the thing that armed it. The idle path has no timer, by construction. Hold-to-repeat on the scrollbar's step buttons (§11.1) was the first clock to meet these conditions. It is an **instance of this rule, not an exception to it**. Any other clock bounded the same way is already allowed and needs no further ruling. **A sample inside the history window is one such clock.** This was ruled 2026-08-22 by [#243](https://github.com/breferrari/vigia/issues/243). The window ages and empties `HISTORY_WINDOW` after the last write, and its clock stops then. **A status walk that leaves LFS files undecided because its 16 MiB budget ran out wakes once per walk until every such file is decided; nothing else arms it, and it never re-arms once they are.** It finishes the work an event started, so it is an instance of this rule. *Ruled 2026-10-20, PO for the reader* ([#659](https://github.com/breferrari/vigia/issues/659)). User-facing: none.

**I4 exceptions.** The first is the diff's **height**. It is counted for every changed file once per tick, without materialising any content, over several paints where many files were written again (§6). **The diff is drawn before that count ends.** A paint counts files never counted before until its time for them is spent (§6), and the worker counts the rest after the paint. The header then gives the total and the scrollbar is drawn, each once and whole. *Ruled 2026-12-23, reader* ([#1059](https://github.com/breferrari/vigia/issues/1059)). User-facing: a large diff is drawn at once, and its line total and scrollbar follow when every file is counted. The same read keeps how wide each line is, four bytes a row, so the scrollbar counts wrapped lines (B19) without a second read. A changed image's size is not in it: its old side is read whole. The worker reads those once every file is counted, and the paint only the first bytes that tell an image. *Ruled 2026-12-23, session* ([#1083](https://github.com/breferrari/vigia/issues/1083)). User-facing: none. The second is a note on a file that is in both the staged and the unstaged run. The run it lands in is decided from both diffs, so the note builds a diff the window does not draw. The third is the set of facts a named row of §11.1's position list draws. That list covers a whole run the window never shows. It is **counted on a thread of its own, from a frame kept for as long as the box is open**, so no paint waits for it and each count after the first costs the edit rather than the run. *Ruled 2026-09-11, session* ([#508](https://github.com/breferrari/vigia/issues/508)). The fourth is the steps taken since the last frame (§11.1): the frame that resolves them first walks as many rows past a screenful as they are, without colour, to find the row the screen opens on. *Ruled 2026-12-23, session* ([#1083](https://github.com/breferrari/vigia/issues/1083)). User-facing: none. The fifth is the status walk's LFS compare (§11.1): a file the walk flags under `filter=lfs` whose length is its pointer's size is read beside its local object, at most 16 MiB a walk. *Ruled 2026-10-19, PO for the reader* ([#659](https://github.com/breferrari/vigia/issues/659)). User-facing: none. The sixth is an image just past the window (§11.1): a builder thread, never the frame, reads both its sides so its picture is built before it is on screen. *Ruled 2026-12-23, session* ([#663](https://github.com/breferrari/vigia/issues/663)). User-facing: none.

**I7 grammars.** A grammar's patterns compile on first use, at 74-362ms per grammar. A cold screenful costs **124 to 695ms** at the scale a frame pays it. These are Windows figures taken under `codegen-units = 1`. §6 records that setting as overstating what ships by roughly 6x on Windows and by nothing on Linux. That cost belongs on the frame after the first, so the first frame shows the diff, uncoloured, not a blank alternate screen. The same rule holds later in the session. A file in a language new to this process draws plain. The warmer compiles its grammar off the frame, and the wake that ends the warm is the redraw that colours the file. Without this rule, the cost lands mid-session on a frame nobody asked for ([#129](https://github.com/breferrari/vigia/issues/129)). This rule now does the work that §7's cold-path exclusion used to do.

**I7 tests.** `first_paint.rs` measures the **shell's** first paint, not the core's. It asserts that the body is full and that nothing was parsed, and only then checks the clock. `criterion` does **not** track this shape: `benches/engine.rs`'s `open_and_first_paint` builds no `Highlighter`, so it is the core-only measurement that §10 corrects. `warm.rs` has two tiers. The first is a wall clock against 16ms, seen failing at 93.73ms. The second is a structural pair that shows the cause: a cold grammar parses **zero** lines and draws plain, and the same hunk is coloured once a warm lands.

**I7 and the startup queries.** The first paint asks the terminal nothing about pictures: the picture query (§11.1) runs after it, so a terminal slow to answer delays only the pictures. The background query (OSC 11, [#325](https://github.com/breferrari/vigia/issues/325)) runs before it. Neither is inside `first_paint.rs`, which stages `run` without a terminal. A key, a click or a pointer move that arrives while either query waits can be lost, the quit key included, because the query reads the terminal and drops what is not an answer. The picture query waits about 0.1ms on a terminal that answers and up to 1s on one silent to it, which ssh from inside tmux is, after the first paint. The background query waits up to 150ms, or up to 1s once its answer has begun, before the first paint. *Ruled 2026-10-19, session (the coordinator, delegated by the reader)* ([#635](https://github.com/breferrari/vigia/issues/635)). User-facing: none.

**I8 exits.** The covered exits are the quit key (Ctrl-C included), an error return, a panic no catch is waiting for, which restores the terminal and then aborts, and an externally delivered termination. These are `SIGINT`, `SIGTERM` or `SIGHUP` on Unix, and a `CTRL_C`, `CTRL_BREAK` or `CTRL_CLOSE` console event on Windows. **`SIGKILL` and `TerminateProcess` (`taskkill /F`) are outside it on both platforms**, because neither runs any code the process owns. They are the only exits that *no design* can reach. Four more cases are excluded by **choice**, not by the platform. `SIGQUIT` is excluded because whoever sends it wants its default dump. `CTRL_LOGOFF_EVENT` and `CTRL_SHUTDOWN_EVENT` are excluded because they reach a service, not a console application. **The second ask** takes the default disposition and restores nothing, because a process that was told once and is still running must stay killable. The **first** ask exits the way the quit key does: exit **0** and no message. §11.1 describes both asks. **The panic's abort is the one call the exit-path gate allows**: it is in the base panic hook, which the pane's hook reaches only after the restore. The pane's hook and the restore on a signal stop the terminal writer first and write through a descriptor of their own (§6, the terminal writer), beginning with a string terminator, so a frame left half written cannot swallow the restore. On Windows that descriptor is `CONOUT$`, which Microsoft documents as the console's active screen buffer even when standard output is redirected; a writer write that blocks past the restore's 100 ms wait could still land around it (unverified: not documented). *Ruled 2026-10-19, session, for the reader* ([#645](https://github.com/breferrari/vigia/issues/645)). User-facing: none.

> [!NOTE]
> **The measurement histories behind these rows are in [`backlog/decisions/`](backlog/decisions/)**
>
> - **I1** has a cost its row does not measure. `crossterm`'s mouse bundle sets `?1003h`, so pointer motion over the pane wakes the loop, and that cannot be reclaimed portably. **A batch that asks for nothing, moves no pointer mark and meets no deadline paints nothing**, so the wake is all it costs ([#154](https://github.com/breferrari/vigia/issues/154)).
> - **I4** was **narrowed 2026-08-01**. A height is hunk boundaries and line counts, not content. That is the row's first exception, and it is why #49's refusal of a repository-wide total still holds for sums over content. The height walk became **incremental 2026-08-04** (#101). Since 2026-09-04, a file that moved inside the settle margin keeps its height until it settles. It is then read once, on a wake at the margin's end ([#412](https://github.com/breferrari/vigia/issues/412), [#425](https://github.com/breferrari/vigia/issues/425)). The numbers and three rejected alternatives are in the ledger. A note's rows and a quoted block's parse follow the window too ([#530](https://github.com/breferrari/vigia/issues/530)): a note is counted whole and built only where the clamp keeps it, and a block is parsed as far as the last line a frame draws, with the parser position kept beside the block. The frame a fenced answer arrives on costs a screenful of grammar, and a block drawn from its bottom costs the whole block once: on a tall pane either is a first touch outside I9, the shape the #51 bullet in §10 records for a hunk. Ruled 2026-09-30, reader. User-facing: an answer the agent quotes as code no longer freezes the pane for the length of the block when it arrives. Gated by `crates/vigia/tests/budgets.rs::arrival_holds_the_budget` on the ordinary pane and by `crates/vigia/tests/notes.rs::parse_follows_the_window` and `rows_follow_the_window` on the counters. The numbers and the alternatives are in the ledger.
> - **I2** is two numbers because re-diffing (`gix`, Phase 1) and re-highlighting (`syntect`, Phase 2) have different dependencies and phases. The 18.58ms-vs-3.27ms measurement that forced the split is in the ledger.
> - **I8** no longer names `SIGINT` for Ctrl-C, because raw mode makes Ctrl-C a key event, never a signal. The externally delivered `SIGINT` is **covered since 2026-08-08** ([#24](https://github.com/breferrari/vigia/issues/24)). It was taken for both tier-1 platforms in one issue, because the single-task version was Unix-only and [#16](https://github.com/breferrari/vigia/issues/16) had already rejected a guarantee that means different things on different targets. Measurement made that affordable: neither half adds a crate to any graph. The row's exclusions now read the same on both platforms.
> - **I3**'s scheduled soak runs 30 minutes a week on Linux over the 20 x 200 fixture. The fixture settles in about thirty seconds, so the window measures the plateau. *Ruled 2026-09-29, reader.* The full 24h runs by `workflow_dispatch` or locally. The sample count is fixed, so the statistic is computed the same way at any window.

## 4. Scope

**In:** working-tree diff (unstaged by default), where in the history the pane stands (§11.1), event-driven refresh, follow mode, scroll (keyboard + mouse wheel), syntax highlighting, per-file churn visualisation, a pinned file list above the diff (§11.1), a note on a diff line carried to the agent (§11.2 B21), responsive layout, theming.

**Out of v1, deliberately:** staging, committing, rebasing, AI features, remote operations. The constitution (`.specify/memory/constitution.md`) carries a reason for each, and the first three are reviewer-class: each costs an invariant if built.

**In, and being built:** the repository's other worktrees (several agent sessions at once, the strongest differentiator after glanceability, and the most btop-shaped). The header's pulse is the first part (§11.1). *Ruled 2026-12-13, reader.* User-facing: the header shows when another worktree of the repository is being written.

**Deferred, not rejected:** Jujutsu and Sapling support.


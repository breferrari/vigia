# vigia — Roadmap

**This file answers "what is next".** `SPEC.md` answers "what is true and why". Code is written against the spec; work is taken from here.

Every task links to an issue, so "done" has an external source of truth (issue closed, PR merged) rather than a self-report. If this file and the issues disagree, the issues win and this file is stale: fix it in the same pass.

Status legend: ✅ done · 🔨 in progress · ⬜ not started

---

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

## Releases

Each release ships one or more phases. A phase marked internal changes no binary, and it rides whichever release comes next.

| Release | Phases | What it brings |
|---|---|---|
| 1.2.0 | 9, 10 | Pictures, on current Rust. **Released 2026-10-21** |
| 1.2.1 | the picture-sizing rows below | Pictures sized for the pane and the screen. **Released 2026-10-21** |
| 1.2.2 | #771 | The scrollbar keeps its length over pictures. **Released 2026-10-21** |
| 1.3.0 | 11 | Work that grows with input moved off the paint |
| 1.4.0 | 12, plus whatever of 13 and 14 has merged by then | Correct at the edges |

**Ordered 2026-10-21, reader.**

- 1.2.0 shipped on 2026-10-21.
- 1.2.1 and 1.2.2 shipped on 2026-10-21 with the picture-sizing and scrollbar rows below, found by readers right after 1.2.0.
- Then the foundation below, before Phase 11. Phase 11 starts once #683 is done, and measures first.
- Waiting on the reader: trusted publishing for vigia and the four vendored forks (#141), which is an action, not a ruling.

---

## Phase 1 — core engine

Milestone: [Phase 1](https://github.com/breferrari/vigia/milestone/1)

Prove `gix` before anything is built on top, since everything sits on it. No TUI.

| | Task | Issue |
|---|---|---|
| ✅ | `gix` gives working-tree-vs-index diffs at fidelity and speed | closed by the Phase 1 spike, evidence in `SPEC.md` §10 |
| ✅ | I1 redraw is event-driven, never a timer | [#1](https://github.com/breferrari/vigia/issues/1) |
| ✅ | I2a the frame path never re-diffs what did not change | [#2](https://github.com/breferrari/vigia/issues/2) |
| ✅ | Gate every Phase 1 budget in CI (I4, I7, I9) | [#3](https://github.com/breferrari/vigia/issues/3) |

**Phase 1 is closed.** The engine holds every budget it was written against, and `gix` was the right call. On a 100-file, 100k-line diff: a real frame under continuous edits is 3.93ms p99 to revalidate and 6.97ms p99 with a file edited before every frame, against 18.28ms and 3.6 MiB for a cold frame with nothing to reuse. The 16ms budget holds with room, and only the cold frame breaches it.

## Phase 2 — minimum monitor

Milestone: [Phase 2](https://github.com/breferrari/vigia/milestone/2)

| | Task | Issue |
|---|---|---|
| ✅ | The `ratatui` + `crossterm` shell | [#9](https://github.com/breferrari/vigia/issues/9) |
| ✅ | I5 correct with zero interaction | [#6](https://github.com/breferrari/vigia/issues/6) |
| ✅ | I6 legible at 40 columns | [#7](https://github.com/breferrari/vigia/issues/7) |
| ✅ | I8 terminal restored on every exit the process controls | [#8](https://github.com/breferrari/vigia/issues/8) |
| ✅ | A truncated `.git/index` aborts instead of reporting | [#13](https://github.com/breferrari/vigia/issues/13) |
| ✅ | `vigia .` never redrew: a relative root matched no event path | [#30](https://github.com/breferrari/vigia/issues/30) |
| ✅ | I2b re-highlight only changed hunks (`syntect`) | [#4](https://github.com/breferrari/vigia/issues/4) |
| ✅ | The settle margin: measure before narrowing it | [#32](https://github.com/breferrari/vigia/issues/32) |
| ✅ | I3 flat resources over days (soak) — **the gate; not the window** ([§10](SPEC.md#10-open-questions)) | [#5](https://github.com/breferrari/vigia/issues/5) |

**Phase 2 is closed.** The shell draws the working-tree diff and follows what changed with nothing pressed. It scrolls by key and wheel, and degrades to forty columns without cutting a hint in half. It restores the terminal on every exit the process controls, and it re-highlights only the hunks that changed. Its resources stay flat over a run measured in minutes locally and hours nightly. Every invariant in `SPEC.md` §3 now has a test that fails when it is violated. What the phase turned up and did not fix is on the shelf below, with an issue and a milestone each.

## Phase 3 — glanceability

Milestone: [Phase 3](https://github.com/breferrari/vigia/milestone/3)

**Phase 3 re-opened for [#65](https://github.com/breferrari/vigia/issues/65) and closed again.** `vigia` drew a file as **+905 -885** while `git diff` reported it unchanged, on default Windows configuration. The frame path compared raw worktree bytes against the index blob, where git runs the worktree side through the clean filter first. It went first because of what it cost rather than what it cost to fix. Every budget in this file is a claim about a tool that shows what changed. On one of three tier-1 targets it showed a thousand lines of noise. The whole suite did not see it, for the reason `SPEC.md` §7 now carries as a rule.

| | Task | Issue |
|---|---|---|
| ✅ | I10 bounded history, and the sparkline, gradient and pulse drawn from it | [#38](https://github.com/breferrari/vigia/issues/38) |
| ✅ | The heat strip, and the whole-file line count it needs | [#39](https://github.com/breferrari/vigia/issues/39) |
| ✅ | The header mode word, the mode set, and the empty state (B3) | [#40](https://github.com/breferrari/vigia/issues/40) |
| ✅ | Fast scrolling drops frames, and a drawn row costs its whole line | [#45](https://github.com/breferrari/vigia/issues/45) |
| ✅ | Fast trackpad scrolling over a large diff falls behind the hand | [#54](https://github.com/breferrari/vigia/issues/54) |
| ✅ | The header's changed-line total, ruled out and since revoked | [#49](https://github.com/breferrari/vigia/issues/49) |
| ✅ | The status bar: frame time and RSS, on all three tier-1 targets | [#41](https://github.com/breferrari/vigia/issues/41) |
| ✅ | A viewport past the end of the diff drew one row and blanked the screen | [#57](https://github.com/breferrari/vigia/issues/57) |
| ✅ | On Windows every CRLF file read as a full rewrite | [#65](https://github.com/breferrari/vigia/issues/65) |
| ✅ | I3: the restart left a second screenful of hunk parses in the pass | [#64](https://github.com/breferrari/vigia/issues/64) |
| ✅ | Theming, with a 256-colour degradation path | [#11](https://github.com/breferrari/vigia/issues/11) |
| ✅ | A macOS reader gets no row wash, because detection under-claimed the depth and 256 cannot hold one | [#103](https://github.com/breferrari/vigia/issues/103) |
| ✅ | Scrolling into the tail of a diff leaves the pane half empty | [#59](https://github.com/breferrari/vigia/issues/59) |

**[#10](https://github.com/breferrari/vigia/issues/10) was split before anything here was taken**, which this file had blocked the phase on. Reading `assets/preview.svg` as the specification it already is (`SPEC.md` §5.1) turned up eight distinct pieces of work behind two rows, and #10 alone carried four features that share no implementation.

The correction that mattered was not the count. **It is that this is not a rendering phase** (`SPEC.md` §5.2), and building the first child confirmed it: the diff was mostly `vigia-core`. The split follows what each element needs rather than what it looks like: history-backed (#38), whole-file-backed (#39), chrome (#40), self-measuring (#41).

## Phase 4 — the artifacts tell the truth

Milestone: [Phase 4](https://github.com/breferrari/vigia/milestone/4)

**Filter: does this close a gap between what a published artifact claims and what the binary does?**

> [!NOTE]
> **This phase was called "distribution" until 2026-08-01, and had stopped being a filter**
>
> It held eight issues of which exactly **one** was distribution. Each of the other seven was filed here on the argument that it must land *before* shipping. That is a statement about **ordering**, not about membership, and the two were quietly treated as the same thing. Principle 1 says a phase name is something you can quote back at a proposal to kill or delay it. "Distribution" cannot reject a sparkline bug. A milestone that accepts anything is one `take-next` cannot take from: step 1 asks for the earliest phase with open work. If the name had stayed, that step would have given the answer "distribution" for a month of work that distributes nothing. **Each phase now carries its filter in bold under its heading, so the next mis-file has something to fail against.**

| | Task | Issue |
|---|---|---|
| ✅ | B4 ruled as layout: the file list is a pinned, scrollable region | [#66](https://github.com/breferrari/vigia/issues/66) |
| ✅ | The header's two facts compose into a claim the tool does not make | [#67](https://github.com/breferrari/vigia/issues/67) |
| ✅ | The mockup lays the glance row in columns; the shell right-packs it | [#77](https://github.com/breferrari/vigia/issues/77) |
| ✅ | Every file has an empty sparkline at launch, which is the common case | [#78](https://github.com/breferrari/vigia/issues/78) |
| ✅ | The pulse says one thing twice, so the label goes and the dot stays | [#102](https://github.com/breferrari/vigia/issues/102) |
| ✅ | The mockup gives the footer's readouts three colours, and the shell draws one grey | [#92](https://github.com/breferrari/vigia/issues/92) |
| ✅ | The pane-not-contents ruling, in the two elements #77 does not touch | [#93](https://github.com/breferrari/vigia/issues/93) |

**The first two rows came before the other two, and the order was not preference.** Both are done. Both were places where the picture and the binary disagreed, and a disagreement that ships is a support burden rather than a stale artifact.

**And one panic was a simplification's bill.** The heat strip used to be drawn through `set_stringn`, which clips. It was traded for a direct cell write to stop an allocation per cell, and the clipping went with it unremarked. So an area wider than its buffer aborted the whole paint on the one row carrying a strip. The rule and the scrollbar had the same trade made earlier and the same hole. All three take the clipping form now, which makes `render`'s own documented contract true on the width axis. The height axis is [#91](https://github.com/breferrari/vigia/issues/91).

None of them was reachable by `take-next`'s pre-flight, which compares invariant tokens and issue metadata. **A picture is a specification that carries neither**. It is the same blind spot [#40](https://github.com/breferrari/vigia/issues/40) hit when it found B5 shipped while still marked `(proposed)`. It is also the reason this phase exists as its own thing rather than as polish inside another.

## Phase 6 — measured, not assumed

Milestone: [Phase 6](https://github.com/breferrari/vigia/milestone/6)

**Filter: can this be decided without a number?** If yes, it belongs somewhere else.

| | Task | Issue |
|---|---|---|
| ✅ | The soak could not report the slope §10 needs, and the workflow killed the window it offers | [#112](https://github.com/breferrari/vigia/issues/112) |
| ✅ | I3's day-long window has run, and §10 carries its reading: 1.85% against 5% | [#47](https://github.com/breferrari/vigia/issues/47) |
| ✅ | The drift gate's warmup is workload-dependent, and the report says so beside the verdict | [#126](https://github.com/breferrari/vigia/issues/126) |
| ✅ | The height walk re-read every undrawn file on every tick, and every wall-clock gate materialised past it | [#101](https://github.com/breferrari/vigia/issues/101) |
| ✅ | An opt-in observation log is declined, and the monitor writing nothing stops being an accident | [#117](https://github.com/breferrari/vigia/issues/117) |

**Closed 2026-08-07, with its last two questions shelved rather than answered, and the reason is the lesson.** [#72](https://github.com/breferrari/vigia/issues/72) and [#50](https://github.com/breferrari/vigia/issues/50) close from **use**: a week of the pane open beside real sessions. A pass cannot produce a week. Leaving them here kept this phase perpetually "next", so the queue kept serving measurement passes to questions that only living was able to answer. A session took #72 the same day the queue was supposed to serve the release, and built three observers. The one thing of product value it produced ([#129](https://github.com/breferrari/vigia/issues/129), a real-use feel defect) had nothing to do with any instrument being built. The order is the strategy. A phase that cannot close by work does not get to sit at the front of it.

**Separated from Phase 4 because these are blocked on calendar time rather than on engineering time.** [#72](https://github.com/breferrari/vigia/issues/72) needs a real working session beside a real agent, and [#47](https://github.com/breferrari/vigia/issues/47) needs a runner without a six-hour cap. [#112](https://github.com/breferrari/vigia/issues/112) is the exception and sits above #47 because it was split out of it. Reading #47's acceptance list against the code found two things. Two of its four criteria had engineering prerequisites rather than calendar ones, and both prerequisites blocked the rest. The soak reported no gradient, so §10's +0.92 against −0.70 was only ever re-derivable by hand off a printed series. The workflow pinned a 5.5-hour timeout under an input offering 86400, so the day-long dispatch died of this repository rather than of the platform. Neither is visible from #47's title, which is why it went two phases unnoticed. If they were bundled with the artifact fixes, a phase of one-afternoon changes would stay open behind a day of waiting. A phase that cannot close stops being a unit of work.

[#50](https://github.com/breferrari/vigia/issues/50) is here rather than anywhere else because it **cannot** be answered from a fixture: §10 says *"confirm against a week of real use"*, and until [#72](https://github.com/breferrari/vigia/issues/72) that week had no issue behind it. That is how #50 sat in a phase for a fortnight and was permanently unresolvable.

[#72](https://github.com/breferrari/vigia/issues/72) also pays for itself outside this phase. Four shelf entries ([#19](https://github.com/breferrari/vigia/issues/19), [#16](https://github.com/breferrari/vigia/issues/16), [#48](https://github.com/breferrari/vigia/issues/48), [#73](https://github.com/breferrari/vigia/issues/73)) are deferred on judgements about how many files are really dirty at once and how often. One session converts all four from judgement into evidence, and [#76](https://github.com/breferrari/vigia/issues/76) is the check that would notice when it does.

## Phase 7 — distribution

Milestone: [Phase 7](https://github.com/breferrari/vigia/milestone/7)

**Filter: does this put the binary in someone else's hands?**

| | Task | Issue |
|---|---|---|
| ✅ | An external kill leaves the terminal in raw mode | [#24](https://github.com/breferrari/vigia/issues/24) |
| ✅ | `cargo-dist`, crates.io, Homebrew tap | [#12](https://github.com/breferrari/vigia/issues/12) |
| ✅ | The Homebrew tap push is denied and nothing checks the token can write | [#137](https://github.com/breferrari/vigia/issues/137) |

**[#24](https://github.com/breferrari/vigia/issues/24) was here because the filter includes what the binary does in those hands.** A pane closing sends the signal nobody at the keyboard typed. A tool that lives in panes will be killed that way routinely. A first-run user whose terminal comes back wrecked does not file an issue, they uninstall. **Landed 2026-08-08, and taken symmetrically**: the single-task version was Unix-only. Also, [#16](https://github.com/breferrari/vigia/issues/16) had already rejected a guarantee that means different things on different tier-1 targets. A measurement made the uniform answer affordable, not a principle: neither half adds a crate to any graph, because `signal-hook` is already in both Unix graphs through crossterm, and the Windows half is a feature of a crate `vigia` already declares.

## Phase 7.5 — notes to the agent

Milestone: [Phase 7.5](https://github.com/breferrari/vigia/milestone/9)

**Filter: does it carry the reader's words to the agent, pinned to a line of the diff, without the pane stopping being a monitor?** Ruled first by the reader on 2026-09-04.

| | Task | Issue |
|---|---|---|
| ✅ | An mcs tech pack installs the notes server and its hooks. **Contributed** | [#505](https://github.com/breferrari/vigia/issues/505) |
| ✅ | A wrapped diff shorter than the region draws a bar the pointer cannot see | [#413](https://github.com/breferrari/vigia/issues/413) |
| ✅ | The thumb resizes when the reader scrolls into a file that changed off screen. **Reported from use** | [#412](https://github.com/breferrari/vigia/issues/412) |
| ✅ | The height is recounted when a moved file settles, not at the next event | [#425](https://github.com/breferrari/vigia/issues/425) |
| ✅ | decision: a note on a diff line reaches the agent over MCP | [#414](https://github.com/breferrari/vigia/issues/414) |
| ✅ | A note anchors to a diff line and lives in a per-worktree store | [#415](https://github.com/breferrari/vigia/issues/415) |
| ✅ | The line number becomes the note icon under the pointer, and the note rows draw under the line | [#416](https://github.com/breferrari/vigia/issues/416) |
| ✅ | `vigia mcp` serves the notes to the agent over stdio | [#417](https://github.com/breferrari/vigia/issues/417) |
| ✅ | The pane wakes when the agent writes to the store | [#418](https://github.com/breferrari/vigia/issues/418) |
| ✅ | A bordered box under the line takes the note | [#419](https://github.com/breferrari/vigia/issues/419) |
| ✅ | Enter posts the note into the running session's socket | [#420](https://github.com/breferrari/vigia/issues/420) |
| ✅ | The README, the sheet and the spec carry the note | [#421](https://github.com/breferrari/vigia/issues/421) |
| ✅ | A note on a file in both runs draws under both headings. **Found by #417's audit** | [#434](https://github.com/breferrari/vigia/issues/434) |

## Phase 8 — look and feel

Milestone: [Phase 8](https://github.com/breferrari/vigia/milestone/8)

**Filter: does it change what the pane looks or feels like in the first minute of use?** Shape, colour, and input.

| | Task | Issue |
|---|---|---|
| ✅ | The config file reaches six toggles and `c` is not one of them | [#491](https://github.com/breferrari/vigia/issues/491) |
| ✅ | Nothing draws the file list without the diff under it. **Reported from use** | [#493](https://github.com/breferrari/vigia/issues/493) |
| ✅ | Nothing keeps a path out of the pane. **Reported from use** | [#495](https://github.com/breferrari/vigia/issues/495) |
| ✅ | A first run says what the keys are and never what the pane is. **Reported from use** | [#492](https://github.com/breferrari/vigia/issues/492) |
| ✅ | The header names where in the history the pane is, and a click moves it. **Split into the three below** | [#490](https://github.com/breferrari/vigia/issues/490) |
| ✅ | The pane can stand at the branch point, and the header says where it is | [#507](https://github.com/breferrari/vigia/issues/507) |
| ✅ | A list behind the token puts the pane at any commit | [#508](https://github.com/breferrari/vigia/issues/508) |
| ✅ | The third word is `only`, and it is the reading that goes inert | [#509](https://github.com/breferrari/vigia/issues/509) |
| ✅ | decision: whether the pane remembers a toggle, and where it writes it. **Ruled: the config menu, and remembering is one of its rows** | [#494](https://github.com/breferrari/vigia/issues/494) |
| ✅ | Nothing shows the reader their own settings, and the config menu is what does | [#511](https://github.com/breferrari/vigia/issues/511) |
| ✅ | Nothing keeps a toggle the reader flipped, and remember between runs is what does | [#512](https://github.com/breferrari/vigia/issues/512) |
| ✅ | A reply shifts the note box and leaves the arrow off the rule it should hang from. **Reported from use** | [#466](https://github.com/breferrari/vigia/issues/466) |
| ✅ | The resolve line is required so the reader can read it, and it leaves before they can. **Reported from use** | [#465](https://github.com/breferrari/vigia/issues/465) |
| ✅ | Dragging over a note copies the diff line above it. **Reported from use** | [#468](https://github.com/breferrari/vigia/issues/468) |
| ✅ | A copy inside tmux reaches no clipboard. **Reported from use** | [#477](https://github.com/breferrari/vigia/issues/477) |
| ✅ | A note can be written but never removed. **Reported from use** | [#469](https://github.com/breferrari/vigia/issues/469) |
| ✅ | The file list never says which file holds a note. **Reported from use** | [#471](https://github.com/breferrari/vigia/issues/471) |
| ✅ | The header counts files but never lines. **Reported from use** | [#472](https://github.com/breferrari/vigia/issues/472) |
| ✅ | The agent's reply draws in the reader's own ink. **Reported from use** | [#451](https://github.com/breferrari/vigia/issues/451) |
| ✅ | The agent's reply draws code as prose. **Reported from use** | [#452](https://github.com/breferrari/vigia/issues/452) |
| ✅ | The note box arrives in a diff row's time, so a considered effect reads as a pop. **Reported from use** | [#460](https://github.com/breferrari/vigia/issues/460) |
| ✅ | A note with no reply still draws the answer's stem. **Reported from use** | [#459](https://github.com/breferrari/vigia/issues/459) |
| ✅ | Remove the masthead, and revoke the ruling that kept it. **Reported from use** | [#457](https://github.com/breferrari/vigia/issues/457) |
| ✅ | vigia mcp finds its worktree by an agent's own variable | [#450](https://github.com/breferrari/vigia/issues/450) |
| ✅ | The footer's transition is too quick to see, and unreadable while it runs. **Reported from use** | [#410](https://github.com/breferrari/vigia/issues/410) |
| ✅ | The footer's motions are on the channel that degrades, and too short to see. **Reported from use** | [#408](https://github.com/breferrari/vigia/issues/408) |
| ✅ | The footer says everything in one red, and no notice arrives. **Reported from use** | [#405](https://github.com/breferrari/vigia/issues/405) |
| ✅ | Tell the reader when a newer version exists, checked once at startup. **Ruled by the author** | [#401](https://github.com/breferrari/vigia/issues/401) |
| ✅ | A seen note counts as open, so the line asks for a read already done. **Reported from use** | [#445](https://github.com/breferrari/vigia/issues/445) |
| ✅ | The note surface has no ink of its own. **Reported from use** | [#447](https://github.com/breferrari/vigia/issues/447) |
| ✅ | Nothing checks a direct dependency is named in the documents that describe it | [#403](https://github.com/breferrari/vigia/issues/403) |
| ✅ | The drag's wash outlives the gesture, and sending it needs a second key. **Reported from use** | [#386](https://github.com/breferrari/vigia/issues/386) |
| ✅ | A nested git repository in the work tree stops the pane from ever advancing again. **Reported from use** | [#378](https://github.com/breferrari/vigia/issues/378) |
| ✅ | Nothing shows staged files, so an agent that stages its own work empties the pane | [#313](https://github.com/breferrari/vigia/issues/313) |
| ✅ | The list becomes a left rail on its own, and it should be a toggle the reader asks for | [#295](https://github.com/breferrari/vigia/issues/295) |
| ✅ | The selector has no arrow key, and the arrows the reader tried scroll the list instead | [#296](https://github.com/breferrari/vigia/issues/296) |
| ✅ | Nothing pins the pane to one file, so reading a file means scrolling past its end into the next | [#297](https://github.com/breferrari/vigia/issues/297) |
| ✅ | decision: nothing carries a view default. **Ruled: a second file**, `~/.config/vigia/config` | [#306](https://github.com/breferrari/vigia/issues/306) |
| ✅ | Build: the ruling says a reader can set view defaults and nothing reads the file | [#309](https://github.com/breferrari/vigia/issues/309) |
| ✅ | Braille returns to the band, and the rung stops being a constant | [#244](https://github.com/breferrari/vigia/issues/244) |
| ✅ | The mockup insets its text and the shell draws full-bleed — a fourth departure, unrecorded | [#119](https://github.com/breferrari/vigia/issues/119) |
| ✅ | Half-page scroll: `d` and `u`, the `less` bindings | [#121](https://github.com/breferrari/vigia/issues/121) |
| ✅ | File-granular navigation: `n`/`p`, digits jump to a listed file | [#122](https://github.com/breferrari/vigia/issues/122) |
| ✅ | decision: should the pinned list draw the rank the digits address? | [#149](https://github.com/breferrari/vigia/issues/149) |
| ✅ | decision: OSC 8 links and a yank key — outbound affordances that write nothing | [#120](https://github.com/breferrari/vigia/issues/120) |
| ✅ | decision: hover highlight, reopened because both reasons it was declined on were false | [#123](https://github.com/breferrari/vigia/issues/123) |
| ✅ | A hover mark on the scrollbars' step buttons, and the mechanism the rest will reuse | [#186](https://github.com/breferrari/vigia/issues/186) |
| ✅ | The hover mark where no rung existed, so one was built: a list row, the thumb, the track | [#189](https://github.com/breferrari/vigia/issues/189) |
| ✅ | decision: the rule learns to speak — headings in the border line | [#124](https://github.com/breferrari/vigia/issues/124) |
| ✅ | The counters are one dim grey where the picture draws them green and red | [#157](https://github.com/breferrari/vigia/issues/157) |
| ✅ | The heat strip draws one bar where the picture draws twelve slices, and the sparkline is flat where it ramps | [#196](https://github.com/breferrari/vigia/issues/196) |
| ✅ | The store samples at the sparkline's width, so a wide graph has eight points to draw | [#198](https://github.com/breferrari/vigia/issues/198) |
| ✅ | The worktree churn graph: the hero element nothing draws | [#158](https://github.com/breferrari/vigia/issues/158) |
| ✅ | The masthead starts drawn, and the reader who asked for the toggle wants it hidden. **Revoked by [#457](https://github.com/breferrari/vigia/issues/457)** | [#204](https://github.com/breferrari/vigia/issues/204) |
| ✅ | Braille resolution as a glyph rung above the block ramp | [#159](https://github.com/breferrari/vigia/issues/159) |
| ✅ | Support every modern language: the bundled grammar set is a Sublime Text 3 snapshot | [#235](https://github.com/breferrari/vigia/issues/235) |
| ✅ | The list keeps six rows on a fifty-row pane, so the map is void where it could be | [#160](https://github.com/breferrari/vigia/issues/160) |
| ✅ | The glance elements are postage stamps at width: bucket counts as a width rung | [#161](https://github.com/breferrari/vigia/issues/161) |
| ✅ | The sparkline's bucket ceiling was the band's period, and that period is gone | [#234](https://github.com/breferrari/vigia/issues/234) |
| ✅ | The region model assumes a vertical stack, so a rail cannot be expressed in it | [#251](https://github.com/breferrari/vigia/issues/251) |
| ✅ | An agent's write is how the grammar compile arrives, and the warmer only ever ran at launch | [#129](https://github.com/breferrari/vigia/issues/129) |
| ✅ | Follow jumps to the changed file's heading, so a change low in a long file lands off screen | [#257](https://github.com/breferrari/vigia/issues/257) |
| ✅ | decision: may the graph age. **Ruled: it ages** | [#243](https://github.com/breferrari/vigia/issues/243) |
| ✅ | Build: the window ages on a clock that stops when it empties | [#277](https://github.com/breferrari/vigia/issues/277) |
| ✅ | One loud burst sets the band's yardstick, so a sparse window draws as spikes on a floor | [#256](https://github.com/breferrari/vigia/issues/256) |
| ✅ | Three paint marks name a region by its first row, which a rail makes ambiguous | [#254](https://github.com/breferrari/vigia/issues/254) |
| ✅ | Side-by-side regions at real width: the list becomes a left rail | [#252](https://github.com/breferrari/vigia/issues/252) |
| ✅ | The sigil sits flush against the line, where the picture puts a column between them | [#164](https://github.com/breferrari/vigia/issues/164) |
| ✅ | Nothing separates a file's last line from the next file's heading | [#165](https://github.com/breferrari/vigia/issues/165) |
| ✅ | The scrollbar has no step buttons, and a held button cannot repeat | [#166](https://github.com/breferrari/vigia/issues/166) |
| ✅ | The hint bar names four gestures of roughly thirteen | [#80](https://github.com/breferrari/vigia/issues/80) |
| ✅ | decision: the keymap outgrew the hint bar, so does it get an overlay | [#167](https://github.com/breferrari/vigia/issues/167) |
| ✅ | Build B12: `?` toggles a centred gestures sheet over the pane | [#206](https://github.com/breferrari/vigia/issues/206) |
| ✅ | The sheet keeps the diff colours it covers, and its close control never brightens | [#211](https://github.com/breferrari/vigia/issues/211) |
| ✅ | The sheet is 56 columns whatever the pane is, so a short one drops the mouse group | [#220](https://github.com/breferrari/vigia/issues/220) |
| ✅ | The sheet has no roomy rung: no air, no sections, and a reorder that would invert the keep-set | [#285](https://github.com/breferrari/vigia/issues/285) |
| ✅ | At the residual floor the sheet still drops gestures in silence, and reaching them is an input-model ruling | [#286](https://github.com/breferrari/vigia/issues/286) |
| ✅ | The sheet omits a gesture the README teaches, and the gate for exactly that is a hand-written list | [#288](https://github.com/breferrari/vigia/issues/288) |
| ✅ | The close control's pressed weight is unreachable, and its docblock claims three | [#298](https://github.com/breferrari/vigia/issues/298) |
| ✅ | The churn band samples once a second, so a bursty worktree draws scatter | [#223](https://github.com/breferrari/vigia/issues/223) |
| ✅ | Attribute a wall-clock overshoot with thread CPU time | [#212](https://github.com/breferrari/vigia/issues/212) |
| ✅ | The status sigil sits two columns apart between the list and the diff's headings | [#173](https://github.com/breferrari/vigia/issues/173) |
| ✅ | The header stands against the first list row, the one boundary drawn with nothing | [#174](https://github.com/breferrari/vigia/issues/174) |
| ✅ | The scrollbar's track is flush right, where the glyph that centres it is also inside CP437 | [#175](https://github.com/breferrari/vigia/issues/175) |
| ✅ | The columns left of the diff's scrollbar read as neither wash nor track | [#214](https://github.com/breferrari/vigia/issues/214) |
| ✅ | The row wash has no left bar, and the reason it was refused expired with #119 | [#218](https://github.com/breferrari/vigia/issues/218) |
| ✅ | decision: text cannot be selected or copied. **Ruled: rows in, lines out** | [#177](https://github.com/breferrari/vigia/issues/177) |
| ✅ | Build B20: a drag selects rows, and `y` sends their real text. **The release sends them now** | [#380](https://github.com/breferrari/vigia/issues/380) |
| ✅ | Build B9: `y` copies the caret file's path. **Revoked by [#386](https://github.com/breferrari/vigia/issues/386)** | [#372](https://github.com/breferrari/vigia/issues/372) |
| ✅ | Bulk-rewrite settle guard fails on loaded musl runners | [#352](https://github.com/breferrari/vigia/issues/352) |
| ✅ | The masthead graph draws a flat track and one spike, and the spike does not sit in the band | [#348](https://github.com/breferrari/vigia/issues/348) |
| ✅ | decision: a bulk write marks every row with the pulse, so the mark says nothing on the shape an agent produces. **Ruled: one mark, the last write** | [#362](https://github.com/breferrari/vigia/issues/362) |
| ✅ | Build: one pulse mark per burst | [#556](https://github.com/breferrari/vigia/issues/556) |
| ✅ | Follow skips nested writes on Windows. **Found by #556's review** | [#558](https://github.com/breferrari/vigia/issues/558) |
| ✅ | Turning wrap off measures a page step in the pane's height, so it walks over unseen lines. **Reported from use** | [#364](https://github.com/breferrari/vigia/issues/364) |
| ✅ | a change arriving coalesces into place | [#365](https://github.com/breferrari/vigia/issues/365) |
| ✅ | watch.rs evicts an arbitrary path from a HashSet | [#368](https://github.com/breferrari/vigia/issues/368) |
| ✅ | `cargo install vigia` fails on a yanked `bisync` pinned through gix 0.86 | [#349](https://github.com/breferrari/vigia/issues/349) |
| ✅ | `cargo install vigia` fails: tinyvec 1.13.0 does not compile and a fresh resolve takes it | [#396](https://github.com/breferrari/vigia/issues/396) |
| ✅ | A long line cannot be read to its end, and the ruling against wrapping was made without a toggle in it | [#272](https://github.com/breferrari/vigia/issues/272) |
| ✅ | The pulse leaves the last edited file after a second, and it used to stay | [#345](https://github.com/breferrari/vigia/issues/345) |
| ✅ | The pointer's mark is the loudest weight in the list, and the file the diff is inside has none | [#193](https://github.com/breferrari/vigia/issues/193) |
| ✅ | The scrollbar cuts a one-column hole through every washed row | [#239](https://github.com/breferrari/vigia/issues/239) |
| ✅ | A wide pane repeats the band's samples rather than resolving them. **Closed by [#457](https://github.com/breferrari/vigia/issues/457): the element is gone** | [#241](https://github.com/breferrari/vigia/issues/241) |
| ✅ | The glance elements draw spikes where the picture draws a wave | [#242](https://github.com/breferrari/vigia/issues/242) |
| ✅ | The pane draws with a fraction of the vocabulary its own font guarantees | [#318](https://github.com/breferrari/vigia/issues/318) |
| ✅ | Every hue is a theme key, and the default theme is the showcase | [#320](https://github.com/breferrari/vigia/issues/320) |
| ✅ | The diff learns the delta formula: calm washes, hot words, a two-tone gutter | [#321](https://github.com/breferrari/vigia/issues/321) |
| ✅ | The glance ramps become gradients and the band goes with them | [#322](https://github.com/breferrari/vigia/issues/322) |
| ✅ | The chrome earns 2026: segmented bars, a spliced sheet title, opt-in icons | [#323](https://github.com/breferrari/vigia/issues/323) |
| ✅ | The glyph ladder learns which terminals draw octants natively | [#324](https://github.com/breferrari/vigia/issues/324) |
| ✅ | The pane takes its colours from the terminal, and follows a theme flip live | [#325](https://github.com/breferrari/vigia/issues/325) |
| ✅ | A system palette built from the terminal's own colours | [#333](https://github.com/breferrari/vigia/issues/333) |
| ✅ | A path is a link: OSC 8 on the list and the headings | [#326](https://github.com/breferrari/vigia/issues/326) |
| ✅ | The pane shows what is no longer there, and `Esc` quits from the help sheet | [#340](https://github.com/breferrari/vigia/issues/340) |
| ✅ | The staged mark spends a gutter column on every row of both runs to mark the rows of one | [#316](https://github.com/breferrari/vigia/issues/316) |
| ✅ | Side-by-side regions at real width: the list becomes a left rail | [#162](https://github.com/breferrari/vigia/issues/162) |
| ✅ | The mcs tech pack declares keys mcs no longer reads | [#534](https://github.com/breferrari/vigia/issues/534) |
| ✅ | Every tick re-walks every untracked file in the tree | [#536](https://github.com/breferrari/vigia/issues/536) |
| ✅ | A write to `.git/index` that changes nothing still costs a full status walk | [#538](https://github.com/breferrari/vigia/issues/538) |
| ✅ | Range notes from a gutter drag | [#540](https://github.com/breferrari/vigia/issues/540) |
| ✅ | The config menu names its settings in prose | [#541](https://github.com/breferrari/vigia/issues/541) |
| ✅ | Staged count rebuilt on every paint of an empty pane | [#545](https://github.com/breferrari/vigia/issues/545) |
| ✅ | Index and HEAD writes unwatched when the git dir is outside the work tree | [#548](https://github.com/breferrari/vigia/issues/548) |

**The phase's filter is its own instrument.** Rows arrive here from a reader watching the pane, not from a derivation, and the pattern held. Five rows moved to the front on 2026-08-21 and three more on 2026-08-24. Every one of them was a gesture somebody reached for and did not find, or a hitch somebody felt. That is the only instrument that produces this filter, and [#72](https://github.com/breferrari/vigia/issues/72) is what widens it.



**What is left open and is nobody's bug yet.** The rail is 70 columns until a 213-column pane, so a long path elides beside its cluster. That is the same elision every label on this pane already makes, and it keeps the tail, which identifies the file. Whether to give the rail a larger share, so common paths draw whole, is a look-and-feel question that the pane will answer faster than an argument here can. The lever is one constant.


**Every PR in this phase carries a screenshot, and the bar is sized to the surface.** Feel is vetoed by eye or it is not vetoed at all.

## Phase 9 — pictures

Milestone: [Phase 9](https://github.com/breferrari/vigia/milestone/10). Shipped in 1.2.0 (2026-10-21).

**Filter: does it show what a changed picture looks like, in any terminal, without the pane stopping being a monitor?** Asked by the reader for app assets and snapshot-test references. SPEC §11.2 B23 is the ruling.

| | Task | Issue |
|---|---|---|
| ✅ | Side-by-side image diff **Split into the rows below** | [#632](https://github.com/breferrari/vigia/issues/632) |
| ✅ | Image size line | [#633](https://github.com/breferrari/vigia/issues/633) |
| ✅ | Half-block image panels | [#634](https://github.com/breferrari/vigia/issues/634) |
| ✅ | Real-pixel image protocols | [#635](https://github.com/breferrari/vigia/issues/635) |
| ✅ | macOS background query blocks. **Found while building #635; first, because every macOS start in a silent terminal waits for a key** | [#646](https://github.com/breferrari/vigia/issues/646) |
| ✅ | Decoder panic stops the pane. **Found by review on #643; before #637 and #638, which each add a decoder** | [#645](https://github.com/breferrari/vigia/issues/645) |
| ✅ | SVG image panels | [#637](https://github.com/breferrari/vigia/issues/637) |
| ✅ | Scene test bed for every picture state. **Asked by the reader; before #638, which needs eyes on its pictures** | [#655](https://github.com/breferrari/vigia/issues/655) |
| ✅ | PDF image panels | [#638](https://github.com/breferrari/vigia/issues/638) |
| ✅ | Build fails on new stable. **Found by CI on #636; blocks Phase 9** | [#640](https://github.com/breferrari/vigia/issues/640) |
| ✅ | Scroll steps past hung rows. **Found while building #634** | [#644](https://github.com/breferrari/vigia/issues/644) |
| ✅ | Run no filter driver during status **Found while building #655** | [#659](https://github.com/breferrari/vigia/issues/659) |
| ✅ | Redraw an LFS image when its object arrives **Found by review on #636** | [#639](https://github.com/breferrari/vigia/issues/639) |
| ✅ | Leave picture rows out of the scrollbar's count **Found by review on #657** | [#660](https://github.com/breferrari/vigia/issues/660) |
| ✅ | Resend Kitty images after a tmux reattach **Found by review on #647** | [#648](https://github.com/breferrari/vigia/issues/648) |
| ✅ | Follow cell size changes after startup **Found by review on #647** | [#649](https://github.com/breferrari/vigia/issues/649) |
| ✅ | Pair a renamed and changed image as a rename **Found while building #655** | [#658](https://github.com/breferrari/vigia/issues/658) |
| ✅ | Check dependencies for advisories, licences and banned crates in CI **Found by the standards review, 2026-10-20** | [#678](https://github.com/breferrari/vigia/issues/678) |
| ✅ | Pin every workflow action to a commit and audit the workflows **Found by the standards review, 2026-10-20** | [#679](https://github.com/breferrari/vigia/issues/679) |
| ✅ | Attest the release binaries and embed their dependency list **Found by the standards review, 2026-10-20** | [#680](https://github.com/breferrari/vigia/issues/680) |
| ✅ | Bound every test, CI job and mutation run in time. **Moved to Phase 9 by the reader, 2026-10-20** | [#676](https://github.com/breferrari/vigia/issues/676) |
| ✅ | Give the picture change mask its own theme key **Moved into 1.2.0 by the reader, 2026-10-20** | [#710](https://github.com/breferrari/vigia/issues/710) |

## Phase 10 — current Rust

Milestone: [Phase 10](https://github.com/breferrari/vigia/milestone/11). Shipped in 1.2.0 (2026-10-21).

**Filter: does it make the code use what the latest stable Rust offers, where that is simpler, faster or more exact?** The workspace tracks the latest stable, ruled by the reader on 2026-10-19 (SPEC §6).

| | Task | Issue |
|---|---|---|
| ✅ | Adopt Rust 1.99 features | [#642](https://github.com/breferrari/vigia/issues/642) |

## 1.2.1 — pictures sized right

Found by readers on 2026-10-21, in a split pane, in Warp, and on an iOS asset catalog. Ruled 2026-10-21, reader: a picture shows at its true size and is only ever scaled down.

| | Task | Issue |
|---|---|---|
| ✅ | Scale a picture down to fit a narrow pane instead of hiding it | [#765](https://github.com/breferrari/vigia/issues/765) |
| ✅ | Draw small pictures at their natural size instead of filling the slot **True size, no enlargement: ruled 2026-10-21, reader** | [#766](https://github.com/breferrari/vigia/issues/766) |
| ✅ | Encode pictures at Retina density when the terminal reports only its window size | [#767](https://github.com/breferrari/vigia/issues/767) |
| ✅ | Keep the scrollbar thumb the same length while scrolling over pictures | [#771](https://github.com/breferrari/vigia/issues/771) |

## Foundation, right after 1.2.0

Ordered 2026-10-20, reader. These come before Phase 11, and Phase 11 does not start until #683 is done. 1.2.0 is tagged, so a pull request that splits a file may merge.

vigia's lane:

| | Task | Issue |
|---|---|---|
| ⬜ | Split render.rs, view.rs and lib.rs into modules **Found by the standards review, 2026-10-20** **Moved from Phase 13: render, then view, then lib** | [#683](https://github.com/breferrari/vigia/issues/683) |
| ⬜ | State that vigia-core has no stable API, and narrow its public items **Follows #684** **Moved from Phase 13: with #683** | [#685](https://github.com/breferrari/vigia/issues/685) |
| ⬜ | Hold the three overlays in one Option<Overlay> **Moved from Phase 13** | [#515](https://github.com/breferrari/vigia/issues/515) |
| ⬜ | Let a test build a Shell and drive a gesture through it **Moved from Phase 13** | [#441](https://github.com/breferrari/vigia/issues/441) |
| ⬜ | Enforce the core's unsafe-free and output-free claims with lints **Found by the standards review, 2026-10-20** **Moved from Phase 13** | [#682](https://github.com/breferrari/vigia/issues/682) |

vigia2's lane:

| | Task | Issue |
|---|---|---|
| ⬜ | Fuzz every decoder and parser that reads repository content **Found by the standards review, 2026-10-20; first in this phase** **Moved from Phase 12: two pull requests** | [#677](https://github.com/breferrari/vigia/issues/677) |
| ✅ | Test the diff engine against git with generated changes **Found by the standards review, 2026-10-20** **Moved from Phase 13: before any Phase 11 engine change** | [#681](https://github.com/breferrari/vigia/issues/681) |
| ✅ | Decide whether gix status gets a seam **Ruled 2026-10-20, reader: build the seam, pure moves plus a contract per call and no trait** **Moved from Phase 13** | [#74](https://github.com/breferrari/vigia/issues/74) |
| ⬜ | Publish to crates.io by trusted publishing and delete the registry token **Moved from Phase 14: needs the reader to register on crates.io** | [#141](https://github.com/breferrari/vigia/issues/141) |

## Phase 11 — off the paint

Milestone: [Phase 11](https://github.com/breferrari/vigia/milestone/12). Ships in 1.3.0.

**Filter: does it keep work whose cost grows with a file's or the repository's size off the frame path, measured on a real repository?** Asked by the reader on 2026-10-19.

| | Task | Issue |
|---|---|---|
| ✅ | Measure first paint at ten thousand changed files, renames on and off | [#48](https://github.com/breferrari/vigia/issues/48) |
| ⬜ | Measure the pane beside real agent sessions on other repositories | [#72](https://github.com/breferrari/vigia/issues/72) |
| ✅ | Observe what a prompting session does with a posted note **Moved from Phase 12, 2026-10-20, reader: measure first** | [#444](https://github.com/breferrari/vigia/issues/444) |
| ✅ | Keep size-proportional work off the frame path. **Not planned.** #1088 held what was left | [#666](https://github.com/breferrari/vigia/issues/666) |
| ✅ | Hash a large rewritten file off the paint. **Taken from #666** | [#1088](https://github.com/breferrari/vigia/issues/1088) |
| ✅ | Re-diff a large changed file off the paint | [#665](https://github.com/breferrari/vigia/issues/665) |
| ✅ | Write to the terminal off the event loop **Pulled into 1.2.0 by the reader, 2026-10-20; with #664, #722 and #723 the picture rendering set** | [#721](https://github.com/breferrari/vigia/issues/721) |
| ✅ | Bound Kitty's first transmit on the paint **Pulled into 1.2.0 by the reader, 2026-10-20** | [#664](https://github.com/breferrari/vigia/issues/664) |
| ✅ | Build pictures on a latest-wins pool **Pulled into 1.2.0 by the reader, 2026-10-20** | [#722](https://github.com/breferrari/vigia/issues/722) |
| ✅ | Gate a held key over pictures through a slow terminal **Pulled into 1.2.0 by the reader, 2026-10-20** | [#723](https://github.com/breferrari/vigia/issues/723) |
| ✅ | Prefetch pictures just past the view | [#663](https://github.com/breferrari/vigia/issues/663) |
| ✅ | Take change fingerprints from the status walk, not a stat per file | [#19](https://github.com/breferrari/vigia/issues/19) |
| ⬜ | Avoid a stat per new file on every tick **Found by [#19](https://github.com/breferrari/vigia/issues/19)** | [#1094](https://github.com/breferrari/vigia/issues/1094) |
| ✅ | Budget the re-diff of drawn files inside the settle margin | [#73](https://github.com/breferrari/vigia/issues/73) |
| ⬜ | Stop syntect recompiling a fence's closing regex on every search **Ruled 2026-10-20, reader: vendored patch plus upstream; the build is Phase 11's** | [#264](https://github.com/breferrari/vigia/issues/264) |
| ⬜ | Measure an @ guard on Markdown's email auto-link pattern | [#265](https://github.com/breferrari/vigia/issues/265) |
| ✅ | Keep an edit above a long fence off the paint | [#729](https://github.com/breferrari/vigia/issues/729) |
| ✅ | Rename candidate matrix per walk | [#736](https://github.com/breferrari/vigia/issues/736) |
| ✅ | Paint before counting every changed file **Found by [#48](https://github.com/breferrari/vigia/issues/48)** | [#1059](https://github.com/breferrari/vigia/issues/1059) |
| ✅ | Bound the paint while ten thousand rewritten files are read again **Found by [#1059](https://github.com/breferrari/vigia/issues/1059)** | [#1114](https://github.com/breferrari/vigia/issues/1114) |
| ⬜ | Bound the first diff of a screenful of new files **Found by [#73](https://github.com/breferrari/vigia/issues/73)** | [#1079](https://github.com/breferrari/vigia/issues/1079) |
| ✅ | Hash rename candidates once, not on every walk **Found by [#48](https://github.com/breferrari/vigia/issues/48)** | [#1063](https://github.com/breferrari/vigia/issues/1063) |
| ✅ | Ask the LFS attribute before reading the blob **Found by [#48](https://github.com/breferrari/vigia/issues/48)** | [#1060](https://github.com/breferrari/vigia/issues/1060) |
| ⬜ | Hold the frame budget with staged and unstaged changes shown **Found by [#736](https://github.com/breferrari/vigia/issues/736)** | [#1076](https://github.com/breferrari/vigia/issues/1076) |
| ⬜ | Tell the worker which pairs a full record dropped **Approved by the PO, 2026-10-21** | [#740](https://github.com/breferrari/vigia/issues/740) |
| ✅ | Find why the rename refactor budget takes minutes on Windows | [#755](https://github.com/breferrari/vigia/issues/755) |
| ⬜ | Keep scrolling over pictures smooth inside herdr without blinking them | [#759](https://github.com/breferrari/vigia/issues/759) |
| ⬜ | Release each side's bytes after its last pair in the listing's walk | [#792](https://github.com/breferrari/vigia/issues/792) |
| ✅ | List the next pair batch without a walk per answer | [#800](https://github.com/breferrari/vigia/issues/800) |
| ✅ | Hand on only new pairs when a walk finds the worker busy | [#805](https://github.com/breferrari/vigia/issues/805) |
| ⬜ | Price a blob header read at what it costs | [#808](https://github.com/breferrari/vigia/issues/808) |
| ⬜ | Keep the sizes a walk asked for when the caches fill | [#809](https://github.com/breferrari/vigia/issues/809) |
| ✅ | Time a frame with a deletion standing against the frame budget | [#839](https://github.com/breferrari/vigia/issues/839) |
| ⬜ | Search for unreadable folders off the frame thread | [#896](https://github.com/breferrari/vigia/issues/896) |
| ⬜ | Watch only the folders the pane lists, on Linux | [#897](https://github.com/breferrari/vigia/issues/897) |
| ✅ | Find why rename tracking doubles a walk with nothing deleted. **Not planned** | [#937](https://github.com/breferrari/vigia/issues/937) |
| ✅ | Colour a jump into a large file off the paint | [#1096](https://github.com/breferrari/vigia/issues/1096) |

## Phase 12 — correct at the edges

Milestone: [Phase 12](https://github.com/breferrari/vigia/milestone/13). Ships in 1.4.0.

**Filter: is every file, path, terminal, theme and note a reader meets drawn and reported right?**

| | Task | Issue |
|---|---|---|
| ✅ | Choose the default view: unstaged only, or staged beside it **Ruled 2026-10-20, reader: unstaged only** | [#50](https://github.com/breferrari/vigia/issues/50) |
| ✅ | Choose how the header draws a worktree name with invisible characters **Ruled 2026-10-20, reader: the name draws as a content row does; built** | [#89](https://github.com/breferrari/vigia/issues/89) |
| ✅ | Rule on a CP437 fallback for the caret, pulse and elision marks **Ruled 2026-10-20, reader: substitutes accepted, no second ladder** | [#237](https://github.com/breferrari/vigia/issues/237) |
| ✅ | Catch a write that restores the modification time | [#16](https://github.com/breferrari/vigia/issues/16) |
| ✅ | Key the frame cache on raw path bytes, not a lossy string | [#17](https://github.com/breferrari/vigia/issues/17) |
| ⬜ | Check whether a default tmux sends mouse events to a non-active pane | [#188](https://github.com/breferrari/vigia/issues/188) |
| ⬜ | Follow a mid-session theme flip once crossterm can deliver it | [#332](https://github.com/breferrari/vigia/issues/332) |
| ⬜ | Cap wrapped breaks the same way in the short check and the layout | [#661](https://github.com/breferrari/vigia/issues/661) |
| ✅ | Wake the staged count until every staged side is weighed **Found by review on #675** | [#686](https://github.com/breferrari/vigia/issues/686) |
| ✅ | Weigh pending rename sides without a fresh status walk **Found by review on #675** | [#687](https://github.com/breferrari/vigia/issues/687) |
| ✅ | Text renames by git's rule | [#734](https://github.com/breferrari/vigia/issues/734) |
| ⬜ | Offer unscored removals to git's rename slots **Found by [#736](https://github.com/breferrari/vigia/issues/736)** | [#1075](https://github.com/breferrari/vigia/issues/1075) |
| ⬜ | Bound the cost of text-heavy PDF and many-path SVG pictures **Found by #722** | [#1065](https://github.com/breferrari/vigia/issues/1065) |
| ⬜ | Compress Kitty pictures to Ghostty again once a release carries the new decoder | [#756](https://github.com/breferrari/vigia/issues/756) |
| ✅ | Move the caret with the wheel in every menu | [#981](https://github.com/breferrari/vigia/issues/981) |
| ✅ | List a worktree made while its folder was watched again | [#953](https://github.com/breferrari/vigia/issues/953) |
| ✅ | Count a commit whose file event was lost | [#998](https://github.com/breferrari/vigia/issues/998) |
| ✅ | Show and fix the Claude Code setup in the config menu | [#984](https://github.com/breferrari/vigia/issues/984) |
| ✅ | Register an open session at its next prompt | [#986](https://github.com/breferrari/vigia/issues/986) |
| ⬜ | Fall back from the file-list symbol in terminals whose fonts lack it | [#772](https://github.com/breferrari/vigia/issues/772) |
| ✅ | Set the picture protocol and the update check in the config file, and regroup the config menu **Moved out of 1.2.1 by the reader, 2026-10-21; draft #773 parked** | [#768](https://github.com/breferrari/vigia/issues/768) |
| ✅ | Pair moved files by git's rule wherever gix would have guessed | [#750](https://github.com/breferrari/vigia/pull/750) |
| ✅ | Place a session in the worktree it is working in | [#976](https://github.com/breferrari/vigia/issues/976) |
| ✅ | Open the history menu with all the commits that fit. **Found while building #974** | [#996](https://github.com/breferrari/vigia/issues/996) |
| ✅ | Read the history menu off the frame thread | [#974](https://github.com/breferrari/vigia/issues/974) |
| ✅ | Find the branch point for `b` off the frame thread. **Found while building #974** | [#989](https://github.com/breferrari/vigia/issues/989) |
| ✅ | Resolve a note posted in a worktree the server never served. **Found while building #976. Fixed by #1019** | [#988](https://github.com/breferrari/vigia/issues/988) |
| 🔨 | Keep a note with its agent in rare races. **Found by review on #1021 and #1023**. Cases 4, 5 and 6 are fixed; 1, 2 and 3 are left | [#1028](https://github.com/breferrari/vigia/issues/1028) |
| ✅ | Stop `Esc` from quitting and ask before `q` quits. **Asked by the reader, 2026-12-15** | [#1031](https://github.com/breferrari/vigia/issues/1031) |
| ✅ | Include the chosen commit in everything since it. **Asked by the reader, 2026-12-15** | [#1032](https://github.com/breferrari/vigia/issues/1032) |
| ⬜ | Run the session placement hooks on Windows **Found while building #976** | [#980](https://github.com/breferrari/vigia/issues/980) |
| ✅ | Find why a swept server stays unrecorded on Windows. **Found in CI on `main` after #1053** | [#1055](https://github.com/breferrari/vigia/issues/1055) |
| ✅ | Move SVG drawing to resvg 0.51. **The reader accepted the drawing changes from the changelog summary, 2026-12-23** | [#977](https://github.com/breferrari/vigia/issues/977) |
| ⬜ | Skip fallback fonts with empty glyphs. **Found while building #977** | [#1089](https://github.com/breferrari/vigia/issues/1089) |
| ✅ | Refuse an SVG nested too deep to draw. **Found while starting #1091** | [#1131](https://github.com/breferrari/vigia/issues/1131) |
| ✅ | Refuse SVGs whose patterns multiply. **Found in the review of #977** | [#1091](https://github.com/breferrari/vigia/issues/1091) |
| ✅ | Price an SVG's plain shapes. **Found in the review of #977** | [#1092](https://github.com/breferrari/vigia/issues/1092) |
| 🔨 | Survive a worktree removed during its status walk. **Found on #1052**. The pane survives; the report to gitoxide is left | [#1058](https://github.com/breferrari/vigia/issues/1058) |
| ✅ | Find why a remade worktree keeps no marks. **Found in CI on #1058** | [#1068](https://github.com/breferrari/vigia/issues/1068) |
| ✅ | Go to the end of a file in the paint that reads it. **Found in CI on #1080** | [#1082](https://github.com/breferrari/vigia/issues/1082) |
| ✅ | Follow a removed folder on a busy Windows machine. **Found in CI on #1066** | [#1074](https://github.com/breferrari/vigia/issues/1074) |
| ✅ | Arm the notes watch again when its folder is removed. **Found while fixing #1074** | [#1078](https://github.com/breferrari/vigia/issues/1078) |
| ✅ | Show an agent in the worktree it works in by path. **Reported by the reader** | [#1084](https://github.com/breferrari/vigia/issues/1084) |
| ✅ | Keep an agent ended after it hands back its report. **Reported by the reader** | [#1101](https://github.com/breferrari/vigia/issues/1101) |
| ✅ | Name an agent by its task everywhere the pane names it. **Asked by the reader, 2026-12-23** | [#1102](https://github.com/breferrari/vigia/issues/1102) |
| ✅ | Keep the notes list in the header with no notes. **Asked by the reader, 2026-12-23** | [#1103](https://github.com/breferrari/vigia/issues/1103) |
| ✅ | Keep bytes after an Esc from acting as keys. **Found while fixing #1103** | [#1145](https://github.com/breferrari/vigia/issues/1145) |
| ⬜ | Clear agents left listed by older versions. **Left out of #1101** | [#1104](https://github.com/breferrari/vigia/issues/1104) |
| ✅ | Scroll wrapped lines one row at a time and keep the thumb's length. **Asked by the reader, 2026-12-23** | [#1083](https://github.com/breferrari/vigia/issues/1083) |
| ⬜ | Let a theme file's `base = system` ask the terminal | [#717](https://github.com/breferrari/vigia/issues/717) |
| ✅ | Pair a moved LFS file as git does | [#741](https://github.com/breferrari/vigia/issues/741) |
| ✅ | Keep enough rename scores for a few hundred moved files | [#744](https://github.com/breferrari/vigia/issues/744) |
| ✅ | Keep a paste from running as commands | [#793](https://github.com/breferrari/vigia/issues/793) |
| ✅ | Decide binary for each side of a rename at its own path | [#795](https://github.com/breferrari/vigia/issues/795) |
| ⬜ | Keep the best four candidates per addition, not every score | [#802](https://github.com/breferrari/vigia/issues/802) |
| ⬜ | Show where the config file is | [#814](https://github.com/breferrari/vigia/issues/814) |
| ✅ | Resolve the `koi8` and `ks_c_5601-1987` encoding names | [#815](https://github.com/breferrari/vigia/issues/815) |
| ⬜ | Re-cut the hayro forks on 0.10.0 | [#825](https://github.com/breferrari/vigia/issues/825) |
| ✅ | Watch the config folder when it is made outside the pane | [#834](https://github.com/breferrari/vigia/issues/834) |
| ⬜ | Tell a paste from keys on Windows by the console's own input queue | [#835](https://github.com/breferrari/vigia/issues/835) |
| ✅ | Check the bytes under a diff driver that does not set binary | [#837](https://github.com/breferrari/vigia/issues/837) |
| ✅ | Watch a linked config folder made after launch | [#842](https://github.com/breferrari/vigia/issues/842) |
| ⬜ | Reload git config when the global or system file changes | [#846](https://github.com/breferrari/vigia/issues/846) |
| ⬜ | Find the hang in a linked worktree's HEAD watch on Windows | [#848](https://github.com/breferrari/vigia/issues/848) |
| ⬜ | Key the picture cache on the change time too | [#860](https://github.com/breferrari/vigia/issues/860) |
| ✅ | Keep the pane up when an untracked name is not valid UTF-16 | [#861](https://github.com/breferrari/vigia/issues/861) |
| ⬜ | Show which file a row means when two names read the same | [#862](https://github.com/breferrari/vigia/issues/862) |
| ⬜ | Key notes, history and highlighting on the file's bytes | [#863](https://github.com/breferrari/vigia/issues/863) |
| ✅ | Say when an untracked folder cannot be read | [#866](https://github.com/breferrari/vigia/issues/866) |
| ⬜ | Mark the pane while untracked files are left out | [#868](https://github.com/breferrari/vigia/issues/868) |
| ✅ | Keep an alert that arrives while the footer is leaving | [#869](https://github.com/breferrari/vigia/issues/869) |
| ✅ | Keep the pane up when a folder holding a tracked file cannot be entered | [#874](https://github.com/breferrari/vigia/issues/874) |
| ✅ | Keep following changes on Linux when one folder cannot be read | [#878](https://github.com/breferrari/vigia/issues/878) |
| ✅ | Keep the pane up when a file names an encoding nothing resolves | [#880](https://github.com/breferrari/vigia/issues/880) |
| ✅ | Decide unresolved encodings in a status comparer | [#881](https://github.com/breferrari/vigia/issues/881) |
| ⬜ | Find why a waiting watcher hangs on Windows CI | [#888](https://github.com/breferrari/vigia/issues/888) |
| ✅ | Send a note only to the session working in this worktree | [#889](https://github.com/breferrari/vigia/issues/889) |
| ✅ | Show a repository's linked worktrees and switch between them | [#890](https://github.com/breferrari/vigia/issues/890) |
| ✅ | Prune registrations of sessions that ended without `SessionEnd` | [#891](https://github.com/breferrari/vigia/issues/891) |
| ✅ | List an unreadable tracked file as changed | [#902](https://github.com/breferrari/vigia/issues/902) |
| ⬜ | List every change beside an unreadable `.gitattributes` | [#905](https://github.com/breferrari/vigia/issues/905) |
| ✅ | Watch a folder again once it can be read | [#908](https://github.com/breferrari/vigia/issues/908) |
| ✅ | Choose the glyph style in the config menu | [#909](https://github.com/breferrari/vigia/issues/909) |
| ✅ | Start when the config file has a key this version does not know | [#911](https://github.com/breferrari/vigia/issues/911) |
| ✅ | Add a menu action that removes unused config lines | [#915](https://github.com/breferrari/vigia/issues/915) |
| ✅ | Draw an empty sparkline bucket as `▁` on the block rung | [#921](https://github.com/breferrari/vigia/issues/921) |
| ✅ | Keep merged-in commits when the positions list loads its next page | [#932](https://github.com/breferrari/vigia/issues/932) |
| ⬜ | Take the pulse's object format from the worktree listing's own open | [#942](https://github.com/breferrari/vigia/issues/942) |
| ✅ | Hold a `W` pressed before the worktrees are listed | [#960](https://github.com/breferrari/vigia/issues/960) |
| ⬜ | Send fewer commands for small pictures | [#1095](https://github.com/breferrari/vigia/issues/1095) |
| ⬜ | Keep the text still when line numbers gain a digit | [#1097](https://github.com/breferrari/vigia/issues/1097) |
| ✅ | Check that a reported agent reads its last note | [#1108](https://github.com/breferrari/vigia/issues/1108) |
| ✅ | Round layer sizes up in the SVG price | [#1110](https://github.com/breferrari/vigia/issues/1110) |
| ✅ | Go home when an opened worktree's folder is deleted, and find why `home_unreachable` failed once. **Found in CI on `main` at 4670ff66** | [#1115](https://github.com/breferrari/vigia/issues/1115) |
| ✅ | Go home from a removed worktree whose watch never armed. **Found while fixing #1115** | [#1117](https://github.com/breferrari/vigia/issues/1117) |
| ⬜ | Hold the last diff when both worktrees are gone. **Found by review on #1119** | [#1120](https://github.com/breferrari/vigia/issues/1120) |
| ✅ | Watch a worktree again when its folder is remade. **Found while fixing #1115** | [#1121](https://github.com/breferrari/vigia/issues/1121) |
| ✅ | Make `failed_reads_bounded` hold on a slow runner. **Found in CI on #1118** | [#1122](https://github.com/breferrari/vigia/issues/1122) |
| ✅ | Keep a click when the layout moves under it. **Found in CI on #1130** | [#1139](https://github.com/breferrari/vigia/issues/1139) |
| ✅ | Make `caught_panic_keeps_screen` hold on a slow runner. **Found in CI on #1116** | [#1124](https://github.com/breferrari/vigia/issues/1124) |
| ✅ | Make `held_note_wakes_no_agent` hold on a slow runner. **Found in CI on `main` at 1db66b62** | [#1135](https://github.com/breferrari/vigia/issues/1135) |
| ✅ | Order the second ref read in its test. **Found in CI on #1137** | [#1140](https://github.com/breferrari/vigia/issues/1140) |
| ✅ | Hold the count worker until the test has drawn. **Found on a loaded Mac** | [#1143](https://github.com/breferrari/vigia/issues/1143) |
| ✅ | Ignore an earlier run's answer at an agent's stop. **Found by review on #1137** | [#1144](https://github.com/breferrari/vigia/issues/1144) |
| ✅ | Price SVG strokes at tiny scales. **Found in the review of #1141** | [#1148](https://github.com/breferrari/vigia/issues/1148) |
| ⬜ | Clear only the notes the question counted. **Found in the review of #1138** | [#1152](https://github.com/breferrari/vigia/issues/1152) |
| ⬜ | Keep a key on the note it was pressed for. **Found in the review of #1138** | [#1153](https://github.com/breferrari/vigia/issues/1153) |
| ⬜ | Open the agent list when setup lands with a press. **Found in the review of #1138** | [#1154](https://github.com/breferrari/vigia/issues/1154) |
| ⬜ | Keep or announce a chosen agent when the list closes. **Found in the review of #1138** | [#1155](https://github.com/breferrari/vigia/issues/1155) |
| ⬜ | Bound the style sheet of an SVG. **Found while fixing #1092** | [#1156](https://github.com/breferrari/vigia/issues/1156) |

## Phase 13 — testable by construction

Milestone: [Phase 13](https://github.com/breferrari/vigia/milestone/14). Internal; rides the next release.

**Filter: can every gesture, table and status seam be tested, and is it derived rather than audited?**

| | Task | Issue |
|---|---|---|
| ⬜ | Derive sheet.rs's geometry from the table's own length | [#393](https://github.com/breferrari/vigia/issues/393) |
| ⬜ | Gate each sheet key against its row and derive the wide keys cell | [#312](https://github.com/breferrari/vigia/issues/312) |
| ⬜ | Make the rail's arrival width depend on the glyph rung | [#284](https://github.com/breferrari/vigia/issues/284) |
| ⬜ | Classify every tracked markdown file under one written-layer rule | [#504](https://github.com/breferrari/vigia/issues/504) |
| ✅ | Rename listing test bounds | [#727](https://github.com/breferrari/vigia/issues/727) |
| ✅ | Time the rename walk gate on thread CPU | [#730](https://github.com/breferrari/vigia/issues/730) |
| ⬜ | Hold the burst watch test to delivery timing | [#742](https://github.com/breferrari/vigia/issues/742) |
| ⬜ | Replace absolute-millisecond PR gates with work counts and same-run ratios, and run the budgets on a schedule | [#754](https://github.com/breferrari/vigia/issues/754) |
| ✅ | Loosen the oracle's per-case ceiling | [#798](https://github.com/breferrari/vigia/issues/798) |
| ⬜ | Test three gix 0.91 changes against git | [#811](https://github.com/breferrari/vigia/issues/811) |
| ✅ | Save the count's walk state in one struct | [#828](https://github.com/breferrari/vigia/issues/828) |
| ✅ | Test that each frame clears the walk's sides | [#844](https://github.com/breferrari/vigia/issues/844) |
| ✅ | Keep the index's mtime on the oracle's copy | [#852](https://github.com/breferrari/vigia/issues/852) |
| ⬜ | Run the frame gates' other checks in the PR suite | [#855](https://github.com/breferrari/vigia/issues/855) |
| ⬜ | Watch the Kitty first-draw gate on macOS | [#856](https://github.com/breferrari/vigia/issues/856) |
| ⬜ | Fail the suite when it writes the real config folder | [#879](https://github.com/breferrari/vigia/issues/879) |
| ⬜ | Remove what is deprecated at the next major version | [#913](https://github.com/breferrari/vigia/issues/913) |
| ⬜ | Set the rename-tracking ratio gate from measured runner headroom | [#935](https://github.com/breferrari/vigia/issues/935) |
| ⬜ | Test the config recount while the menu is open | [#938](https://github.com/breferrari/vigia/issues/938) |
| ✅ | Decide whether the gix boundary check sees method calls. **Not planned** | [#939](https://github.com/breferrari/vigia/issues/939) |
| ✅ | Wait for chunk 2 in the `cancel_open` test | [#940](https://github.com/breferrari/vigia/issues/940) |
| ⬜ | Test the worktree watch budget at its edge | [#947](https://github.com/breferrari/vigia/issues/947) |
| ⬜ | Attribute a stall in the arrival budget test | [#1002](https://github.com/breferrari/vigia/issues/1002) |

## Phase 14 — the instruments

Milestone: [Phase 14](https://github.com/breferrari/vigia/milestone/15). Internal; rides the next release.

**Filter: do the take-order, the workflow gates and publishing hold by mechanism, not by reading?**

| | Task | Issue |
|---|---|---|
| ✅ | Class every prose path as docs and merge docs-only rebases without fresh CI. **Asked by the reader; taken before #659** | [#667](https://github.com/breferrari/vigia/issues/667) |
| ✅ | Read the take-order from ROADMAP.md, not milestone titles | [#108](https://github.com/breferrari/vigia/issues/108) |
| ⬜ | Harden the bump.yml gates against reindents, echoes and env values | [#145](https://github.com/breferrari/vigia/issues/145) |
| ✅ | Fail the build when the README calls a released version unreleased. **Not planned.** **Found by review on #670** **Taken with the README rework (vigia), 2026-10-20** | [#671](https://github.com/breferrari/vigia/issues/671) |
| ✅ | Fail the flake-rate workflow when its filter matches no test. **Found on #673** | [#674](https://github.com/breferrari/vigia/issues/674) |
| ✅ | Decide whether vigia-core's public API is stable **Ruled C by the reader, 2026-10-20** | [#684](https://github.com/breferrari/vigia/issues/684) |
| ✅ | Stop a release before it builds when a vendored fork is not on crates.io | [#757](https://github.com/breferrari/vigia/issues/757) |
| ⬜ | Bring the Windows test job's time near the other platforms | [#769](https://github.com/breferrari/vigia/issues/769) |
| ⬜ | Return to the upstream crates when they release the forks' patches | [#758](https://github.com/breferrari/vigia/issues/758) |
| ✅ | Require the latest stable Rust, 1.100 | [#789](https://github.com/breferrari/vigia/issues/789) |
| ✅ | Refuse a release note that starts with a list marker. **Found in the 1.4.0 notes** | [#975](https://github.com/breferrari/vigia/issues/975) |
| ✅ | Read the test registry without curl. **Found on #1049** | [#1051](https://github.com/breferrari/vigia/issues/1051) |
| ✅ | Write fewer files in `focus_during_count`. **Found on #1040** | [#1090](https://github.com/breferrari/vigia/issues/1090) |
| ✅ | Allow fewer scored pairs in `pair_sides_read_once`. **Found on #1040** | [#1093](https://github.com/breferrari/vigia/issues/1093) |
| ✅ | Wait for the idle thread in `idle_sides_dropped`. **Found on #1093** | [#1106](https://github.com/breferrari/vigia/issues/1106) |
| ✅ | Clear the tech pack's validation warnings | [#778](https://github.com/breferrari/vigia/issues/778) |
| ✅ | Pass the required check on main again | [#787](https://github.com/breferrari/vigia/issues/787) |
| ✅ | Build `listing_ends`'s fixture without `git add` | [#801](https://github.com/breferrari/vigia/issues/801) |
| ⬜ | Call graviola's own CPU check | [#812](https://github.com/breferrari/vigia/issues/812) |
| ✅ | Delete `banner.jpg` after the next release | [#817](https://github.com/breferrari/vigia/issues/817) |
| ⬜ | Check every README image URL weekly | [#821](https://github.com/breferrari/vigia/issues/821) |
| ✅ | Cut the past-cache rename tests' time on Windows | [#830](https://github.com/breferrari/vigia/issues/830) |
| ✅ | Decide whether `FrameStats` is inside the semver promise | [#872](https://github.com/breferrari/vigia/issues/872) |
| ✅ | Pin the release-tag guard in `package.rs` | [#885](https://github.com/breferrari/vigia/issues/885) |
| ✅ | Put the release summary in the docs lane | [#886](https://github.com/breferrari/vigia/issues/886) |
| ⬜ | Plan the Intel macOS build before macos-15-intel retires | [#893](https://github.com/breferrari/vigia/issues/893) |
| ⬜ | Build crates.io installs with the release profile | [#918](https://github.com/breferrari/vigia/issues/918) |
| ⬜ | Split `collect_rows` and `wrap_rows` into their stages | [#987](https://github.com/breferrari/vigia/issues/987) |

## Phase 15 — notes for one agent

Milestone: [Phase 15](https://github.com/breferrari/vigia/milestone/16). Ships in 1.5.0, ahead of the earlier phases. *Ruled 2026-12-15, reader.* User-facing: notes can be held and sent together, and each is with one agent.

**Filter: does it let the reader send notes when ready, each to one agent?**

| | Task | Issue |
|---|---|---|
| ✅ | Store held notes and one agent per note. **Answers #970** | [#1007](https://github.com/breferrari/vigia/issues/1007) |
| ✅ | Send to the agent prompted last | [#1008](https://github.com/breferrari/vigia/issues/1008) |
| ✅ | Add a setting to hold notes | [#1009](https://github.com/breferrari/vigia/issues/1009) |
| ✅ | List notes in the header | [#1010](https://github.com/breferrari/vigia/issues/1010) |
| ✅ | Choose one agent in the note box | [#1011](https://github.com/breferrari/vigia/issues/1011) |
| ✅ | Send notes to agents elsewhere | [#1012](https://github.com/breferrari/vigia/issues/1012) |
| ✅ | Keep a sent note with its agent. **Blocks 1.5.0. Found by review on #1015** | [#1016](https://github.com/breferrari/vigia/issues/1016) |
| ✅ | Hold notes and send them together. **Asked by the reader; the seven above are its parts** | [#999](https://github.com/breferrari/vigia/issues/999) |
| ✅ | Decide whether a note carries its recipient. **Closes with #1007** | [#970](https://github.com/breferrari/vigia/issues/970) |
| ✅ | Show subagents and send them notes. **Asked by the reader** | [#1049](https://github.com/breferrari/vigia/issues/1049) |

## Phase 16 — where the branch stands

Milestone: [Phase 16](https://github.com/breferrari/vigia/milestone/17).

**Filter: does it say, without a git command, how far a branch is from its upstream?**

| | Task | Issue |
|---|---|---|
| ✅ | Show ahead and behind marks in the header. **Asked by the reader** | [#1045](https://github.com/breferrari/vigia/issues/1045) |
| ✅ | Show each worktree's ahead and behind marks in the worktree menu. **Asked by the reader** | [#1046](https://github.com/breferrari/vigia/issues/1046) |
| ✅ | Count the menu's commits right with skewed dates. **Found on #1045** | [#1052](https://github.com/breferrari/vigia/issues/1052) |

## Shelf (retired 2026-10-19)

Milestone: [Shelf](https://github.com/breferrari/vigia/milestone/5), closed.

**The shelf was retired on 2026-10-19, on the reader's order: every open item on it moved into Phases 11 to 14, and its milestone is closed.** No item waits outside a phase, so the take-order reaches all of them. A pass that judges an item not worth building declines it with evidence. The tables below are kept as a record of why each item waited. They are history, not a build order.

**Older issues, notes and the dated cells below cite "Phase 5", and every such citation means this shelf**: the milestone URL keeps `/5` from the name it carried until 2026-08-06.

| | Task | Issue |
|---|---|---|
| ✅ | Every sheet guard reads a `Regions` snapshot that is one batch stale | [#307](https://github.com/breferrari/vigia/issues/307) |
| ⬜ | A theme flip mid-session cannot reach the shell, and the blocker is crossterm's parser. **Moved to Phase 12, 2026-10-19** | [#332](https://github.com/breferrari/vigia/issues/332) |
| ✅ | Sentence test names. **Not planned** | [#553](https://github.com/breferrari/vigia/issues/553) |
| ✅ | `cargo install` cannot replace the binary while a registered `vigia mcp` holds it open on Windows | [#458](https://github.com/breferrari/vigia/issues/458) |
| ✅ | Every Windows upgrade leaves another copy of the binary behind | [#486](https://github.com/breferrari/vigia/issues/486) |
| ✅ | A symlink diffs as its target's contents, and on Windows was never reusable | [#15](https://github.com/breferrari/vigia/issues/15) |
| ✅ | The macOS watch suite fails three different ways under CI load, and it is blocking merges | [#337](https://github.com/breferrari/vigia/issues/337) |
| ✅ | The height walk trusts a cached diff by path | [#390](https://github.com/breferrari/vigia/issues/390) |
| ✅ | Four assertion messages carry a lost line continuation | [#438](https://github.com/breferrari/vigia/issues/438) |
| ✅ | The CPU clock gate takes an absolute bound once, so a loaded suite fails it | [#439](https://github.com/breferrari/vigia/issues/439) |
| ⬜ | No test can build a Shell, so a gesture's decisions must move out to be seen. **Moved to Phase 13, 2026-10-19** | [#441](https://github.com/breferrari/vigia/issues/441) |
| ✅ | What a prompting session does with a note posted into its socket is unobserved. **Moved to Phase 12, 2026-10-19** | [#444](https://github.com/breferrari/vigia/issues/444) |
| ✅ | Lift the tinyvec bound once a compiling release exists | [#397](https://github.com/breferrari/vigia/issues/397) |
| ✅ | `SHEET_KEEP` names two things, so removing a gesture reassigns the never-drop set by rank | [#464](https://github.com/breferrari/vigia/issues/464) |
| ✅ | Local gates diverge from CI | [#650](https://github.com/breferrari/vigia/issues/650) |
| ✅ | A release that removes a key can be filed as internal, and 0.42.0 was | [#467](https://github.com/breferrari/vigia/issues/467) |
| ✅ | A hidden path still wakes the watch. **Deferred by [#495](https://github.com/breferrari/vigia/issues/495): it changes what I1 measures** | [#501](https://github.com/breferrari/vigia/issues/501) |
| ✅ | A note's rows are built whole before the clamp trims them. **Deferred by [#452](https://github.com/breferrari/vigia/issues/452): the steady frame is 12.557ms against 12.483ms as prose, and it is the frame an answer arrives on that scales** | [#530](https://github.com/breferrari/vigia/issues/530) |
| ✅ | The caret row's weight is the one modifier a theme file cannot reach | [#195](https://github.com/breferrari/vigia/issues/195) |
| ⬜ | Three overlays are kept apart by hand in eight places. **Deferred by [#511](https://github.com/breferrari/vigia/issues/511) and again by [#508](https://github.com/breferrari/vigia/issues/508): a refactor of the two that predate the branches that found it.** [#519](https://github.com/breferrari/vigia/issues/519) is its duplicate, filed before this row was found and closed against it. **Moved to Phase 13, 2026-10-19** | [#515](https://github.com/breferrari/vigia/issues/515) |
| ⬜ | The sheet's tables are audited, not derived, so the keymap can still drift into them. **Moved to Phase 13, 2026-10-19** | [#312](https://github.com/breferrari/vigia/issues/312) |
| ✅ | A body-file path the leak guard cannot read is allowed in silence. **Found by [#508](https://github.com/breferrari/vigia/issues/508), which published a session URL past it** | [#520](https://github.com/breferrari/vigia/issues/520) |
| ✅ | A gate can rebuild its expected value from the value under test, and one did | [#499](https://github.com/breferrari/vigia/issues/499) |
| ✅ | The fingerprint cannot see a timestamp-preserving write. **Moved to Phase 12, 2026-10-19** | [#16](https://github.com/breferrari/vigia/issues/16) |
| ✅ | Two paths differing outside UTF-8 collapse onto one cache key. **Moved to Phase 12, 2026-10-19** | [#17](https://github.com/breferrari/vigia/issues/17) |
| ✅ | A frame reads a whole file to discover it is binary | [#18](https://github.com/breferrari/vigia/issues/18) |
| ✅ | An idle frame is one `stat` per changed file. **Moved to Phase 11, 2026-10-19** | [#19](https://github.com/breferrari/vigia/issues/19) |
| ✅ | `take-next`: the pre-flight cannot see an untracked spec prerequisite | [#34](https://github.com/breferrari/vigia/issues/34) |
| ✅ | The bulk-rewrite I9 gate is flaky on macOS hosted runners | [#36](https://github.com/breferrari/vigia/issues/36) |
| ✅ | Rename tracking and the non-streaming walk, at ten thousand files. **Moved to Phase 11, 2026-10-19** | [#48](https://github.com/breferrari/vigia/issues/48) |
| ⬜ | The thesis workload, measured from real use rather than a fixture. **Moved to Phase 11, 2026-10-19** | [#72](https://github.com/breferrari/vigia/issues/72) |
| ✅ | Default view: unstaged only, or working-tree-vs-HEAD. **Moved to Phase 12, 2026-10-19** | [#50](https://github.com/breferrari/vigia/issues/50) |
| ✅ | I7 is measured without the highlighter, and the first parse costs 98ms | [#51](https://github.com/breferrari/vigia/issues/51) |
| ✅ | The heat projection's cost follows the file rather than the window | [#55](https://github.com/breferrari/vigia/issues/55) |
| ✅ | The chrome may be too dim to read on a real terminal | [#60](https://github.com/breferrari/vigia/issues/60) |
| ✅ | `G` leaves the pane short, and the first scroll yanks it back a screenful | [#62](https://github.com/breferrari/vigia/issues/62) |
| ✅ | The row wash drops a column under every wide glyph. **Not on screen: the backend never receives a wide glyph's second cell; the gate now reads what a terminal draws** | [#63](https://github.com/breferrari/vigia/issues/63) |
| ✅ | A file the attributes declare binary is diffed as text anyway | [#68](https://github.com/breferrari/vigia/issues/68) |
| ✅ | An LFS-tracked text file diffs its pointer against its content | [#69](https://github.com/breferrari/vigia/issues/69) |
| ✅ | The settle margin's cost is bounded structurally and unbounded temporally. **Moved to Phase 11, 2026-10-19** | [#73](https://github.com/breferrari/vigia/issues/73) |
| ✅ | The `gix` status surface is load-bearing on every budget with no seam. **Moved to Phase 13, 2026-10-19** | [#74](https://github.com/breferrari/vigia/issues/74) |
| ✅ | A push to `main` was cancelled where the concurrency guard says it cannot be | [#75](https://github.com/breferrari/vigia/issues/75) |
| ✅ | `take-next`: a deferral reason is a dated claim and nothing re-reads one | [#76](https://github.com/breferrari/vigia/issues/76) |
| ✅ | The wheel ignores the pointer, and the thumb it draws cannot be grabbed | [#79](https://github.com/breferrari/vigia/issues/79) |
| ✅ | A washed row may be reaching the scrollbar column, or the terminal is | [#81](https://github.com/breferrari/vigia/issues/81) |
| ✅ | The row's two fixed runs allocate a byte each, per content row per frame | [#171](https://github.com/breferrari/vigia/issues/171) |
| ✅ | A steady worktree saturates half the band, because the factor above the mean was never measured on this signal. **Closed by [#457](https://github.com/breferrari/vigia/issues/457): the element is gone** | [#281](https://github.com/breferrari/vigia/issues/281) |
| ✅ | A wider pane can take a row off the body, and the diff pays it | [#283](https://github.com/breferrari/vigia/issues/283) |
| ⬜ | The rail's arrival width is derived at the block rung, and a dense rung climbs earlier. **Moved to Phase 13, 2026-10-19** | [#284](https://github.com/breferrari/vigia/issues/284) |
| ✅ | `take-next` sorts milestones by a field that is null on every one of them | [#83](https://github.com/breferrari/vigia/issues/83) |
| ✅ | A repeated `base` reports itself with eighteen spaces mid-sentence | [#88](https://github.com/breferrari/vigia/issues/88) |
| ✅ | The worktree name skips the control-character transformation content rows get. **Moved to Phase 12, 2026-10-19** | [#89](https://github.com/breferrari/vigia/issues/89) |
| ✅ | `render` promises any area is legal, and an area taller than its buffer panics | [#91](https://github.com/breferrari/vigia/issues/91) |
| ✅ | The diff's total height is taken from the cache by presence, not by validity | [#84](https://github.com/breferrari/vigia/issues/84) |
| ✅ | `FrameStats::bytes` conflates bytes counted with bytes diffed | [#85](https://github.com/breferrari/vigia/issues/85) |
| ✅ | `Worktree::measure` has no test over a real repository | [#86](https://github.com/breferrari/vigia/issues/86) |
| ✅ | `take-next`: pre-flight the spec against the tracker | [#20](https://github.com/breferrari/vigia/issues/20) |
| ✅ | The heat strip and scrollbar tracks resolve to the colour of the pane behind them. **Already true by #214 and #322's values; gated here** | [#98](https://github.com/breferrari/vigia/issues/98) |
| ✅ | The character walk is bounded per span rather than per row | [#106](https://github.com/breferrari/vigia/issues/106) |
| ✅ | The take-order is derived from milestone titles, when the roadmap already holds it. **Moved to Phase 14, 2026-10-19** | [#108](https://github.com/breferrari/vigia/issues/108) |
| ✅ | `Esc` closes the gestures sheet and `SPEC.md` says it does not | [#391](https://github.com/breferrari/vigia/issues/391) |
| ✅ | The clipboard write's failure branch is unreachable by any test | [#392](https://github.com/breferrari/vigia/issues/392) |
| ⬜ | `sheet.rs` restates two dozen constants the table's own length implies. **Moved to Phase 13, 2026-10-19** | [#393](https://github.com/breferrari/vigia/issues/393) |
| ✅ | A `core.autocrlf` or `.git/info/attributes` change is invisible to the cache guard | [#111](https://github.com/breferrari/vigia/issues/111) |
| ✅ | A denied rustdoc lint that no job runs | [#131](https://github.com/breferrari/vigia/issues/131) |
| ✅ | `take-next` reads Copilot's line comments with the wrong login | [#132](https://github.com/breferrari/vigia/issues/132) |
| ✅ | `MIN_TICKS` restates `MIN_FRAMES`, and the queue it looks like it guards is unbounded | [#114](https://github.com/breferrari/vigia/issues/114) |
| ✅ | 0.1.1: the crate carries no LICENSE, and Windows posture is still unstated | [#135](https://github.com/breferrari/vigia/issues/135) |
| ⬜ | 0.1.1: trusted publishing, so the crates.io token stops existing. **Moved to Phase 14, 2026-10-19** | [#141](https://github.com/breferrari/vigia/issues/141) |
| ✅ | The bump cannot move a protected main, because the checks it needs can never arrive | [#143](https://github.com/breferrari/vigia/issues/143) |
| ⬜ | The workflow gates read text, and text has more spellings than the mechanism. **Moved to Phase 14, 2026-10-19** | [#145](https://github.com/breferrari/vigia/issues/145) |
| ✅ | decision: a bonus hint rung is never worth a row, and nobody ruled whether it is worth a readout | [#147](https://github.com/breferrari/vigia/issues/147) |
| ✅ | Pointer motion draws a full frame, and I1's letter says it should not | [#154](https://github.com/breferrari/vigia/issues/154) |
| ✅ | §5.1 says the deliberate departures are two, and enumerates four | [#156](https://github.com/breferrari/vigia/issues/156) |
| ✅ | The absolute frame budgets flake on shared runners, and the failure reads as a regression | [#178](https://github.com/breferrari/vigia/issues/178) |
| ⬜ | Under a default tmux, a non-active pane may get no mouse events at all. **Moved to Phase 12, 2026-10-19** | [#188](https://github.com/breferrari/vigia/issues/188) |
| ✅ | `App::chrome` takes four pointer marks positionally, and every new mark churns thirty call sites | [#191](https://github.com/breferrari/vigia/issues/191) |
| ✅ | The churn band's heights are ungated, so three mutations to its stacking survive | [#225](https://github.com/breferrari/vigia/issues/225) |
| ✅ | WSL inside Windows Terminal gets no row wash, because `WT_SESSION` is read only on Windows | [#226](https://github.com/breferrari/vigia/issues/226) |
| ✅ | `gh pr checks --watch` reports green while the matrix has not started | [#236](https://github.com/breferrari/vigia/issues/236) |
| ✅ | The caret, the pulse and the elision markers are drawn outside CP437 with no rung. **Moved to Phase 12, 2026-10-19** | [#237](https://github.com/breferrari/vigia/issues/237) |
| ✅ | The CPU attribution clock under-reports on a loaded Windows runner | [#246](https://github.com/breferrari/vigia/issues/246) |
| ✅ | A heat strip finer than its file draws a solid change as dashes | [#230](https://github.com/breferrari/vigia/issues/230) |
| ✅ | A churn sample buys the file size the status walk already paid for | [#233](https://github.com/breferrari/vigia/issues/233) |
| ✅ | The churn band measures how many files were written, not how much changed. **Closed by [#457](https://github.com/breferrari/vigia/issues/457): the element is gone** | [#232](https://github.com/breferrari/vigia/issues/232) |
| ✅ | A screenful of one-line-paragraph prose costs 117ms with every pattern already compiled | [#261](https://github.com/breferrari/vigia/issues/261) |
| ✅ | `watch.rs` takes budget slack and CI never gives it any | [#263](https://github.com/breferrari/vigia/issues/263) |
| ⬜ | A fenced code block costs 32 to 60ms of parse, and #261's guard does not reach it. **Moved to Phase 11, 2026-10-19** | [#264](https://github.com/breferrari/vigia/issues/264) |
| ⬜ | The residual after #261 is a diffuse Markdown parse cost, largest single term an email auto-link at 94us a call. **Moved to Phase 11, 2026-10-19** | [#265](https://github.com/breferrari/vigia/issues/265) |
| ✅ | ci complete fails on every draft PR, because its legs skip and it treats skipped as failure | [#267](https://github.com/breferrari/vigia/issues/267) |
| ✅ | A two-face bump with no xtask rerun leaves the committed dump stale and every gate green | [#268](https://github.com/breferrari/vigia/issues/268) |
| ✅ | holds_p99_rounds excused a uniform breach as a host stall | [#269](https://github.com/breferrari/vigia/issues/269) |
| ✅ | A commit can describe a gate it deleted, and the suite stays green because a missing gate is what no gate can see | [#289](https://github.com/breferrari/vigia/issues/289) |
| ✅ | The host-versus-work attribution needs a resolution floor, because the CPU clock is coarser than the budget it defends | [#270](https://github.com/breferrari/vigia/issues/270) |
| ✅ | `take-next` step 8 names a recurrence and prescribes a workaround, with no point at which the recurrence becomes a bug | [#290](https://github.com/breferrari/vigia/issues/290) |
| ✅ | The mutation harness is re-improvised every pass, and the same footgun has fired in four of them | [#299](https://github.com/breferrari/vigia/issues/299) |
| ✅ | A PR reached ready, mergeable and never checked, because the push and the ready raced | [#301](https://github.com/breferrari/vigia/issues/301) |
| ✅ | take-next says a draft shows no checks, and this repo's draft shows a red one | [#293](https://github.com/breferrari/vigia/issues/293) |
| ✅ | The pre-flight read a truncated board and called it drift | [#369](https://github.com/breferrari/vigia/issues/369) |
| ✅ | The pre-flight's cheapest loop is its slowest | [#371](https://github.com/breferrari/vigia/issues/371) |
| ✅ | `take-next` step 1 cannot see a session already inside its row | [#303](https://github.com/breferrari/vigia/issues/303) |
| ✅ | decision: a ledger and prose share a ceiling | [#374](https://github.com/breferrari/vigia/issues/374) |
| ⬜ | Nothing holds the written layer's two lists against the documents that exist. **Moved to Phase 13, 2026-10-19** | [#504](https://github.com/breferrari/vigia/issues/504) |
| ✅ | Clippy lints one platform, denies for three | [#376](https://github.com/breferrari/vigia/issues/376) |
| ✅ | A row's wrap and its frame are sized by two expressions that disagree by two columns | [#474](https://github.com/breferrari/vigia/issues/474) |
| ✅ | A hidden directory wakes the watch on macOS | [#599](https://github.com/breferrari/vigia/issues/599) |
| ✅ | The bar's span is spelled at each call site rather than decided once for the map and the painter | [#424](https://github.com/breferrari/vigia/issues/424) |
| ✅ | A subject the notes filter drops is only a workflow notice. **Closed 2026-10-19: resolved by #611** | [#524](https://github.com/breferrari/vigia/issues/524) |
| ✅ | Status walk config stale | [#606](https://github.com/breferrari/vigia/issues/606) |
| ✅ | Watcher excludes keep opened config | [#619](https://github.com/breferrari/vigia/issues/619) |
| ✅ | Exclude files frozen at watch start | [#621](https://github.com/breferrari/vigia/issues/621) |
| ✅ | Mixed release notes fail the bump | [#624](https://github.com/breferrari/vigia/issues/624) |
| ⬜ | Short check caps wrapped breaks lower. **Moved to Phase 12, 2026-10-19** | [#661](https://github.com/breferrari/vigia/issues/661) |

**[#178](https://github.com/breferrari/vigia/issues/178) is an instrument finding and goes here rather than into a phase**, which is the rule of this file for a queue that serves the product and the mirror equally. Found while merging [#166](https://github.com/breferrari/vigia/issues/166). The absolute frame budgets fail on shared CI runners often enough to be a pattern, and each failure reads as a regression. `main` at `34f74ec` reported p99 98.96ms against the 48ms budget with **p50 9.25ms and max 255.40ms**. [#176](https://github.com/breferrari/vigia/pull/176) reported p99 73.14ms with **p50 3.67ms and max 179.78ms**, on a different test and a different platform. It passed on a re-run of the identical commit. The shape is the finding: a regression moves the median, and a runner that loses the CPU for a quantum moves two samples of 250. It is deferred and not fixed for two reasons. It did not block the product pass it interrupted (one re-run cleared it). And the fix is a ruling about where budgets are measured, not a patch. It is worth filing because [#142](https://github.com/breferrari/vigia/pull/142) already recorded one of these and reported it honestly. That is the right handling and also the warning: the third time, nobody reads the numbers. **Closed 2026-08-17 by [#212](https://github.com/breferrari/vigia/issues/212)**. It is the entry above, not a repeat of it. The gate attributes a breach with thread CPU time instead of re-measuring it and believing the result. So the gate can say whether the time went into work or into waiting for a CPU.

**[#188](https://github.com/breferrari/vigia/issues/188) is here because it needs a person at a terminal, and it is the largest unverified thing this repository currently believes about its own mouse.** Found while reversing [#123](https://github.com/breferrari/vigia/issues/123), by reading tmux's source to check a claim that ruling was about to make about `focus-events`. The reading is that `server_client_reset_state` takes its mode from the **active** pane and unions `MODE_MOUSE_ALL` across panes only inside a guard on the `mouse` option, and that option defaults to off. If that is right, under a default tmux nobody ever requests `?1003h` for a non-active pane. Then `vigia`, beside the agent the reader types in, receives no wheel, no click and no drag at all. §11.1 describes all three without that qualification. **Deferred rather than folded into #123 for the reason that ruling exists**: had that ruling, written to correct exactly that error, asserted an unverified mechanism about shipped behaviour, the ruling would have been the error again, one level down. It is a Shelf entry and not a Phase 8 row because it is not a look-and-feel question and because no product pass is blocked by it: hover degrades to its residual rung either way. To settle it, run one `tmux new-session` at the default and one with `set -g mouse on`. That takes a minute for somebody with a terminal. It is unreachable from here.


### Deferral record

Items that surfaced mid-phase and would have derailed the block they surfaced in. Deferral is a first-class outcome recorded here, not a dropped ball and not scope creep absorbed silently. Each one carries the phase it moved to.

| Item | Surfaced | Moved to | Why |
|---|---|---|---|
| Local gates diverge from CI ([#650](https://github.com/breferrari/vigia/issues/650)) | #647, 2026-10-19 | Shelf, taken same day | `checks.sh` counted a draft run as green because no rules file said `ci.yml` skips drafts. The local commands also left out the doc build, so a doc warning reached the ready run. |
| A theme flip mid-session cannot reach the shell ([#332](https://github.com/breferrari/vigia/issues/332)) | Phase 8, 2026-09-30 | Shelf, then Phase 12 on 2026-10-19 | Ruled 2026-09-30, reader: wait for upstream. crossterm 0.29.0 parses the mode 2031 reply as incomplete and never delivers it. The fix is crossterm-rs/crossterm#1106, open. Comes back when a crossterm release carries it. |
| A visible change that names no key is filed as internal, and 0.48.0's notes lost one ([#523](https://github.com/breferrari/vigia/issues/523)) | 0.48.0, 2026-09-11 | Shelf, taken same day | Found by reading 0.48.0's published notes after the release ran green. `changelog-entry.sh` dropped `A list behind the token puts the pane at any commit` on the word `token`. The list carried that word for the release's own credentials, and the pane now draws it in its header. The allow pass that exists for this case asks for a backticked key, and the subject has none. The notes and the changelog are corrected by hand. This is the second occurrence of [#467](https://github.com/breferrari/vigia/issues/467)'s class with a different word. So the fix widens the allow pass rather than tuning the drop list again: `the pane` survives it. The measurement covered every first-parent subject to 0.48.0. It recovered two visible changes, and that entry let no internal subject through. |
| A subject the notes filter drops is reported only as a workflow notice ([#524](https://github.com/breferrari/vigia/issues/524)) | #523, 2026-09-11 | Shelf, then closed on 2026-10-19 (resolved by #611) | Split out of #523. It is the part that let the defect ship. The script already names every subject it drops, and its own comment says why: a drop is invisible everywhere else. A `::notice::` on a release run that went green is read by nobody, so the remedy does not reach. Shelved rather than taken there because any shape that reaches a person puts the drops in the release's published text. That is a ruling about what a reader sees. |
| Nothing holds the written layer's two lists against the documents that exist ([#504](https://github.com/breferrari/vigia/issues/504)) | #374, 2026-09-10 | Shelf, then Phase 13 on 2026-10-19 | Found by the altitude pass over #374. Closing it means classifying every tracked `.md` as prose, ledger or out of the rule's reach. That is a ruling about each of them, and it goes a long way past what #374 asked. `register.rs::markdown()` already finds the population. What is missing is the ruling on the third bucket. |
| A row's wrap and its frame are sized by two expressions that disagree by two columns ([#474](https://github.com/breferrari/vigia/issues/474)) | #466, 2026-09-08 | Shelf, taken 2026-09-09 | Found while measuring the enclosure's width rung. `View::layout` wraps at `content_width(gutter, width)`. `Renderer::note_row` draws at `glyphs.width - line_origin(gutter)`. Below some width the second runs two columns past the first: at fifteen columns a body wraps at seven inside a box whose inner width is nine. `content` is what every content line wraps at, not only a note's. So moving either expression moves the wrap of every line at narrow widths, and it needs the wrap suite around it. That is a width contract beside #466's one column. It is also why the enclosure's rung has no gate on its wide side: `edge_width` set one column wider survives the whole suite, but one column narrower goes red at once. The slack is what no drawn edge can see, and it is two columns. The edge is not cut until the third shave, because the room it is drawn in runs that far past the content the boundary was decided on |
| The sheet has no roomy rung: no air, no sections, and a reorder that would invert the keep-set ([#285](https://github.com/breferrari/vigia/issues/285)) | #220, 2026-08-24 | Phase 8 | #220 carried three rungs under one title, which is #125's shape. Split before a plan was written. This rung needs a display reorder, and the height ladder's keep-set depends on that order. So it cannot ride along with the width rung. |
| At the residual floor the sheet still drops gestures in silence, and reaching them is an input-model ruling ([#286](https://github.com/breferrari/vigia/issues/286)) | #220, 2026-08-24 | Phase 8 | The half no column trading can reach, on a pane short and narrow at once. Reaching it is an input-model ruling against B12's *it is not a mode*. #220 and #285 block it, because both move the heights at which dropping starts. |
| The sheet omits a gesture the README teaches, and the gate for exactly that is a hand-written list ([#288](https://github.com/breferrari/vigia/issues/288)) | #220, 2026-08-24 | Phase 8 | Pre-existing, found by #220's docs audit. Adding a row to `MOUSE` re-measures the two-column rung that #220 just pinned in `SPEC.md` §11.1, so it is a re-measurement rather than a line. |
| A release that removes a key can be filed as internal, and 0.42.0 was ([#467](https://github.com/breferrari/vigia/issues/467)) | #457, 2026-09-08 | Shelf, taken | Found by reading 0.42.0's published notes after the release ran green. `changelog-entry.sh` drops any subject matching `rulings?`. `CLAUDE.md` requires a revoked ruling to be deleted in the same commit as the change it governed, so the two always share a subject. The notes and the changelog are corrected by hand. The filter is instrument work, and it is shelved for that reason. |
| The `tinyvec` bound blocks the fix that would lift it ([#397](https://github.com/breferrari/vigia/issues/397)) | #396, 2026-09-03 | Shelf, taken | `<1.13` excludes 1.13.1 and everything after it, so this repository is pinned to the version before the fix and cannot take the correction. There is nothing to do until upstream yanks 1.13.0 or ships a compiling release. The row exists so that a temporary pin does not become permanent by silence. |
| A commit can describe a gate it deleted, and the suite stays green because a missing gate is what no gate can see ([#289](https://github.com/breferrari/vigia/issues/289)) | #220, 2026-08-24 | Shelf | Instrument work, so the Shelf rather than a phase: #220 was not blocked by it. Two probe removals two days apart each took real gates with them and both commits described the gates they had deleted. |
| The mutation harness is re-improvised every pass, and the same footgun has fired in four of them ([#299](https://github.com/breferrari/vigia/issues/299)) | #286, 2026-08-24 | Shelf | Instrument work, so the Shelf rather than a phase: #286 was not blocked by it, only slowed. In #286's pass, `git checkout -- <file>` reverted a mutation on a dirty tree and destroyed uncommitted work three times. The vault records the same trap on 2026-07-30 (which already called it a repeat) and twice more on 2026-08-22. |
| `take-next` step 8 names a recurrence and prescribes a workaround, with no point at which the recurrence becomes a bug ([#290](https://github.com/breferrari/vigia/issues/290)) | #220, 2026-08-24 | Shelf, fixed same day | Instrument work, and #220 was not blocked by it. The vault session that audited #220's own work record surfaced it. Step 8 states that the write guard has refused nine calls running and offers hand-filing. It names no point at which that becomes a defect. |
| A screenful of one-line-paragraph prose costs 117ms with every pattern already compiled ([#261](https://github.com/breferrari/vigia/issues/261)) | #129, 2026-08-21 | Shelf | Turned up while measuring #129 and is the opposite shape to it: #129's cliff is flat in content size, this one tracks what is on screen and survives every warm. **Taken and closed 2026-08-22, and the cause recorded here when it was shelved was wrong in every part**. The real cause was Markdown's block-start lookahead exploring the inline-content alternation exponentially. Kept rather than deleted because a shelf entry recording a falsified cause is what a later reader plans against. |
| A fenced code block costs 32 to 60ms of parse, and #261's guard does not reach it ([#264](https://github.com/breferrari/vigia/issues/264)) | #261, 2026-08-22 | Shelf, then Phase 11 on 2026-10-19 | Split out of #261, which closed the prose and table case entirely in this repository and was unable to close this one. |
| The residual after #261 is a diffuse Markdown parse cost, largest single term an email auto-link at 94us a call ([#265](https://github.com/breferrari/vigia/issues/265)) | #261, 2026-08-22 | Shelf, then Phase 11 on 2026-10-19 | **Not a breach on any platform measured, and shelved for that reason rather than for cost.** After #261's guard the worst 24-line screenful of **prose** in this repository is `ROADMAP.md` at 10.03ms and `SPEC.md` at 8.81ms, both inside I9's 16ms with room, so nothing here is something a reader can feel. |
| A draft PR shows a red `ci complete`, and a draft-era run can cancel the real one | #267, 2026-08-23 | Shelf, taken | Instrument work, and the same `cancel-in-progress` grouping #301 records from the other direction. Closed by [#274](https://github.com/breferrari/vigia/issues/274). |
| ci complete fails on every draft PR, because its legs skip and it treats skipped as failure ([#267](https://github.com/breferrari/vigia/issues/267)) | #266, 2026-08-22 | Shelf | **An instrument finding, so it is shelved rather than filed into a phase**. This is this file's own rule about a queue that serves the product and the mirror equally. |
| A steady worktree saturates half the band, because the factor above the mean was never measured on this signal ([#281](https://github.com/breferrari/vigia/issues/281)) | #256, 2026-08-22 | Shelf, closed by #457 | Measured while sweeping #256: on a flat fixture the band puts **40 of 76 columns at full height** at eighty columns, and a saturated column carries one bit. |
| A wider pane can take a row off the body, and the diff pays it ([#283](https://github.com/breferrari/vigia/issues/283)) | #252, 2026-08-23 | Shelf | Found by a width sweep written for the rail and **not caused by it**: it reproduces at eight columns, in `Footer::plan`, on `main`, where the rail is gated on 134. |
| The rail's arrival width is derived at the block rung, and a dense rung climbs earlier ([#284](https://github.com/breferrari/vigia/issues/284)) | #252, 2026-08-23 | Shelf, then Phase 13 on 2026-10-19 | Found in #252's fourth audit round. The rail arrives at 134 because that is the one width below 328 where splitting the pane costs neither region a glance rung. `Columns::plan` takes the glyph rung. A braille or octant cell draws two buckets per column. So the stacked ladder climbs at a 119-column pane and is already past the settled rung by 133. |
| holds_p99_rounds excused a uniform breach as a host stall ([#269](https://github.com/breferrari/vigia/issues/269)) | #266, 2026-08-22 | **fixed in #266** | An instrument finding is normally shelved, but this one was **taken inside the product pass because that pass was blocked by it**: #261's new prose gate had no way to fail on the defect it exists to catch. |
| The host-versus-work attribution needs a resolution floor ([#270](https://github.com/breferrari/vigia/issues/270)) | #266, 2026-08-22 | Shelf | The residual of #269. It was split out **after the obvious fix was implemented, found broken on a shipped tier, and reverted**. That is why it is worth a row rather than a note: the next reader will reach for the same fix. |
| `take-next` step 1 cannot see a session already inside the row it hands you ([#303](https://github.com/breferrari/vigia/issues/303)) | #298, 2026-08-25 | Shelf | Instrument work, so the Shelf rather than a phase: this pass was not blocked by it, it took the next unstarted row and continued. |
| The sheet's tables are audited, not derived, so the keymap can still drift into them ([#312](https://github.com/breferrari/vigia/issues/312)) | #288, 2026-08-25 | Shelf, then Phase 13 on 2026-10-19 | Found by #288's `/simplify` round and deeper than that row's own acceptance, which is gate-side by its own words. |
| The churn band's heights are ungated ([#225](https://github.com/breferrari/vigia/issues/225)) | #159, 2026-08-18 | Shelf | Found by mutation testing during #159's audit, on code that predates it. Three mutations to `band_cell` and the arithmetic feeding it survive the whole suite, because every band gate checks presence, row count and yielding. None reads a drawn column's glyph. |
| Support every modern language ([#235](https://github.com/breferrari/vigia/issues/235)) | #161, 2026-08-18 | Shelf | Reported from a live pane while this pass was in progress, and confirmed by probing `syntect` directly rather than by reading the code. `load_defaults_newlines` carries 75 syntaxes and none of them is Swift. So `syntax_for` returns `None`, and the file draws as plain text, which is its documented ordinary case. |
| The caret row's weight is the one modifier a theme file cannot reach ([#195](https://github.com/breferrari/vigia/issues/195)) | #193, 2026-08-16 | Shelf | Raised by the altitude review on [#193](https://github.com/breferrari/vigia/issues/193), which found the stated reason for the constant false. The reason argued that the theme owns colour and the shell owns structure, and cited `CARET` and `RULE`. Those are **glyphs**, a vocabulary the theme grammar does not have at all. |
| decision: a bonus hint rung is never worth a row, and nobody ruled whether it is worth a readout ([#147](https://github.com/breferrari/vigia/issues/147)) | #121, 2026-08-14 | Shelf | §11.1's drop order puts advice above instrumentation at every width, and `HINT_BASELINE` later carved out a category that ruling predates: a rung nobody is *owed*. |
| The workflow gates read text, and text has more spellings than the mechanism ([#145](https://github.com/breferrari/vigia/issues/145)) | #143, 2026-08-11 | Shelf, then Phase 14 on 2026-10-19 | Five evasions of `package.rs`'s workflow gates. A mutation demonstrated each one, and each mutation was YAML-parsed first to confirm it landed. A reindented job defeats the fixed-column key scan. An `echo` carrying a step's name moves `step_block`'s anchor. An `env:` value satisfies `assert_precedes`. The version arithmetic and `concurrency` block have no gate at all. |
| `take-next` reads Copilot's line comments with the wrong login ([#132](https://github.com/breferrari/vigia/issues/132)) | #24, 2026-08-08 | Shelf | Step 7's `/comments` query filters on `copilot-pull-request-reviewer[bot]`, which is the login `/reviews` returns. `/comments` returns `Copilot`, so the documented command prints nothing however many comments exist. |
| A denied rustdoc lint that no job runs ([#131](https://github.com/breferrari/vigia/issues/131)) | #24, 2026-08-08 | Shelf | `lib.rs` denies `rustdoc::broken_intra_doc_links` and nothing runs `cargo doc`, so the lint has never been evaluated. Two links are broken on `main` today and `--document-private-items` exits 101 rather than documenting. |
| The take-order rests on milestone titles rather than this file ([#108](https://github.com/breferrari/vigia/issues/108)) | #83, 2026-08-04 | Phase 5, then Phase 14 on 2026-10-19 | Raised by the altitude review on [#107](https://github.com/breferrari/vigia/pull/107) and demonstrated: this file's `## Phase <n>` section order is `1 2 3 4 6 7 5`, which already carries the take-order **and** shelf-last, in a version-controlled artifact a reviewer can diff. |
| The thesis workload, measured from real use ([#72](https://github.com/breferrari/vigia/issues/72)) | Phase 6, 2026-08-07 | Shelf, then Phase 11 on 2026-10-19 | Not deferred for lacking value: it is deferred because **a pass cannot produce a week**. The evidence it needs accrues from the pane being open beside real sessions, which is happening daily. Each real-use finding files as its own issue, the way [#129](https://github.com/breferrari/vigia/issues/129) already did. |
| Default view: unstaged only, or working-tree-vs-HEAD ([#50](https://github.com/breferrari/vigia/issues/50)) | Phase 6, 2026-08-07 | Shelf, then Phase 12 on 2026-10-19 | §10's own words: "confirm against a week of real use". This is the same calendar dependency as #72, and it is shelved for the same reason. The first outside-reader datum (committed files vanishing read as *missing*) is already on #72's thread. |
| Multi-worktree view: several agent sessions at once | Market pass, 2026-07-30 | Phase 5 | The strongest differentiator after glanceability, and the most monitor-shaped. Needs the single-worktree frame path to be cheap first, or it multiplies a cost we have not paid down |
| Jujutsu and Sapling support | Market pass, 2026-07-30 | Phase 5 | Git is the thesis. A second VCS before the first one is beautiful is scope, not reach |
| A truncated `.git/index` aborts instead of reporting ([#13](https://github.com/breferrari/vigia/issues/13)) | I2a, 2026-07-30 | Phase 2, with I8 | A `gix` defect, not a frame-path one: an index shorter than the object hash underflows a slice and panics, and `panic = "abort"` makes it uncatchable. |
| A symlink diffs as its target's contents ([#15](https://github.com/breferrari/vigia/issues/15)) | I2a, 2026-07-30 | Phase 5, **reason expired, taken 2026-08-05** | Pre-existing in `Worktree::diff`, which reads through the link where git stores the target *path*. Demonstrated against git as the oracle. |
| The fingerprint cannot see a timestamp-preserving write ([#16](https://github.com/breferrari/vigia/issues/16)) | I2a, 2026-07-30 | Phase 5, then Phase 12 on 2026-10-19 | `cp -p`, `rsync -t` and `touch -r` keep the length and put the modification time back, and no margin can catch that. |
| Two paths differing outside UTF-8 collapse onto one cache key ([#17](https://github.com/breferrari/vigia/issues/17)) | I2a, 2026-07-30 | Phase 5, then Phase 12 on 2026-10-19 | `to_str_lossy` makes `FileChange::path` both the filesystem identity and the display string, and those are different jobs. |
| An idle frame is one `stat` per changed file ([#19](https://github.com/breferrari/vigia/issues/19)) | I2a, 2026-07-30 | Phase 5, **reason expired 2026-07-31, see below**, then Phase 11 on 2026-10-19 | 36.71ms at 2000 changed files against a 16ms budget, almost all of it syscalls. The fix is to revalidate what is drawn rather than everything, which I4 already licenses and which needs a UI that knows what is visible. |
| An external kill leaves the terminal in raw mode ([#24](https://github.com/breferrari/vigia/issues/24)) | I8, 2026-07-30 | Phase 5 → Phase 7, 2026-08-05 (see the pull-forward log), **taken 2026-08-08** | I8 promised "including `SIGINT`" and the shell falsified the premise: raw mode clears `ISIG` and `ENABLE_PROCESSED_INPUT`, so the interrupt key is a key event and never a signal. |
| `take-next`'s pre-flight cannot see an untracked spec prerequisite ([#34](https://github.com/breferrari/vigia/issues/34)) | #32, 2026-07-31 | Phase 5 | The pre-flight's four comparisons are all keyed on `I<n>` tokens and issue metadata. So a prerequisite stated in `SPEC.md` prose with no issue behind it is invisible to every one of them. |
| The heat projection's cost follows the file ([#55](https://github.com/breferrari/vigia/issues/55)) | #41's pre-flight, 2026-07-31 | Phase 5 | Not deferred by a session that wanted to avoid it: **nothing had ever taken it**, because it is an open `SPEC.md` §10 bullet that no issue named, which is the exact hole that [#34](https://github.com/breferrari/vigia/issues/34) added the fifth comparison for. |
| I7 is measured without the highlighter ([#51](https://github.com/breferrari/vigia/issues/51)) | #45, 2026-07-31 | Phase 5 | The same blind spot as #45's, one invariant over: I7's 20.37ms comes from `crates/vigia-core/examples/timings.rs`, which is core-only and builds no `Highlighter`, while the shipped first paint parses whatever the first screenful shows. |
| The settle margin's cost is unbudgeted ([#73](https://github.com/breferrari/vigia/issues/73)) | Craft review, 2026-07-31 | Phase 5, then Phase 11 on 2026-10-19 | Not a rediscovery of [#32](https://github.com/breferrari/vigia/issues/32), which settled the margin's **soundness** and added the gate that drives frames without ever letting the fixture settle. |
| The worktree name skips the control-character transformation ([#89](https://github.com/breferrari/vigia/issues/89)) | Audit of [#67](https://github.com/breferrari/vigia/issues/67), 2026-08-02 | Phase 5, then Phase 12 on 2026-10-19 | Found by mutation sweep rather than by use. The framing took a round to get right. It reads as `put_marked` measuring with `width_of`, while `ratatui` will drop control graphemes. So a name is marked as cut when only invisible characters did not fit. |
| `render` promises any area is legal and panics on a tall area ([#91](https://github.com/breferrari/vigia/issues/91)) | Audit of [#77](https://github.com/breferrari/vigia/issues/77), 2026-08-03 | Phase 5 | Found by an adversarial pass on [#77](https://github.com/breferrari/vigia/issues/77), which introduced an **x-axis** instance of the same defect and fixed that one: the footer's recolouring pass walks columns by index where every other writer clips. |
| A repeated `base` reports itself with eighteen spaces ([#88](https://github.com/breferrari/vigia/issues/88)) | Audit of [#67](https://github.com/breferrari/vigia/issues/67), 2026-08-02 | Phase 5 | Found by an audit agent reading `theme.rs` for a doc-comment correction rather than by using the tool. A two-line string literal lost its continuation backslash, so eighteen columns of source indentation reach a reader's terminal inside an error message. It has shipped since [#61](https://github.com/breferrari/vigia/pull/61). |
| Five findings from using the pinned list ([#77](https://github.com/breferrari/vigia/issues/77), [#78](https://github.com/breferrari/vigia/issues/78), [#79](https://github.com/breferrari/vigia/issues/79), [#80](https://github.com/breferrari/vigia/issues/80), [#81](https://github.com/breferrari/vigia/issues/81)) | #66, 2026-08-02 | Phase 3 and Phase 8 | Reported by running the branch rather than by reading it. This is the fourth time that method found something here, after [#30](https://github.com/breferrari/vigia/issues/30), [#45](https://github.com/breferrari/vigia/issues/45) and [#57](https://github.com/breferrari/vigia/issues/57). |
| `take-next` picks a phase by an undefined sort ([#83](https://github.com/breferrari/vigia/issues/83)) | The Phase 4 re-housing, 2026-08-01 | Phase 5 | Step 1 sorts milestones by `due_on` and **every milestone here has none**, so the order is whatever the API returns. |
| The diff's total height can be one edit stale ([#84](https://github.com/breferrari/vigia/issues/84)) | [#66](https://github.com/breferrari/vigia/issues/66)'s branch, 2026-08-02 | Phase 5 | Found while building the row-exact bar and **attempted on the branch that found it**. That is where the deferral is owed an argument rather than a note. |
| A deferral reason is a dated claim ([#76](https://github.com/breferrari/vigia/issues/76)) | The shelf itself, 2026-08-01 | Phase 5 | Second instance, so it is a pattern rather than an incident. [#19](https://github.com/breferrari/vigia/issues/19)'s reason named a precondition Phase 2 then met. It sat expired for a whole phase until a session happened to read the shelf. The section above this table exists because of it. |
| A `main` run was cancelled at queue time ([#75](https://github.com/breferrari/vigia/issues/75)) | #65's merge, 2026-08-01 | Phase 5 | `ci.yml` sets `cancel-in-progress` false on `main` and says why in a comment: *"a commit nobody verified lands looking like it was"*. The run for `5c8af44` was cancelled before a single job started. Regrouped 2026-10-20 by the reader (`REVOCATIONS.md`). |
| An agent's write is how the grammar compile arrives ([#129](https://github.com/breferrari/vigia/issues/129)) | #72, 2026-08-07 | Phase 8 | This repository's first finding from a *worktree* rather than from a fixture. It is a shape `SPEC.md` §10 already knew about, arriving by a route nobody wrote down. §10 lists the ways a reader meets a cold grammar parse and every one is a key they pressed: `G`, a follow jump, scrolling up. |
| No seam between this crate and `gix` ([#74](https://github.com/breferrari/vigia/issues/74)) | Craft review, 2026-07-31 | Phase 5, then Phase 13 on 2026-10-19 | The status walk, rename tracking, the attributes stack and the filter machinery are consumed directly and widely. So §3's budgets are a **transitive** property of a pre-1.0 dependency's implementation. |
| Pointer motion draws a full frame ([#154](https://github.com/breferrari/vigia/issues/154)) | I1, 2026-08-15 | Phase 8 | Found while ruling [#123](https://github.com/breferrari/vigia/issues/123), which changes no source: this has been true since the mouse landed in Phase 2. |
| A note's rows are built whole before the clamp trims them ([#530](https://github.com/breferrari/vigia/issues/530)) | 2026-09-12 | Shelf | Not an I9 breach: the steady frame holds at 12.6ms. Only the frame an answer arrives on scales with its length, and that is paid once. |
| Three overlays are kept apart by hand in eight places ([#515](https://github.com/breferrari/vigia/issues/515)) | #511, 2026-09-11 | Shelf, then Phase 13 on 2026-10-19 | A structural refactor across the Shell. Nothing is broken: B22 holds today, by hand. |
| What a prompting session does with a posted note is unobserved ([#444](https://github.com/breferrari/vigia/issues/444)) | B21, 2026-09-07 | Shelf, then Phase 12 on 2026-10-19, observed by the reader 2026-10-20 | Needs a person running two panes with a session that prompts. An agent cannot observe it. |
| No test can build a Shell ([#441](https://github.com/breferrari/vigia/issues/441)) | #420, 2026-09-06 | Shelf, then Phase 13 on 2026-10-19 | Needs a ruling on the harness shape before it is built. It changes how every gesture is tested. |
| sheet.rs restates constants the table implies ([#393](https://github.com/breferrari/vigia/issues/393)) | #386, 2026-09-03 | Shelf, then Phase 13 on 2026-10-19 | Test-only. The suite restates the renderer on purpose, so only derivations from its own tables are safe. |
| watch.rs evicts an arbitrary path ([#368](https://github.com/breferrari/vigia/issues/368)) | 2026-08-28 | Shelf | Has an open PR, #531, from another session. |
| The caret, the pulse and the elision markers are outside CP437 ([#237](https://github.com/breferrari/vigia/issues/237)) | #159, 2026-08-18 | Shelf, then Phase 12 on 2026-10-19 | Needs a ruling and evidence from a console font without those glyphs. |
| Under a default tmux a non-active pane may get no mouse events ([#188](https://github.com/breferrari/vigia/issues/188)) | #123, 2026-08-16 | Shelf, then Phase 12 on 2026-10-19 | Needs a person in tmux to observe it. |
| 0.1.1: trusted publishing, so the crates.io token stops existing ([#141](https://github.com/breferrari/vigia/issues/141)) | 2026-08-09 | Shelf, then Phase 14 on 2026-10-19 | Needs the reader to register the trusted publisher on crates.io. |
| Rename tracking and the non-streaming walk, at ten thousand changed files ([#48](https://github.com/breferrari/vigia/issues/48)) | #34, 2026-07-31 | Shelf, then Phase 11 on 2026-10-19 | A frame-path redesign measured at a scale no reader has reported. The §10 bullets stay open. |
| Status walk config stale ([#606](https://github.com/breferrari/vigia/issues/606)) | #111, 2026-09-30 | Shelf | Found by #111's altitude review. Reloading the one repository means a borrow at each of its 12 readers, on the status path. The diff is already correct, and only a file that differs by line endings alone can be listed wrongly. |
| Watcher excludes keep opened config ([#619](https://github.com/breferrari/vigia/issues/619)) | #606, 2026-09-30 | Shelf | Found by #617's review. Only a changed `core.excludesFile` shows it, and the fix changes how the shell holds its watcher. |
| Exclude files frozen at watch start ([#621](https://github.com/breferrari/vigia/issues/621)) | #619, 2026-09-30 | Shelf | Found by #619's review. It predates #619, and only an edit to `.git/info/exclude` or the excludes file shows it. |
| Mixed release notes fail the bump ([#624](https://github.com/breferrari/vigia/issues/624)) | #368, 2026-09-30 | Shelf | Found by #531's review. It is release machinery, not the burst cap, and #531 avoids it by writing its own squash body. |
| Short check caps wrapped breaks lower ([#661](https://github.com/breferrari/vigia/issues/661)) | #644, 2026-10-19 | Shelf, then Phase 12 on 2026-10-19 | Found by #657's review. A one-frame restart with no visible defect. |

#### A deferral reason is a dated claim like any other

**Worked instance, and the one that made this a heading: [#19](https://github.com/breferrari/vigia/issues/19).** It went to Phase 5 because the fix *"needs a UI that knows what is visible"*, and Phase 2 shipped that UI: I4 makes the shell diff only what it draws, and [#32](https://github.com/breferrari/vigia/issues/32) measured the consequence. Over the same fixture and event, the core ran **98 of 182 frames over the 16ms budget** and the shell ran **0 of 1060**. The precondition the deferral named had already been met for a phase.

That does not make it urgent. Nothing ships the core alone, so the breach is on no path a user is on. Both branches are real and argue opposite ways: **for taking it**, principle 2 says the budgets are the product. This is a measured I9 breach, and every new element is another caller of the walk it is about. **For leaving it**, it is invisible in the shipped binary. The shelf exists precisely so that mid-phase discoveries do not derail the block they surfaced in. **Recorded as an open decision rather than settled by default.** What is not acceptable is the state it was in until 2026-07-31: filed under a blocker that had already dissolved, so nobody was going to revisit it. Decide it when Phase 3 closes at the latest.

**So a shelf entry is re-read against its own reason, not only against its priority**, and that is the exit trigger this table needs to have one at all. It fires on the same occasion the entry trigger does: every pass that files a row here asks, of one existing row, whether the reason it carries is still true.

**A drift check that only ever pays on the backlog it was written against has not been shown to work.** Preflight's fifth comparison found five §10 bullets no issue named on its first run, which is what it was written for. On its second run it found a sixth ([#55](https://github.com/breferrari/vigia/issues/55)), a bullet added since. The second run is the one that established the check catches drift rather than a known gap.

## Pull-forward log

Items that moved into an *earlier* phase than planned. Recorded for the same reason as deferrals: so that movement is visible. Over time the balance of this list against the shelf says whether the plan was too ambitious or too cautious.

| Item | Moved | Why |
|---|---|---|
| Text renames by git's rule ([#734](https://github.com/breferrari/vigia/issues/734)) | Ahead of Phase 12, 2026-10-21 | The git oracle ([#681](https://github.com/breferrari/vigia/issues/681)) found text renames git pairs and vigia did not, and it could not land strict until they matched |
| A wall-clock bound on the rename listing test ([#727](https://github.com/breferrari/vigia/issues/727)) | Ahead of Phase 13, 2026-10-21 | It failed unrelated pull requests at random, three in one hour on 2026-10-20, so every pass paid for it. A diagnostic showed the scorer converging slowly on a loaded runner, not a walk re-arming, so the fix was a bound derived from the scorer's constants rather than a longer clock |
| `notify` named as a dependency in `SPEC.md` §6 | Into Phase 1 | I1 requires filesystem events rather than a timer, so the choice had to be made before the shell. The same pass verified that it is C-toolchain-free on all three tier-1 targets |
| Terminal restoration implemented with the shell, ahead of I8 | Into [#9](https://github.com/breferrari/vigia/issues/9) | Not scope creep and not I8 done early. A shell that takes the alternate screen without giving it back is not shippable at any stage, and `panic = "abort"` means a `Drop` alone cannot give it back, so the panic hook had to land with the code that takes the screen. What [#8](https://github.com/breferrari/vigia/issues/8) still owns is the whole of its proof, which is also the whole of the invariant |
| I2 split into I2a and I2b | During Phase 1 | The original I2 conflated incremental re-diffing with incremental re-highlighting. The two had different dependencies and different phases, and Phase 1 was unable to close while one number meant two things |
| The memory readout's Windows path ([#56](https://github.com/breferrari/vigia/issues/56)) | Into [#41](https://github.com/breferrari/vigia/issues/41), from Phase 5, twenty minutes after being shelved | Filed and closed inside one pass, which is why it is here rather than on the shelf: **the deferral reason was wrong, not merely outgrown.** #56 claimed `GetProcessMemoryInfo` needs `windows-sys` and that this adds *a new crate in the graph*, unlike `libc` on macOS. `cargo tree -i windows-sys@0.61.2 --target x86_64-pc-windows-msvc` returns a non-dev path through `gix-sec`, so the two are the same case, and `SPEC.md` §6 said so from Phase 1: the `-sys` crates `notify` pulls "are FFI declarations against facilities the OS already ships". The reusable half is not the fact but **how the error was made**: the macOS route was checked with `cargo tree`, and the Windows route was assessed from memory of what a dependency costs. Both happened in the same hour, and the same reasoning was needed for both routes and applied to only one. The 42.8ms `tasklist` measurement was never the error and is still in the spec, one job over: it is why `soak.rs` samples RSS a fixed 288 times across its window instead of per frame |
| I7 measured over the shell's first paint ([#51](https://github.com/breferrari/vigia/issues/51)) | Out of the Phase 5 shelf, 2026-08-03 | Taken ahead of its shelf because it **blocked the top of Phase 6**. [#101](https://github.com/breferrari/vigia/issues/101) asks for a first frame inside budget, and its own diagnosis said the cost was the diff's height walk and explicitly *not* #51. The measurement before planning: a first `App::view` over two files of two hundred lines costs 92.62ms, and a grammarless extension shows no step at all, so ~92ms of #101's 93ms was #51's. The half worth keeping is not which issue was right but **how the wrong one was reached**: #101 ruled #51 out on lines highlighted, which is the correct test for a per-line cost and no test at all for a compile paid once per grammar |
| Fast scrolling drops frames ([#45](https://github.com/breferrari/vigia/issues/45)) | Into Phase 3, not Phase 5 | Every sibling finding ([#15](https://github.com/breferrari/vigia/issues/15) to [#19](https://github.com/breferrari/vigia/issues/19)) went to the shelf, so the movement worth recording is that this one went the other way. Audits found those, and **using it** found this: scrolling a large diff stutters, consistently on a file mixing Japanese, emoji and Latin. I9 measured over a synthetic Rust fixture is not the claim. The claim is that this is glanceable beside an agent, and a pane that stutters under the reader's own thumb is no longer monitor-class. One mechanism is confirmed by reading: a drawn row costs its whole line rather than the pane's width. That is deliberately **not** the reason it is here. The first commit on it is a measurement, because [#32](https://github.com/breferrari/vigia/issues/32) already closed with "measure before narrowing it" and both halves of that intuition were wrong |
| An external kill leaves the terminal in raw mode ([#24](https://github.com/breferrari/vigia/issues/24)) | Out of the Phase 5 shelf into Phase 7, 2026-08-05 | The shelf's own filter is "only if daily use asks for them", and distribution changes who the daily user is. A pane closing sends exactly the signal I8 cannot catch, a tool that lives in panes is killed that way routinely, and a first-run user whose terminal comes back wrecked uninstalls rather than filing. The half worth keeping is the **re-examination that moved one and left two**: [#91](https://github.com/breferrari/vigia/issues/91) and [#63](https://github.com/breferrari/vigia/issues/63) read like release blockers by title, and their own shelf entries already established otherwise: the panic is unreachable from the binary, and the hole is unreachable on the screen. If the triage had gone by title, it would have pulled three issues forward and spent a phase on two defects no user can reach. The shelf reasons are load-bearing exactly because they are re-read at moments like this, which is what [#76](https://github.com/breferrari/vigia/issues/76) keeps saying |
| `take-next`'s undefined milestone sort ([#83](https://github.com/breferrari/vigia/issues/83)) | Out of the Phase 5 shelf, 2026-08-04 | Taken ahead of its shelf on the same grounds as [#51](https://github.com/breferrari/vigia/issues/51) above, one step earlier in the pass: #51 blocked the top of Phase 6, and this blocked **reaching** Phase 6 at all. Phase 6 is next by this file's own ordering, and step 1 returned the shelf instead. The half worth keeping is not that it was wrong but **what catches a silent wrong answer, and what does not**. The [#66](https://github.com/breferrari/vigia/issues/66) session recorded step 1 returning the wrong phase as an open thread and shipped Phase 4 work regardless, and the pass that fixed it was handed the shelf outright. A human reading roadmap prose, which the query cannot see, caught both. Nothing automatic caught either. That is why the fix is not only a better sort: pre-flight comparison 6 now checks step 1's answer against `ROADMAP.md`'s section order. If the marker is edited off, a phase is renumbered, or a milestone is renamed off `Phase <n>`, each one becomes a finding instead of a silent skip. Correct by construction and correct by evidence are different claims, and §10 already draws that line for I3 |
| Support every modern language ([#235](https://github.com/breferrari/vigia/issues/235)) | Out of the Shelf, 2026-08-19 | Shelved 2026-08-18 with the rest of [#161](https://github.com/breferrari/vigia/issues/161)'s findings and pulled forward the next day, on the evidence this repository ranks above every other kind: **the primary user is daily-driving the tool and this is what he hits.** That is the [#45](https://github.com/breferrari/vigia/issues/45) grade of finding rather than the audit grade, and the shelf's own filter is *only if daily use asks for them*. Daily use asked. **Re-verified live 2026-08-19** rather than taken on the issue's word: `highlight.rs:591` still loads `SyntaxSet::load_defaults_newlines`, `syntect` is still pinned at 5.3.0, and `syntax_for` still resolves by extension and then by whole file name with no override in between. So the 75-syntax Sublime Text 3 snapshot stands: TypeScript, TOML, Kotlin, Swift, Dart and about twenty more draw as plain text, `Cargo.toml` is unhighlighted in a tool written in Rust whose own front-page picture puts `Cargo.toml` in the file list, and two extensions resolve to the **wrong** language rather than to none. **It splits in two and the split is the point.** The mis-mappings (`.h` to Objective-C, `.sass` to Ruby Haml) are confident wrong colour, need no dependency and no spec change, and ship first. The missing set is a dependency (`two-face 0.5.2+bat-0.26.1` bundles bat's grammars as `syntect` dumps) and therefore a `SPEC.md` §6 proposal *before* it is built, per `CLAUDE.md`'s rule. Three numbers gate it, not taste: no `cc` anywhere in the graph, I7's 50ms first paint against a set load that is 318µs today, and the binary size four release archives have to carry. **Shipped 2026-08-19 as one PR rather than the predicted two**, and the `.h` row went the other way: the ruling keeps Objective-C, with `bat`'s opposite call recorded beside it in `SPEC.md` §6's table |
| The bump cannot move a protected `main` ([#143](https://github.com/breferrari/vigia/issues/143)) | Out of the Shelf, 2026-08-11 | Release infrastructure, so the Shelf is where it belongs by the rule that instrument findings wait for a product pass to be blocked by one. This is that rule applying, not an exception to it: the release button's first real run was unable to move `main` at all, so nothing shippable was able to ship until it was fixed. Taken mid-pass, ahead of Phase 8's [#121](https://github.com/breferrari/vigia/issues/121), which is untouched and still next |
| A release that removes a key can be filed as internal ([#467](https://github.com/breferrari/vigia/issues/467)) | Out of the Shelf, 2026-09-09 | Shelved the day it was found, as instrument work with no product pass blocked by it. Taken because the deferral's own reason was measured and did not survive it: the word that emptied 0.42.0 emptied three release ranges in fifty-five, two of the three wrongly, and a fourth release lost a key's line out of a section that was never empty. A filter nobody can see failing does not wait for a pass to be blocked by it. |
| `G` leaves the pane short, and the first scroll yanks it back ([#62](https://github.com/breferrari/vigia/issues/62)) | Off the Shelf, 2026-09-29 | Phase 8 had nothing left to take: #332 is blocked on crossterm. The reason it was shelved (a `G` rework that reverses §11.1) did not apply, because holding a step down at the end fixes the jolt with `G` unchanged |
| A `core.autocrlf` or `.git/info/attributes` change is invisible to the cache guard ([#111](https://github.com/breferrari/vigia/issues/111)) | Off the Shelf, 2026-09-30 | Shelf triage: still real. Two fingerprints per tick cost nothing measurable, and the filter now rebuilds from a reopened repository. |
| A `main` run was cancelled at queue time ([#75](https://github.com/breferrari/vigia/issues/75)) | Off the Shelf, 2026-09-30 | Shelf triage: the cause is now known. A concurrency group keeps one pending run, and `41311e0` and `fad6a38` were cancelled that way within minutes of the next merge. Each `main` commit was its own group until 2026-10-20, when the reader regrouped it (`REVOCATIONS.md`). |
| The bar's span is spelled at each call site ([#424](https://github.com/breferrari/vigia/issues/424)) | Off the Shelf, 2026-09-30 | Shelf triage: still real, five sites. `Areas::scrolls` decides both bars once for `regions` and `render`. |
| A two-face bump with no xtask rerun leaves the committed dump stale ([#268](https://github.com/breferrari/vigia/issues/268)) | Off the Shelf, 2026-09-30 | Shelf triage: still real, since the version was only printed. `NOTICE.md` now records it and `coverage.rs` holds it to `Cargo.lock`. |
| The host-versus-work attribution needs a resolution floor ([#270](https://github.com/breferrari/vigia/issues/270)) | Off the Shelf, 2026-09-30 | Shelf triage: still real, with its six rows written. The two unresolvable rows are tests now, and the gate fails closed under twenty ticks. |
| `watch.rs` takes budget slack and CI never gives it any ([#263](https://github.com/breferrari/vigia/issues/263)) | Off the Shelf, 2026-09-30 | Shelf triage: #291 set the slack on the test step. What was left was a gate so it cannot silently go again. |
| The CPU attribution clock under-reports on a loaded Windows runner ([#246](https://github.com/breferrari/vigia/issues/246)) | Off the Shelf, 2026-09-30 | Shelf triage: #440's best-of-five has held since. What was left was deriving the window from the 15.625ms tick and saying so in §7. |
| A heat strip finer than its file draws a solid change as dashes ([#230](https://github.com/breferrari/vigia/issues/230)) | Off the Shelf, 2026-09-30 | Shelf triage: still real, and it held back #161's 48-slice rung. Midpoint sampling fixed the dashes, and the rung landed at 229 columns. |
| Local gates diverge from CI ([#650](https://github.com/breferrari/vigia/issues/650)) | Off the Shelf, 2026-10-19 | Blocks safe merging on every pass: a green verdict from a draft run can merge a pull request no CI leg tested. |
| The mutation harness is re-improvised every pass ([#299](https://github.com/breferrari/vigia/issues/299)) | Off the Shelf, 2026-09-30 | Shelf triage: still real, every pass in this run wrote its own loop. `mutate.mjs` is the committed one. |
| A commit can describe a gate it deleted ([#289](https://github.com/breferrari/vigia/issues/289)) | Off the Shelf, 2026-09-30 | Shelf triage: still real, nothing read the messages. CI's lint job now checks every cited gate. |
| An LFS-tracked text file diffs its pointer against its content ([#69](https://github.com/breferrari/vigia/issues/69)) | Off the Shelf, 2026-09-30 | Shelf triage: still real, and #68 had just built the attribute lookup it needed. Option 1 of the issue: detect and read as binary. |
| §5.1's departure count contradicts itself ([#156](https://github.com/breferrari/vigia/issues/156)) | Off the Shelf, 2026-09-30 | Shelf triage: the ledger names one open departure, and three sentences elsewhere still counted two or three. |
| The pre-flight's cheapest-looking loop is not its slow one ([#371](https://github.com/breferrari/vigia/issues/371)) | Off the Shelf, 2026-09-30 | Shelf triage: still real, the run measured 27 seconds. Two awk passes bring it to 5.5. |
| `take-next` step 1 cannot see a session already inside the row it hands you ([#303](https://github.com/breferrari/vigia/issues/303)) | Off the Shelf, 2026-09-30 | Shelf triage: still real, since unattended runs post no plan and nothing read worktrees or branches. Pre-flight check 8 now does. |
| A deferral reason is a dated claim ([#76](https://github.com/breferrari/vigia/issues/76)) | Off the Shelf, 2026-09-30 | Shelf triage: still real. The dated-claim preamble already existed, and no check read the reasons. Pre-flight check 9 now lists the open rows whose reason cites something that changed. |
| Status walk config stale ([#606](https://github.com/breferrari/vigia/issues/606)) | Off the Shelf, 2026-09-30 | Shelf triage: still real, and the shelf reason was a cost, not a ruling. One repository reloaded in place before the walk; only the watcher keeps the one it opened. |
| Watcher excludes keep opened config ([#619](https://github.com/breferrari/vigia/issues/619)) | Off the Shelf, 2026-09-30 | Filed by #617 and still real. `gix` lets the watcher own its exclude stack, so the fix stays inside `watch.rs`. |
| Error message spacing ([#88](https://github.com/breferrari/vigia/issues/88)) | Off the Shelf, 2026-09-30 | Taken with an outside contributor's PR, which was reviewed and waiting. The instance was fixed in #440; this adds the gate over the class. |
| Burst cap eviction order ([#368](https://github.com/breferrari/vigia/issues/368)) | Off the Shelf, 2026-09-30 | Taken with an outside contributor's PR, which was reviewed and waiting. |
| Render buffer clip ([#91](https://github.com/breferrari/vigia/issues/91)) | Off the Shelf, 2026-09-30 | Taken with an outside contributor's PR, which was reviewed and waiting. The binary still cannot reach the panic. |
| Exclude files frozen at watch start ([#621](https://github.com/breferrari/vigia/issues/621)) | Off the Shelf, 2026-09-30 | Filed by #619 and still real. Two stats a tick while events flow, none while idle. |
| Mixed release notes fail the bump ([#624](https://github.com/breferrari/vigia/issues/624)) | Off the Shelf, 2026-09-30 | Taken by the unattended loop, whose merged #617 and #622 it breaks the next release on. Workflow work, which the loop takes when it blocks releasing the loop's own PRs. |
| The heat projection's cost follows the file ([#55](https://github.com/breferrari/vigia/issues/55)) | Off the Shelf, 2026-09-30 | Taken by the unattended loop when `next.sh` ran dry. The row's reason was that nothing had ever taken it, which is not a reason that can hold. The fix is a slot beside the cached diff: a file's heat strip is projected once per computed diff and served from the frame while that diff is reused, so a frame pays a copy per drawn heading and the walk over the hunks is paid once per computed diff |
| A note's rows are built whole before the clamp trims them ([#530](https://github.com/breferrari/vigia/issues/530)) | Off the Shelf, 2026-09-30 | Taken by the reader's approval of the plan when `next.sh` ran dry. The row's reason was a cost statement, not a blocker: the arrival frame of a fenced answer scaled with the answer's length and was paid once. A note is now counted whole and built only where the clamp keeps it, and a quoted block is parsed as far as the last line the frame draws, so an arrival costs a screenful |
| All 25 open Shelf items ([#16](https://github.com/breferrari/vigia/issues/16), [#17](https://github.com/breferrari/vigia/issues/17), [#19](https://github.com/breferrari/vigia/issues/19), [#48](https://github.com/breferrari/vigia/issues/48), [#50](https://github.com/breferrari/vigia/issues/50), [#72](https://github.com/breferrari/vigia/issues/72), [#73](https://github.com/breferrari/vigia/issues/73), [#74](https://github.com/breferrari/vigia/issues/74), [#89](https://github.com/breferrari/vigia/issues/89), [#108](https://github.com/breferrari/vigia/issues/108), [#141](https://github.com/breferrari/vigia/issues/141), [#145](https://github.com/breferrari/vigia/issues/145), [#188](https://github.com/breferrari/vigia/issues/188), [#237](https://github.com/breferrari/vigia/issues/237), [#264](https://github.com/breferrari/vigia/issues/264), [#265](https://github.com/breferrari/vigia/issues/265), [#284](https://github.com/breferrari/vigia/issues/284), [#312](https://github.com/breferrari/vigia/issues/312), [#332](https://github.com/breferrari/vigia/issues/332), [#393](https://github.com/breferrari/vigia/issues/393), [#441](https://github.com/breferrari/vigia/issues/441), [#444](https://github.com/breferrari/vigia/issues/444), [#504](https://github.com/breferrari/vigia/issues/504), [#515](https://github.com/breferrari/vigia/issues/515), [#661](https://github.com/breferrari/vigia/issues/661)) | Shelf → Phases 11 to 14, 2026-10-19 | Reader, 2026-10-19: the shelf is retired and every open issue sits in a phase. #524 closed the same day, resolved by #611. |
| Class every prose path as docs ([#667](https://github.com/breferrari/vigia/issues/667)) | Phase 14, 2026-10-19 | Reader, 2026-10-19: taken before #659. |
| Bound every test, CI job and mutation run in time ([#676](https://github.com/breferrari/vigia/issues/676)) | Phase 14, 2026-10-20 | Reader, 2026-10-20: "This must be fixed within this milestone." Moved to Phase 9, where it gates 1.2.0, and taken before #639 finishes. |
| The foundation block ([#683](https://github.com/breferrari/vigia/issues/683), [#685](https://github.com/breferrari/vigia/issues/685), [#515](https://github.com/breferrari/vigia/issues/515), [#441](https://github.com/breferrari/vigia/issues/441), [#682](https://github.com/breferrari/vigia/issues/682), [#677](https://github.com/breferrari/vigia/issues/677), [#681](https://github.com/breferrari/vigia/issues/681), [#74](https://github.com/breferrari/vigia/issues/74), [#141](https://github.com/breferrari/vigia/issues/141)) | Phases 12 to 14, 2026-10-20 | Reader, 2026-10-20: right after 1.2.0 and before Phase 11. |
| Observe what a prompting session does with a posted note ([#444](https://github.com/breferrari/vigia/issues/444)) | Phase 12, 2026-10-20 | Reader, 2026-10-20: into Phase 11. |
| Give the picture change mask its own theme key ([#710](https://github.com/breferrari/vigia/issues/710)) | Phase 12, 2026-10-20 | Reader, 2026-10-20: moved into 1.2.0, filed the same day in Phase 12. |

---

## How work is taken

One task, taken to done, before the next. See `.claude/skills/take-next/`.

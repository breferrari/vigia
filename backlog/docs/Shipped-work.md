---
id: doc-3
title: Shipped work
created_date: '2026-12-24T17:22:22Z'
---
The done rows of every phase, moved whole from the roadmap file on 2026-12-24. Open work is in the tasks, and an open phase's own text is in its milestone.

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

vigia2's lane:

| | Task | Issue |
|---|---|---|
| ✅ | Test the diff engine against git with generated changes **Found by the standards review, 2026-10-20** **Moved from Phase 13: before any Phase 11 engine change** | [#681](https://github.com/breferrari/vigia/issues/681) |
| ✅ | Decide whether gix status gets a seam **Ruled 2026-10-20, reader: build the seam, pure moves plus a contract per call and no trait** **Moved from Phase 13** | [#74](https://github.com/breferrari/vigia/issues/74) |

## Phase 11 — off the paint

| | Task | Issue |
|---|---|---|
| ✅ | Measure first paint at ten thousand changed files, renames on and off | [#48](https://github.com/breferrari/vigia/issues/48) |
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
| ✅ | Budget the re-diff of drawn files inside the settle margin | [#73](https://github.com/breferrari/vigia/issues/73) |
| ✅ | Keep an edit above a long fence off the paint | [#729](https://github.com/breferrari/vigia/issues/729) |
| ✅ | Rename candidate matrix per walk | [#736](https://github.com/breferrari/vigia/issues/736) |
| ✅ | Paint before counting every changed file **Found by [#48](https://github.com/breferrari/vigia/issues/48)** | [#1059](https://github.com/breferrari/vigia/issues/1059) |
| ✅ | Bound the paint while ten thousand rewritten files are read again **Found by [#1059](https://github.com/breferrari/vigia/issues/1059)** | [#1114](https://github.com/breferrari/vigia/issues/1114) |
| ✅ | Hash rename candidates once, not on every walk **Found by [#48](https://github.com/breferrari/vigia/issues/48)** | [#1063](https://github.com/breferrari/vigia/issues/1063) |
| ✅ | Ask the LFS attribute before reading the blob **Found by [#48](https://github.com/breferrari/vigia/issues/48)** | [#1060](https://github.com/breferrari/vigia/issues/1060) |
| ✅ | Find why the rename refactor budget takes minutes on Windows | [#755](https://github.com/breferrari/vigia/issues/755) |
| ✅ | List the next pair batch without a walk per answer | [#800](https://github.com/breferrari/vigia/issues/800) |
| ✅ | Hand on only new pairs when a walk finds the worker busy | [#805](https://github.com/breferrari/vigia/issues/805) |
| ✅ | Time a frame with a deletion standing against the frame budget | [#839](https://github.com/breferrari/vigia/issues/839) |
| ✅ | Find why rename tracking doubles a walk with nothing deleted. **Not planned** | [#937](https://github.com/breferrari/vigia/issues/937) |
| ✅ | Colour a jump into a large file off the paint | [#1096](https://github.com/breferrari/vigia/issues/1096) |

## Phase 12 — correct at the edges

| | Task | Issue |
|---|---|---|
| ✅ | Choose the default view: unstaged only, or staged beside it **Ruled 2026-10-20, reader: unstaged only** | [#50](https://github.com/breferrari/vigia/issues/50) |
| ✅ | Choose how the header draws a worktree name with invisible characters **Ruled 2026-10-20, reader: the name draws as a content row does; built** | [#89](https://github.com/breferrari/vigia/issues/89) |
| ✅ | Rule on a CP437 fallback for the caret, pulse and elision marks **Ruled 2026-10-20, reader: substitutes accepted, no second ladder** | [#237](https://github.com/breferrari/vigia/issues/237) |
| ✅ | Catch a write that restores the modification time | [#16](https://github.com/breferrari/vigia/issues/16) |
| ✅ | Key the frame cache on raw path bytes, not a lossy string | [#17](https://github.com/breferrari/vigia/issues/17) |
| ✅ | Wake the staged count until every staged side is weighed **Found by review on #675** | [#686](https://github.com/breferrari/vigia/issues/686) |
| ✅ | Weigh pending rename sides without a fresh status walk **Found by review on #675** | [#687](https://github.com/breferrari/vigia/issues/687) |
| ✅ | Text renames by git's rule | [#734](https://github.com/breferrari/vigia/issues/734) |
| ✅ | Move the caret with the wheel in every menu | [#981](https://github.com/breferrari/vigia/issues/981) |
| ✅ | List a worktree made while its folder was watched again | [#953](https://github.com/breferrari/vigia/issues/953) |
| ✅ | Count a commit whose file event was lost | [#998](https://github.com/breferrari/vigia/issues/998) |
| ✅ | Show and fix the Claude Code setup in the config menu | [#984](https://github.com/breferrari/vigia/issues/984) |
| ✅ | Register an open session at its next prompt | [#986](https://github.com/breferrari/vigia/issues/986) |
| ✅ | Set the picture protocol and the update check in the config file, and regroup the config menu **Moved out of 1.2.1 by the reader, 2026-10-21; draft #773 parked** | [#768](https://github.com/breferrari/vigia/issues/768) |
| ✅ | Pair moved files by git's rule wherever gix would have guessed | [#750](https://github.com/breferrari/vigia/pull/750) |
| ✅ | Place a session in the worktree it is working in | [#976](https://github.com/breferrari/vigia/issues/976) |
| ✅ | Open the history menu with all the commits that fit. **Found while building #974** | [#996](https://github.com/breferrari/vigia/issues/996) |
| ✅ | Read the history menu off the frame thread | [#974](https://github.com/breferrari/vigia/issues/974) |
| ✅ | Find the branch point for `b` off the frame thread. **Found while building #974** | [#989](https://github.com/breferrari/vigia/issues/989) |
| ✅ | Resolve a note posted in a worktree the server never served. **Found while building #976. Fixed by #1019** | [#988](https://github.com/breferrari/vigia/issues/988) |
| ✅ | Stop `Esc` from quitting and ask before `q` quits. **Asked by the reader, 2026-12-15** | [#1031](https://github.com/breferrari/vigia/issues/1031) |
| ✅ | Include the chosen commit in everything since it. **Asked by the reader, 2026-12-15** | [#1032](https://github.com/breferrari/vigia/issues/1032) |
| ✅ | Find why a swept server stays unrecorded on Windows. **Found in CI on `main` after #1053** | [#1055](https://github.com/breferrari/vigia/issues/1055) |
| ✅ | Move SVG drawing to resvg 0.51. **The reader accepted the drawing changes from the changelog summary, 2026-12-23** | [#977](https://github.com/breferrari/vigia/issues/977) |
| ✅ | Refuse an SVG nested too deep to draw. **Found while starting #1091** | [#1131](https://github.com/breferrari/vigia/issues/1131) |
| ✅ | Refuse SVGs whose patterns multiply. **Found in the review of #977** | [#1091](https://github.com/breferrari/vigia/issues/1091) |
| ✅ | Price an SVG's plain shapes. **Found in the review of #977** | [#1092](https://github.com/breferrari/vigia/issues/1092) |
| ✅ | Find why a remade worktree keeps no marks. **Found in CI on #1058** | [#1068](https://github.com/breferrari/vigia/issues/1068) |
| ✅ | Go to the end of a file in the paint that reads it. **Found in CI on #1080** | [#1082](https://github.com/breferrari/vigia/issues/1082) |
| ✅ | Follow a removed folder on a busy Windows machine. **Found in CI on #1066** | [#1074](https://github.com/breferrari/vigia/issues/1074) |
| ✅ | Arm the notes watch again when its folder is removed. **Found while fixing #1074** | [#1078](https://github.com/breferrari/vigia/issues/1078) |
| ✅ | Show an agent in the worktree it works in by path. **Reported by the reader** | [#1084](https://github.com/breferrari/vigia/issues/1084) |
| ✅ | Keep an agent ended after it hands back its report. **Reported by the reader** | [#1101](https://github.com/breferrari/vigia/issues/1101) |
| ✅ | Name an agent by its task everywhere the pane names it. **Asked by the reader, 2026-12-23** | [#1102](https://github.com/breferrari/vigia/issues/1102) |
| ✅ | Keep the notes list in the header with no notes. **Asked by the reader, 2026-12-23** | [#1103](https://github.com/breferrari/vigia/issues/1103) |
| ✅ | Keep bytes after an Esc from acting as keys. **Found while fixing #1103** | [#1145](https://github.com/breferrari/vigia/issues/1145) |
| ✅ | Scroll wrapped lines one row at a time and keep the thumb's length. **Asked by the reader, 2026-12-23** | [#1083](https://github.com/breferrari/vigia/issues/1083) |
| ✅ | Pair a moved LFS file as git does | [#741](https://github.com/breferrari/vigia/issues/741) |
| ✅ | Keep enough rename scores for a few hundred moved files | [#744](https://github.com/breferrari/vigia/issues/744) |
| ✅ | Keep a paste from running as commands | [#793](https://github.com/breferrari/vigia/issues/793) |
| ✅ | Decide binary for each side of a rename at its own path | [#795](https://github.com/breferrari/vigia/issues/795) |
| ✅ | Resolve the `koi8` and `ks_c_5601-1987` encoding names | [#815](https://github.com/breferrari/vigia/issues/815) |
| ✅ | Watch the config folder when it is made outside the pane | [#834](https://github.com/breferrari/vigia/issues/834) |
| ✅ | Check the bytes under a diff driver that does not set binary | [#837](https://github.com/breferrari/vigia/issues/837) |
| ✅ | Watch a linked config folder made after launch | [#842](https://github.com/breferrari/vigia/issues/842) |
| ✅ | Keep the pane up when an untracked name is not valid UTF-16 | [#861](https://github.com/breferrari/vigia/issues/861) |
| ✅ | Say when an untracked folder cannot be read | [#866](https://github.com/breferrari/vigia/issues/866) |
| ✅ | Keep an alert that arrives while the footer is leaving | [#869](https://github.com/breferrari/vigia/issues/869) |
| ✅ | Keep the pane up when a folder holding a tracked file cannot be entered | [#874](https://github.com/breferrari/vigia/issues/874) |
| ✅ | Keep following changes on Linux when one folder cannot be read | [#878](https://github.com/breferrari/vigia/issues/878) |
| ✅ | Keep the pane up when a file names an encoding nothing resolves | [#880](https://github.com/breferrari/vigia/issues/880) |
| ✅ | Decide unresolved encodings in a status comparer | [#881](https://github.com/breferrari/vigia/issues/881) |
| ✅ | Send a note only to the session working in this worktree | [#889](https://github.com/breferrari/vigia/issues/889) |
| ✅ | Show a repository's linked worktrees and switch between them | [#890](https://github.com/breferrari/vigia/issues/890) |
| ✅ | Prune registrations of sessions that ended without `SessionEnd` | [#891](https://github.com/breferrari/vigia/issues/891) |
| ✅ | List an unreadable tracked file as changed | [#902](https://github.com/breferrari/vigia/issues/902) |
| ✅ | Watch a folder again once it can be read | [#908](https://github.com/breferrari/vigia/issues/908) |
| ✅ | Choose the glyph style in the config menu | [#909](https://github.com/breferrari/vigia/issues/909) |
| ✅ | Start when the config file has a key this version does not know | [#911](https://github.com/breferrari/vigia/issues/911) |
| ✅ | Add a menu action that removes unused config lines | [#915](https://github.com/breferrari/vigia/issues/915) |
| ✅ | Draw an empty sparkline bucket as `▁` on the block rung | [#921](https://github.com/breferrari/vigia/issues/921) |
| ✅ | Keep merged-in commits when the positions list loads its next page | [#932](https://github.com/breferrari/vigia/issues/932) |
| ✅ | Hold a `W` pressed before the worktrees are listed | [#960](https://github.com/breferrari/vigia/issues/960) |
| ✅ | Check that a reported agent reads its last note | [#1108](https://github.com/breferrari/vigia/issues/1108) |
| ✅ | Round layer sizes up in the SVG price | [#1110](https://github.com/breferrari/vigia/issues/1110) |
| ✅ | Go home when an opened worktree's folder is deleted, and find why `home_unreachable` failed once. **Found in CI on `main` at 4670ff66** | [#1115](https://github.com/breferrari/vigia/issues/1115) |
| ✅ | Go home from a removed worktree whose watch never armed. **Found while fixing #1115** | [#1117](https://github.com/breferrari/vigia/issues/1117) |
| ✅ | Watch a worktree again when its folder is remade. **Found while fixing #1115** | [#1121](https://github.com/breferrari/vigia/issues/1121) |
| ✅ | Make `failed_reads_bounded` hold on a slow runner. **Found in CI on #1118** | [#1122](https://github.com/breferrari/vigia/issues/1122) |
| ✅ | Keep a click when the layout moves under it. **Found in CI on #1130** | [#1139](https://github.com/breferrari/vigia/issues/1139) |
| ✅ | Make `caught_panic_keeps_screen` hold on a slow runner. **Found in CI on #1116** | [#1124](https://github.com/breferrari/vigia/issues/1124) |
| ✅ | Make `held_note_wakes_no_agent` hold on a slow runner. **Found in CI on `main` at 1db66b62** | [#1135](https://github.com/breferrari/vigia/issues/1135) |
| ✅ | Order the second ref read in its test. **Found in CI on #1137** | [#1140](https://github.com/breferrari/vigia/issues/1140) |
| ✅ | Hold the count worker until the test has drawn. **Found on a loaded Mac** | [#1143](https://github.com/breferrari/vigia/issues/1143) |
| ✅ | Ignore an earlier run's answer at an agent's stop. **Found by review on #1137** | [#1144](https://github.com/breferrari/vigia/issues/1144) |
| ✅ | Price SVG strokes at tiny scales. **Found in the review of #1141** | [#1148](https://github.com/breferrari/vigia/issues/1148) |

## Phase 13 — testable by construction

| | Task | Issue |
|---|---|---|
| ✅ | Rename listing test bounds | [#727](https://github.com/breferrari/vigia/issues/727) |
| ✅ | Time the rename walk gate on thread CPU | [#730](https://github.com/breferrari/vigia/issues/730) |
| ✅ | Loosen the oracle's per-case ceiling | [#798](https://github.com/breferrari/vigia/issues/798) |
| ✅ | Save the count's walk state in one struct | [#828](https://github.com/breferrari/vigia/issues/828) |
| ✅ | Test that each frame clears the walk's sides | [#844](https://github.com/breferrari/vigia/issues/844) |
| ✅ | Keep the index's mtime on the oracle's copy | [#852](https://github.com/breferrari/vigia/issues/852) |
| ✅ | Decide whether the gix boundary check sees method calls. **Not planned** | [#939](https://github.com/breferrari/vigia/issues/939) |
| ✅ | Wait for chunk 2 in the `cancel_open` test | [#940](https://github.com/breferrari/vigia/issues/940) |

## Phase 14 — the instruments

| | Task | Issue |
|---|---|---|
| ✅ | Class every prose path as docs and merge docs-only rebases without fresh CI. **Asked by the reader; taken before #659** | [#667](https://github.com/breferrari/vigia/issues/667) |
| ✅ | Read the take-order from ROADMAP.md, not milestone titles | [#108](https://github.com/breferrari/vigia/issues/108) |
| ✅ | Fail the build when the README calls a released version unreleased. **Not planned.** **Found by review on #670** **Taken with the README rework (vigia), 2026-10-20** | [#671](https://github.com/breferrari/vigia/issues/671) |
| ✅ | Fail the flake-rate workflow when its filter matches no test. **Found on #673** | [#674](https://github.com/breferrari/vigia/issues/674) |
| ✅ | Decide whether vigia-core's public API is stable **Ruled C by the reader, 2026-10-20** | [#684](https://github.com/breferrari/vigia/issues/684) |
| ✅ | Stop a release before it builds when a vendored fork is not on crates.io | [#757](https://github.com/breferrari/vigia/issues/757) |
| ✅ | Require the latest stable Rust, 1.100 | [#789](https://github.com/breferrari/vigia/issues/789) |
| ✅ | Refuse a release note that starts with a list marker. **Found in the 1.4.0 notes** | [#975](https://github.com/breferrari/vigia/issues/975) |
| ✅ | Read the test registry without curl. **Found on #1049** | [#1051](https://github.com/breferrari/vigia/issues/1051) |
| ✅ | Write fewer files in `focus_during_count`. **Found on #1040** | [#1090](https://github.com/breferrari/vigia/issues/1090) |
| ✅ | Allow fewer scored pairs in `pair_sides_read_once`. **Found on #1040** | [#1093](https://github.com/breferrari/vigia/issues/1093) |
| ✅ | Wait for the idle thread in `idle_sides_dropped`. **Found on #1093** | [#1106](https://github.com/breferrari/vigia/issues/1106) |
| ✅ | Clear the tech pack's validation warnings | [#778](https://github.com/breferrari/vigia/issues/778) |
| ✅ | Pass the required check on main again | [#787](https://github.com/breferrari/vigia/issues/787) |
| ✅ | Build `listing_ends`'s fixture without `git add` | [#801](https://github.com/breferrari/vigia/issues/801) |
| ✅ | Delete `banner.jpg` after the next release | [#817](https://github.com/breferrari/vigia/issues/817) |
| ✅ | Cut the past-cache rename tests' time on Windows | [#830](https://github.com/breferrari/vigia/issues/830) |
| ✅ | Decide whether `FrameStats` is inside the semver promise | [#872](https://github.com/breferrari/vigia/issues/872) |
| ✅ | Pin the release-tag guard in `package.rs` | [#885](https://github.com/breferrari/vigia/issues/885) |
| ✅ | Put the release summary in the docs lane | [#886](https://github.com/breferrari/vigia/issues/886) |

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

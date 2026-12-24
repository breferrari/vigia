---
id: decision-4
title: 'I7 — the residual table that made #51 decline more than it had to'
date: '2026-12-24T20:32:40Z'
status: accepted
---
Corrected 2026-08-21 with [#129](https://github.com/breferrari/vigia/issues/129).

**What #51 recorded.** Two rejections. The first was a per-grammar warmth predicate that the frame path could act on, *"because compilation is per pattern: warming on one Rust file leaves a sibling paying 41.41ms, Markdown 95.04ms, HTML 201.20ms"*. The second was per-hunk deferral, *"the only exact fix"*. It was rejected because it would add a colour lag to every scroll into new territory, thousands of times a session, to remove a cost paid once per grammar.

**The second reason still holds, and #129 did not reopen it.** #129 defers once per **grammar** per session, not once per hunk. A scroll into new territory under a grammar already met parses inline, as it does today.

**The first reason rested on a number measured at the wrong scale.** Those residuals are **whole-file** parses. Each carries a large parse beside the compile it was meant to isolate, and a frame parses one screenful. Re-measured at frame scale, with twenty-four lines, a release build and a fresh `SyntaxSet` per case:

| | cold | after the warmer read one real 64KB sibling | floor |
|---|---|---|---|
| `.rs` | 123.98ms | **2.40ms** | 2.40ms |
| `.md` | 694.75ms | 89.77ms | 90.65ms |
| `.toml` | 15.26ms | 0.43ms | 0.40ms |

The middle column **is** the floor. One real sibling pays the compile in full. The old table reported the cost of parsing another whole file.

**One half of #51's finding survives, and it decides the implementation.** A *small* sibling is not enough. Over a 2.5KB hand-written sample the residual is real: `.js` 80.49ms above floor, `.html` 40.10ms, `.cpp` 37.55ms. So the warmer reads `WARM_BYTES` of a real file. A fixture would not be enough.

**The claim the frame path acts on is not the one #51 rejected.** *This grammar is warm* is unavailable at any price, and nothing asserts it. *Nothing has ever parsed under this grammar* is exact. `syntect` holds every pattern in its own `OnceCell` and offers no way to fill one except a parse. So the two places in `vigia-core` that build a `ParseState` are the whole population. This was checked against the source: `SyntaxReference::contexts` is private, `ContextId`'s fields are `pub(crate)`, and `Regex::try_compile` compiles a throwaway instead of filling the set's own cell. There is no eager path.

**The cliff is flat in content size.** That separates a compile from a parse, and nothing recorded it before. A 594-byte Markdown screenful costs **631.46ms cold and 0.97ms warm**, a 650x penalty on half a kilobyte.

**The warm stops at three grammars.** The measurement over this repository warmed one grammar at a time and read RSS after each. The baseline was **6.73 MiB**, and ten grammars later it was **64.73 MiB**. Rust added 12.43 MiB and Markdown 19 to 35 MiB. I3's budget is drift, not a plateau, so this is a bad trade, not a breach. The languages a repository *leads* with are different. The agent is near-certain to write the language the repository is mostly made of, so those megabytes are spent within seconds either way, and the sweep only spends them earlier. The tail is the speculative part, and the cap removes it.

**"Leads with" counts a grammar, and the index cannot see grammars.** A tally of `.git/index` can only key on the extension, because §6 keeps `syntect` out of `worktree.rs`. That proxy is sound for one path and unsound for the *selection*. A repository whose YAML is split evenly across `.yml` and `.yaml` counts each spelling separately, at the one moment the counts decide which three grammars compile. So it loses to a smaller language with one extension. The first implementation ranked and truncated in `worktree.rs`. The altitude review found that, with no failing test behind it. The tally now comes back complete and unranked, and the merge happens in `highlight.rs`, where a `Scope` is available. `a_language_spelled_two_ways_is_counted_once` is the gate, watched failing against the per-extension ranking.

**A second finding turned up beside this one, and it is a different problem.** A 16.8KB Markdown screenful costs **117.00ms with every pattern already compiled**. That is the opposite shape to the cliff above: it appeared to track bytes on screen, not stay flat, and it survived every warm. It is a long-line parse cost. It belongs to I2b and I4, not I7, and it is [#261](https://github.com/breferrari/vigia/issues/261). **Closed 2026-08-22, and the shape recorded here is falsified.** Cost does *not* track bytes on screen. 24 empty lines inside a fence cost 25.3ms for 28 bytes of content. The same 10,288 bytes reflowed from 24 long lines to 138 short ones cost 5.47ms against 5.85ms. What tracked was the number of **block starts**. Markdown's block-start lookahead ran an exponential table-row test on lines that can never be table rows. The I9 entries below answer this finding, and they supersede the mechanism guessed at here.

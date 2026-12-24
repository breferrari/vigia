---
id: decision-15
title: 'I9 — #261''s stated cause was wrong in every part, and what it cost to find out'
date: '2026-12-24T20:33:06Z'
status: accepted
---
Recorded 2026-08-22, closing [#261](https://github.com/breferrari/vigia/issues/261). It is here and not only in the issue because each wrong explanation is plausible and was believed for a while. The next reader who meets a slow Markdown frame will reach for them in roughly this order.

**What was claimed.** A screenful of this repository's prose cost 117ms fully warm. The issue was filed undiagnosed on purpose, with a guess attached. The guess: the prose here is one line per paragraph, Markdown parses at roughly 7ms/KB against Rust's 2ms/KB, so a 24-line screenful of `SPEC.md` is 16.8KB of real work. The suggested remedy was a bound on what a frame parses.

**What was true.** Bytes do not predict the cost at all. Twenty-four *empty* lines inside a fence cost 25.3ms for 28 bytes of content. The same 10,288 bytes of `SPEC.md`, reflowed from 24 long lines to 138 short ones, cost 5.47ms against 5.85ms, so bounding display lines would not have helped either. Per-byte cost across this repository's own Markdown varies 100x from line to line, so "7ms/KB" is not a rate. The real mechanism is Markdown's block-start lookahead. Its last alternative tests for a table row, and both branches of that test require a literal `|`, so a line without one can never match. The engine only learned that by first exploring the embedded inline-content alternation, at roughly 4x per code span, until `fancy-regex`'s backtrack limit cut it off.

**The title was right about one thing, for the wrong reason.** One-line-paragraph prose really is the shape that hurts, but line length is not why. Markdown runs the block-start lookahead only on a block's **first** line. A continuous paragraph pays once, and a screenful of one-line paragraphs pays on every row. This was measured while building the gate, and it is why the gate's fixture separates its lines with blank lines. Eleven rows of one continuous paragraph measured **cheaper in the frame (15.30ms) than a single row of the same content parsed alone (16.88ms)**, which shows that ten of them never reached the pattern. A fixture written the obvious way would have passed against the very defect it was built for, and it did pass, twice.

**Four proposed mechanisms, all refuted.** Re-running them is pure cost.

| proposed | refuted by |
|---|---|
| Bound the parse per frame, leave the tail for the next | Never converges under editing: at roughly 8ms a fenced line it takes about 24 self-driven frames to colour one screenful, repainting continuously. `Shell::draw`'s docblock records the `while` that spun at 100% CPU |
| Rewrite the code-span sub-pattern, which appears about twelve times in the alternation | Ablated: 13.00ms against 12.83ms. Not the blowup |
| Use Sublime's `branch_point` / `branch` / `fail` to cut the search | `syntect` implements none of it and ignores the keys silently |
| Switch to `syntect`'s default syntax set, which looks 8x faster | It does not highlight embedded code at all: 0 shell scopes inside a ```` ```sh ```` fence against 26 for ours |

**One instrument trap matters more than the fix.** The first three hours went into a scratch crate that did not match this workspace's `[profile.release]`. Identical code, identical dump and identical content measured **13x apart** from the real thing. §7 already says an absolute gate on a shared machine is a weak instrument. This is the same lesson one level down: here the *build*, not the machine, made the number meaningless.

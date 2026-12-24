---
id: decision-24
title: B19 — the neighbour that already solved this, and the scrollbar's total
date: '2026-12-24T20:33:27Z'
status: accepted
---
`SPEC.md` §11.2 B19 is the ruling and §11.1 is the behaviour. This entry is the trail.

**The field was read, not remembered, on 2026-08-22.** Five tools were checked against their own source or their own `--help` on this machine, and one of them changed the proposal.

- **`delta`** wraps, and `--wrap-max-lines` defaults to **2**. A session here read that as a cap to adopt, and the reader removed it the next day: *"How often a line should be wrapped if it does not fit. Zero means to never wrap. Any content which does not fit after wrapping will be truncated."* That answers §11.1's objection directly, and it is where the cap came from. `--wrap-left-symbol` is `↵`, `--wrap-right-symbol` `↴` and `--wrap-right-prefix-symbol` `…`. So delta marks the wrap at the end of the line it leaves, not at the start of the one it enters.
- **`ov`** binds `[w]`, `[W]` to a character-based wrap toggle and `[Alt+w]` to word wrap. That confirmed the key.
- **`bat`** reserves the gutter and leaves it **blank** on continuation rows, so the missing line number is itself the signal. It spells the opposite state `-S` / `--chop-long-lines`.
- **`less`** wraps unless `-S`, and toggles the state at runtime.
- **Neovim** keeps both axes and gives each its own motion, `gj` against `j`. It indents continuations with `'breakindent'`: *"Every wrapped line will continue visually indented… thus preserving horizontal blocks of text."*
- **Every one of them wraps by default, and this one does not.** That settled the default: `bat --wrap` is `auto`, `less` wraps unless told otherwise, `ov` wraps, and `lazygit` ships `wrapLinesInStagingView: true`. Those tools get the whole terminal. This one gets half of it, beside an agent.

**The neighbour that had to build wrapping says why it is cheaper here.** [dandavison/delta#657](https://github.com/dandavison/delta/issues/657) is the request that produced delta's wrapping. Its problem statement is that the pager is the wrong layer: *"delta uses one of many various pagers, usually some form of less, which supports line-wrapping, but this breaks lots of things (like delta's line numbers)"*. This tool owns its painter and its gutter, so the hard part delta built around does not exist here. The same thread calls the horizontal-scroll alternative *"tedious"* and says it *"disrupts the viewing experience"*. That is second-hand evidence for wrapping over the pan that §11.1 named as the rejected alternative.

**The bar counted rows of the diff until 2026-12-23, because the number column then changed with the screen.** A wrapped total was called circular: the number column was sized from the numbers on screen, so the text width depended on the rows drawn, and those on the total. Sized from the largest number in the diff, the column depends on nothing the reader scrolls, and the circle is gone. Its cost was measured: at 10,000 changed files a wrapped frame takes 3.4 ms at the median against 1.7 ms before, of the 16 ms I9 allows ([#1083](https://github.com/breferrari/vigia/issues/1083)).

**A step of one line also moved more than one row.** Traced over generated diffs at 40 to 120 columns, a quarter to a third of the steps moved the text by more than one row, up to 21, and the thumb changed length 8 to 102 times a walk.

---
id: decision-7
title: 'I4 — narrowed 2026-08-01: counting a height is not summing content'
date: '2026-12-24T20:32:47Z'
status: accepted
---
> [!NOTE]
> **I4 was narrowed on 2026-08-01, and the measurement is why**
>
> It read *"first paint is independent of total diff size"*, full stop. [#49](https://github.com/breferrari/vigia/issues/49) had already refused a repository-wide `+`/`-` total on that basis. That refusal stands for a **sum over content**. It was then applied a second time, to the diff's **height**, and that was wrong. The two are different quantities, and the difference is measurable.
>
> A height is hunk boundaries and line counts. A [`FileDiff`] is those *plus* an owned `String` for every drawn line. So totalling a worktree through one allocates once per changed line and once per line of context. On the reference machine, in release, over a hundred files of five hundred rewritten lines: totalling through full diffs takes **442.71ms**, and counting the same answer takes **8.76ms**. `git diff --numstat` over the same shape takes 46ms. So the counting path is cheaper than our own mistake, and it is in the range of the tool everyone compares against.
>
> The narrowing had a cost. **The note below supersedes this paragraph as of 2026-08-04.** A tick then read every changed file's bytes, where before it read only the window's. The read happened **once per tick and not once per frame**. The count *was* cached until the next `Frame::advance` and dropped there, so scrolling paid nothing and a redraw still read zero. The note below is where that dropping became the defect. Diffs, highlighting and every allocation still follow the window. That half of I4 did the real work.
>
> Why it was worth it: a scrollbar that cannot say where the end is says nothing. The version that avoided this walk approximated the whole from the current file's height. It vanished on a short file, ballooned on a long one, and never reached the bottom. It was reported from use, and no gate caught it, for the fourth time. `what_a_row_exact_scrollbar_would_cost` is the diagnostic that holds the numbers above, so the next person re-runs them instead of re-arguing this.

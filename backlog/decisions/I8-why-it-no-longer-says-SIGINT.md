---
id: decision-11
title: I8 — why it no longer says SIGINT
date: '2026-12-24T20:32:57Z'
status: accepted
---
> [!NOTE]
> **Why I8 no longer says `SIGINT`**
>
> I8 read "restored exactly on exit — including `SIGINT` and panic". The `SIGINT` half assumed something the shell proved false. **Raw mode removes the signal.** `enable_raw_mode` clears `ISIG` on Unix and `ENABLE_PROCESSED_INPUT` on Windows, so Ctrl-C is never translated. It arrives as an ordinary key event, and the key map handles it. That is why `Session` never needed a handler, and why no test of the clause as worded could ever be written.
>
> That leaves one real gap: a signal nobody at this keyboard sent, such as `kill -INT` or `-TERM` from another pane. It runs neither `Drop` nor the panic hook. `std` has no signal API, so closing the gap is a **dependency decision**, not an implementation detail. The single-platform fix (`signal-hook` on Unix, with `SetConsoleCtrlHandler` needed separately on Windows) gives a guarantee whose meaning differs by tier-1 platform. [#16](https://github.com/breferrari/vigia/issues/16) already rejected that trade as worse than one guarantee stated the same everywhere. The gap is tracked as [#24](https://github.com/breferrari/vigia/issues/24), and the invariant now states its own limit.

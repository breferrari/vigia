---
id: decision-3
title: I1 — a warm that finishes is a fourth sender, and the row does not reach it
date: '2026-12-24T20:32:38Z'
status: accepted
---
Ruled 2026-08-21 with [#129](https://github.com/breferrari/vigia/issues/129). The frame path stopped parsing under grammars not yet compiled, so a hunk can be on screen in plain text with its colour still owed. Something has to tell a loop blocked on `recv` that the colour arrived.

**I1, quoted before it is cited.** The row: *"Redraw is **event-driven**, never a timer that runs unbidden. No filesystem event and no git index change means no work."* Budget: *"**0 wakeups** while idle."* Measure: *"CPU sampled over a 60s idle window; assert no render calls"*, plus `nothing_held_means_no_timer_at_all` on the untimed wait.

**It does not reach a warm.** A warm exists only because a file was written, or because a diff was already on screen when the process opened. On a tree nobody touches, nothing is spawned and nothing is sent, so *no filesystem event means no work* holds literally. A warm is bounded by the number of distinct grammars a session meets, not by time, so it cannot repeat. A warm also leaves the wait untimed, so the structural half of the measure is untouched: `Shell::patience` still returns `None` with nothing held. A warm that arrives is a `recv` that returns, not a `recv_timeout` that expires.

**The licence sentence about clocks was deliberately not stretched to cover it.** That sentence is about a clock a gesture holds open, and this is not a clock at all. Stretching it would repeat the mistake of [#166](https://github.com/breferrari/vigia/issues/166) and §11.2 B10 from the other direction: citing I1 at a case its budget would never have measured.

**Structurally, the third sender becomes a fourth.** `crates/vigia/src/lib.rs` already describes the signal handler as *"a **third wake source on the same channel** rather than a new mechanism"*. This is the same move. `Highlighter::warm_ahead` takes a callback. The shell hands it one that sends `Wake::Warmed`, and the arm for it does **nothing**, because the paint after the batch is the whole response.

**The bound is `Shell::request_warm`: one warm in flight.** A demand raised while a warm is running is not queued. The running warm ends with a wake, that wake paints, that paint raises the demand again if it still holds, and the next warm starts. The loop terminates because the warmer marks every grammar it *had a run at*, including one whose file vanished before it opened it. Without that, a hunk drawn from a diff whose file is gone would be demanded on every frame forever: a livelock with a wake attached. `a_path_that_vanished_does_not_leave_the_frame_asking` covers that case, and it was watched failing.

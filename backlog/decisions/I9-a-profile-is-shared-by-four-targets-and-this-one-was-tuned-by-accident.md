---
id: decision-16
title: I9 — a profile is shared by four targets, and this one was tuned by accident
date: '2026-12-24T20:33:08Z'
status: accepted
---
Same pass. `codegen-units = 1` had been in `[profile.release]` since the budgets were first written, on the usual reasoning that fewer codegen units optimise harder.

**On Windows it made `fancy-regex` compilation roughly 6x slower.** `syntect` compiles patterns lazily on first use, so the cost landed on frames a reader was waiting for: a 24-line `sh` fenced block cost 286.91ms of parse at 1 and 22.39ms at 2. It is a cliff at 1, not a gradient, and `lto` makes no difference either way.

**On Linux it does nothing at all.** Re-measured 2026-08-22, interleaved over three rounds against three separately built binaries, `codegen-units` 1, 2 and 16 sit within 3% on every fixture. The cold parse, where a compile would show, is 11.999ms at 1 against 12.113ms at 2, within 1%. The setting did apply: the binary went from 3,493,720 to 3,604,896 to 4,077,632 bytes. Nobody has ever measured macOS.

Two lessons. The second is the general one:

- **A number measured on one target is a claim about that target.** The original write-up was going to record this as a property of the profile, and that would have been wrong on two of the three tier-1 targets. `SPEC.md` §9 ships four. A `[profile.release]` key is shared by all of them, and a measurement is not.
- **A gate calibrated against a platform-specific artefact makes that artefact a requirement.** `warm.rs` asserted a 10x cold-to-warm ratio, sized against a Windows cold parse that was mostly the codegen penalty. The first time the suite ran on Linux it failed, at 5.70x, and it failed identically at `codegen-units` 1 and 2. So 10x had never been this platform's number: nothing had ever run it here. Lowering the constant would have kept the shape and only moved the edge. The gate now asserts what `warm` actually claims, in absolute terms no codegen setting can invalidate again: the warmed parse fits inside a frame, and warming removed a frame's worth of work from the frame behind it.

---
id: decision-29
title: The written layer — a ledger and a prose file cannot obey one ceiling
date: '2026-12-24T20:33:41Z'
status: accepted
---
Ruled 2026-09-04, reader ([#374](https://github.com/breferrari/vigia/issues/374)); implemented 2026-09-10. `WRITTEN_LAYER_BUDGET` gave six documents a byte ceiling each, and each ceiling equalled its file's size on the commit that set it. In practice, the written layer could never grow. That is right for prose and wrong for a ledger.

`WRITTEN_LAYER_BUDGET` and `LEDGERS` in `crates/vigia/tests/package.rs` carry the standing rule and its reason. This entry holds the evidence the rule was kept and dropped on.

**What the ceiling bought over 2026-09-03/04, which is why prose keeps it.** A dependency paragraph was compressed. Two sentences that a change made false were deleted. A clause was restored once bytes were free again. Two ceilings were *lowered* when prose came out. Its value is not the CI failure. Its value is that a pass has to stop and ask whether a paragraph earns its place.

**`REVOCATIONS.md` is the worse of the two ledgers to cap, for a governance reason, not a size reason.** It records a session being overruled, so its growth is evidence that the process works. The ceilings that limited it were set by sessions: 1701, then 3217, then 3192. The reader set none of them.

**`WRITTEN_LAYER_TOTAL` is deleted, on one measurement.** Its job was to let a ceiling rise only while another fell by at least as much, so that a ruling moving between files could be told apart from a ceiling edited to fit. Across six merges it moved by exactly the per-file delta every time: #400 at −9 and −9, #395 at +906 and +906, #399 at +600 and +600, #398 at +157 and +157. A sum check cannot fail when the sum is edited to match. On [#402](https://github.com/breferrari/vigia/pull/402), a reviewer reading the diff line caught the lockstep edit, not the arithmetic. The total could never have worked while a ledger row forced the raise anyway. By the end its docblock held nine paragraphs, one per raise, and had reached the length at which `register.rs` caps a docblock.

**The objection.** Without the total, a prose ceiling can be raised whenever it is convenient. That was already true. Visibility is the enforcement either way, because a raise stays a visible, reviewed line in a diff. The fact that most undercuts this ruling: `SPEC.md` grew 1,538 bytes over the same two days the ratchet was working. Every one of those bytes was argued for and paid for. The alternative is unbounded, so the ceiling stays, but it is softer than it looks, and that number shows it.

`crates/vigia/tests/package.rs::no_ledger_carries_a_byte_ceiling` stops a ledger from being quietly returned to the budget. It names the two ledgers and fails with the reason, not with a number.

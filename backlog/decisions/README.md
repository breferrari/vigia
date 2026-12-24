# Rulings ledger

**What this folder is.** `SPEC.md` is the contract: what must hold now, read before code every session. This folder is the ledger, one file for each entry. It records how each ruling was reached: the measurements, the corrections that replaced earlier corrections, and the alternatives rejected with their numbers. It was split out 2026-08-05, because the contract was drowning in its own history. The I4 entry alone had grown to three generations of correction, and every session read the whole history to use one table. The move superseded nothing here. At the split, every word was moved verbatim from `SPEC.md` §3 as it stood. Each entry's title is stable, because §10 and the test suite cite these histories by name.

The rule for what lives where: **an active constraint belongs in `SPEC.md`; the evidence trail that earned it belongs here.** A new ruling lands in the spec first. Its measurement history moves here when the next reader no longer needs it to apply the rule, and not before. A correction callout over a body that still says the old thing is not a correction.

The entries were one file, `RULINGS.md`, until 2026-12-24. Each was moved word for word, with its heading as the title.

The entries keep the order they had in that file as `decision-2` to `decision-34`, so "the entry above" in one of them means the entry with the id before it, and "this file" means the whole ledger. Each entry's `date` is the date it states (ruled, recorded, read or measured). Where it states none, it is the day the entry was first committed. `decision-1` and any later record of how the project is run sit in this folder too.

# vigia — Specification

Status: **v0, 2026-07-30.** Source of truth. Code is written against this document. See `AGENTS.md` § Method for the drift rule.

## Where each section is

The contract was one file, `SPEC.md`, until 2026-12-24. Where a section says "this document" or "this file", it means the whole spec. Each section was moved whole and kept its number, so `§11.1` names the same text it always did.

| § | Section | File |
|---|---|---|
| 0 to 4 | How to read, problem, product class, invariants, scope | [`.specify/memory/constitution.md`](../.specify/memory/constitution.md) |
| 5 | The differentiator: glanceability | [`005-glanceability/spec.md`](005-glanceability/spec.md) |
| 6 | Architecture | [`006-architecture/spec.md`](006-architecture/spec.md) |
| 7 | Testing | [`007-testing/spec.md`](007-testing/spec.md) |
| 8 | Phases | [`backlog/docs/Phases.md`](../backlog/docs/Phases.md) |
| 9 | Distribution | [`009-distribution/spec.md`](009-distribution/spec.md) |
| 10 | Open questions | [`backlog/docs/Open-questions.md`](../backlog/docs/Open-questions.md) |
| 11, 11.1 | Behaviour: what the shell does today, and how colour degrades | [`011-behaviour/spec.md`](011-behaviour/spec.md) |
| 11.2 | Undecided, with B1 to B24 | [`011-behaviour/undecided.md`](011-behaviour/undecided.md) |

A new feature gets its own folder, `specs/NNN-name/`, with the next free number.

An open question for the reader is a task labelled `decision` in the backlog, which is the one place open work is tracked. §11.2 rules that, and says what happens once the question is ruled: it keeps a `B` number in `undecided.md` and its behaviour moves to §11.1.

---
id: VIGIA-58
title: Classify every tracked markdown file under one written-layer rule
status: To Do
assignee: []
created_date: '2026-12-24T17:16:00Z'
labels:
  - process
milestone: m-2
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/504
type: task
ordinal: 58000
workflow_history:
  - at: '2026-12-24T17:16:02Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
`crates/vigia/tests/package.rs` classifies the repository's prose documents in three hand-kept lists, and nothing holds their union against the markdown files that exist, so a new document can land in none of them and get no rule. On main on 2026-10-19 the lists name six documents and `git ls-files '*.md'` returns twenty. Found by the altitude pass over [#374](https://github.com/breferrari/vigia/issues/374), 2026-09-10; checked against main on 2026-10-19.

## What happens

- `WRITTEN_LAYER_BUDGET` (`package.rs:2460`) gives a byte ceiling to two documents, `CLAUDE.md` (17,700) and `.claude/skills/take-next/SKILL.md` (22,400).
- `LEDGERS` (`package.rs:2503`) names `ROADMAP.md` and `REVOCATIONS.md`, which deliberately carry no ceiling; `no_ledger_carries_a_byte_ceiling` (`package.rs:2507`) holds the two lists disjoint.
- `contract_uncapped` (`package.rs:2937`) names `SPEC.md` and `RULINGS.md` as the contract, which carries no ceiling and is held by `spec_invariant_ids` (`package.rs:2910`) instead (since [#572](https://github.com/breferrari/vigia/pull/572), 2026-09-30).
- The other fourteen tracked `.md` files are in none of the three: `README.md`, `CONTRIBUTING.md`, `CHANGELOG.md`, `RELEASE-SMOKE.md`, `.claude/skills/take-next/unattended-loop.md`, `.claude/take-next/rules.md`, `.github/ISSUE_TEMPLATE/report.md`, `.github/PULL_REQUEST_TEMPLATE.md`, `.techpack/templates/notes.md`, `crates/vigia-core/assets/NOTICE.md`, `docs/CONFIG.md`, `docs/TECHPACK.md`, `docs/THEME.md`, `docs/research/318-drawing-vocabulary.md`. Nothing says whether that was a decision or an oversight.
- `register.rs::markdown()` (`crates/vigia/tests/register.rs:463`) already walks every `.md` file (skipping `.git`, `node_modules`, `target` and names containing `NOTICE`) to feed the hard-wrap and table-row gates, so the population is discoverable without a list.

## Why it matters

A session that adds a document a future session reads first gets no ceiling and no prompt to decide, and a reviewer cannot tell an unclassified document from one ruled out of reach. It is the shape of [#491](https://github.com/breferrari/vigia/issues/491), where `c` shipped as a pane toggle with no config key because nothing held the two sets against each other: one instance is an oversight, two is a norm.

## Ask

A ruling on what the out-of-reach bucket is for (the obvious line is everything not read before a pass, and it is a line rather than a rule until somebody says so), then a gate that reads the population from the tree.

## Done when

- [ ] Every tracked `.md` is classified exactly once: prose with a ceiling, a ledger, the contract, or out of the rule's reach, and the last bucket carries the reason.
- [ ] A test reads the population from the tree (the `register.rs::markdown()` walk) rather than from a list, and fails when a document is in no bucket or in two.
- [ ] The reason for the out-of-reach bucket is written where the next reader meets it.

## Background

- When filed, `WRITTEN_LAYER_BUDGET` held four prose documents and `LEDGERS` two. #572 later removed `SPEC.md` and `RULINGS.md` from the budget into the uncapped contract, so there are now three lists to stay out of rather than two.
- The gap predates #374's split: the budget never covered `README.md`, `RELEASE-SMOKE.md`, `CONTRIBUTING.md`, `CHANGELOG.md` or the other skill files, and nothing asserts that it should not. #374 doubled the same class of risk without worsening it in kind.
- Why it was not fixed in #374's pass: closing it means a ruling about each tracked `.md`, a long way past "a ledger and a prose file cannot obey one ceiling", which is what #374 asked. Folding it in would have been a session ruling on a dozen documents nobody asked about.
- `ROADMAP.md` carries a task row and a deferral-shelf row; the Shelf milestone was retired on 2026-10-19 and this issue is now in Phase 13.

**From the roadmap** (Phase 13 — testable by construction): Classify every tracked markdown file under one written-layer rule / Nothing holds the written layer's two lists against the documents that exist. **Moved to Phase 13, 2026-10-19**
<!-- SECTION:DESCRIPTION:END -->

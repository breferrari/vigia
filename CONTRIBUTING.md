# Contributing to vigia

Issues and pull requests are welcome. This file has everything you need to know before you open one, so a first contribution does not fail on any surprise.

## The short version

- **A plain bug report is welcome.** Two lines is enough: what you expected, what happened. Nothing here asks you to read the spec first.
- **Before writing code, read the spec.** It is long. That is the deal, and the reason is below.
- **Discussions are open** for anything that is not yet a bug or a proposal.

## Reporting something

Open an issue. What helps most:

- your terminal and its version, your OS, and `vigia --version`
- what you expected to see and what the pane actually drew
- a screenshot if it is about what the pane looks like

**Reports from use are the scarcest thing this project has.** An audit or a mutation pass found most of the open tasks, and not somebody watching the tool work. A report that begins *"I was watching an agent write and…"* is worth more than a well-formed proposal.

## Before you write code

**The spec is read before code, by everyone.** It is the contract: what must hold now, and why. Most of what looks like a free choice in this codebase already has a ruling, with the measurement that decided it recorded beside the rule.

That is a real ask. A change that contradicts a ruling is sent back, and the spec is the only place the rulings live. Start with:

- **§3 Invariants**: the eleven claims that everything else is built to keep
- **§11.1**: what the shell does today, rule by rule
- **§11.2**: questions that are open, and what was ruled on the ones that are not

The tasks, their order and their state are in `backlog/`, one file per task. `tools/backlog board` shows them, and [`AGENTS.md`](AGENTS.md#what-can-be-taken) has the list of what can be taken. `tools/backlog` runs a pinned Backlog.md through `npx`, so it needs Node and installs nothing. An issue is a report or a request from someone who uses vigia. When the maintainer approves one, it becomes a task that links back, and the issue closes when that task ships. `backlog/decisions/` is the evidence behind the rulings. You do not need it to write code or to open your first PR. You need it only to argue with a ruling.

## How work moves

A small fix goes straight to a task and a pull request. A fix of wording alone needs no task: its pull request is the record. Anything larger is shaped first.

1. **Shape.** `/speckit-specify` writes what the feature does in `specs/NNN-name/spec.md`, `/speckit-clarify` asks what is unclear, and `/speckit-plan` writes how it is built in `plan.md`. What is open is a question on the feature's "Shape" task, and what the plan decides is a record in `backlog/decisions/`. The maintainer approves the spec, then the plan. Stop after the plan.
2. **Split.** `/speckit-tasks` turns the approved plan into tasks in `backlog/`, after the maintainer's yes to the list. Then `/speckit-analyze` reports what does not fit between the spec, the plan and the tasks, before the first one is taken. A finding the maintainer accepts becomes a task, and the others create nothing. `/speckit-checklist` can check how well the requirements are written, and offers tasks in the same way. The spec, the plan and the tasks reach `main` in one pull request, before the first task is built.
3. **Build.** `/speckit-implement` goes through all the tasks of a feature, phase by phase. `/next-task` takes the one next task to a pull request, whether or not it belongs to a feature. Either way, each task is its own pull request.
4. **Merge.** The maintainer merges.
5. **Look back.** When each of a feature's tasks is Done or waits for somebody to try it, `/speckit-converge` compares the code with its spec. What is missing becomes new tasks after the maintainer's yes.

The commands are skills under `.claude/skills/`. Spec Kit's own files, version 1.5.1, are under `.specify/` and in the `speckit-*` skills. Two things differ from what it installs. Its steps read and write tasks, questions and decisions in `backlog/`, and never a `tasks.md` file: this changes the tasks, implement, analyze and converge skills most, and single lines of the other skills and of the plan and checklist templates. The tasks template we use is in `.specify/templates/overrides/`. Its constitution skill is left out, because the constitution is edited by hand. Installing or updating Spec Kit can put its own text back: compare the two, take what is new, and keep the tasks in the backlog. The sections of the spec that were written before this (0 to 11) keep their numbers, and [`specs/README.md`](specs/README.md) says where each one is.

## House rules

A first PR is most likely to break these rules.

- **Comments explain what the code cannot.** No issue numbers, no dates, no record of what an earlier draft of the comment said. A reference to `§11.1`, a `B<n>` ruling or an `I<n>` invariant is welcome and is the exception: it says *this code implements that rule*. `crates/vigia/tests/register.rs` gates all three.
- **A docblock longer than the item it documents means one of the two is wrong.**
- **An invariant without a failing test is a wish.** Nothing lands until a test fails when it is violated. If you cannot make it fail, say so in the PR and we will work out the gate together.
- **Numbers or it did not happen.** A type signature is not evidence and a single green run is not evidence.
- **Pure Rust.** Any dependency that pulls `cc`, `cmake` or `bindgen` breaks static Linux builds and Windows, and CI fails the build if one appears.
- **Do not hard-wrap prose.** Markdown files, PR bodies and commit message bodies do not wrap at all: one paragraph is one line, because GitHub renders a single newline as a line break.
- **Titles say what is broken or what to build.** One clause, no "because". The explanation goes in the body. A pull request has three sections, summary, test plan and release note, and GitHub fills the template in for you.
- **A title can become a release note.** See the next section for how the release notes are built and what you control.
- **The banner and logo live in [vigia-assets](https://github.com/breferrari/vigia-assets).** The README names each image at a commit of that repository, so a README published with a release keeps its images. To change one, open a pull request there; once it merges, move the commit in the README's image URLs in a pull request here.

## Release notes

Every pull request carries one of two labels before it merges: `release` or `internal`. A maintainer applies it, so you do not need write access to contribute. If you can set labels, set it yourself.

- **`release`** means the change ships in the binary: any file under `crates/*/src/` or `crates/*/assets/`, a dependency, or how `vigia` is installed. A change a user cannot see, such as a frame that costs less, is still a release. The pull request is listed in `CHANGELOG.md` and in the GitHub Release.
- **`internal`** means everything else: CI, tests, documentation, the backlog, the spec, scripts. The pull request is not listed anywhere.

What you control is the line a user reads. Put `Release-note: <one sentence>` in the Release note section of the pull request description, or in a commit message body on your branch, and that sentence becomes the changelog line instead of your title. Put `Release-note: none` when the change is internal. Write the sentence for someone who has never opened this repository: name what changed for them, not the rule behind it. If you write nothing, the title of a `release` pull request becomes the line, so make the title readable on its own.

When a change makes an earlier pull request's line wrong, add `Release-note-replaces: #<n>` beside your own note, one per pull request, and that line leaves the release's notes. A maintainer can open a release's notes with a short summary by adding `.github/release-summary.md` before the release; the release commit removes it.

The release reads the commit message first and the pull request description second, so a line in a commit wins. A line that an older `release` pull request in the same release already has is written once, so a stacked pull request does not repeat the notes of those below it. If that leaves a `release` pull request with no line, its description is read instead. The release log warns when a description has a line its commit lacks. The CI check on wording, described below, reads commits only.

Start the title of an `internal` pull request with a prefix that says what kind of work it is: `ci:`, `docs:`, `spec:`, `backlog:`, `skill:`, `test:`, or `chore:` for anything else. A `release` pull request starts with `fix:` for a defect or `feat:` for a new feature. Its title can become the changelog line, prefix included. The prefix is for people reading the log and the changelog. The label is what the release reads.

A release stops when a merged pull request carries no label, both labels, or a `Release-note:` line that disagrees with its label, such as `none` on a `release` pull request. The stop names the pull request so a maintainer can fix the label. It is not something you need to watch. If every change since the last release is internal, no version is released.

## Public files and contract files

Two kinds of document live here, and they are written differently.

- **Public files** are `README.md`, `CHANGELOG.md`, this file, the issue template and the pull request template. Release notes are copied from `CHANGELOG.md`. Write them in ordinary English: the fact first, short sentences, common words. Name what a user sees change, not the rule behind it.
- **Contract files** are the spec, `AGENTS.md` and everything under `backlog/`, which holds the rulings and the revocations. They keep their own style: present tense, and each ruling names who made it and when.

Phrases from the contract style are not allowed in public files. `.github/public-dialect.txt` lists them, and a test checks it. CI also checks your PR title and commit subjects against that list, and fails unless a commit body carries a `Release-note:` line. It also fails when a `Release-note:` line starts with `-`, `*` or `+` and a space, because the changelog would draw it as an empty list. CI does not rerun when you only edit the PR title, so push a commit after renaming.

## Running things

```sh
cargo nextest run --workspace --profile ci    # the suite; cargo install cargo-nextest --locked
cargo nextest run -p vigia --test notes heat  # one suite, then a substring of the test names
cargo test --workspace --doc                  # the doctests, which nextest does not run
cargo test --release --test budgets           # a release gate; first_paint and held_key are the others, each run on its own like CI does
CARGO_BUILD_WARNINGS=deny cargo clippy --workspace --all-targets   # the lints, with the warnings CI refuses
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps   # the docs, with the warnings CI refuses
cargo fmt -p vigia-core -p vigia -p xtask    # the members; --all would reformat the forks under vendor/
cargo deny check advisories licenses sources   # cargo install cargo-deny --version 0.20.2 --locked
cargo deny --exclude-dev check bans             # no crate that needs a C toolchain, outside dev-dependencies
```

To look at every picture state beside ordinary code edits, build the scene bed and run `vigia` on what it prints in another pane:

```sh
cargo run -p xtask --bin scene -- static   # every state at once, listed one per line
cargo run -p xtask --bin scene -- replay   # the same states written in bursts, about 25 seconds
```

Each run makes a new repository under your temp directory and touches nothing else.

`crates/vigia-core/tests/oracle.rs` holds vigia's diff to git's over generated changes. It runs 64 cases (16 on Windows, where each case is slow to start git; the nightly run takes Windows to 64), then 16 more with Windows line endings. `PROPTEST_CASES` sets the count for both: `PROPTEST_CASES=500 cargo nextest run -p vigia-core --test oracle`. A failing case is shrunk and saved to `crates/vigia-core/proptest-regressions/oracle.txt`, which is committed so every later run tries it first.

`crates/vigia/tests/view.rs` checks scrolling, the screen's position and follow over generated key presses, 64 cases each. `PROPTEST_CASES` raises that count too: `PROPTEST_CASES=500 cargo nextest run -p vigia --test view`.

The fuzz targets in `fuzz/` feed generated bytes to the code that reads pictures, SVG, PDF, LFS pointers, the note server's messages and the terminal's replies. They run on Linux and macOS and need a C++ compiler, the nightly toolchain that `.github/scripts/fuzz.sh` names, and cargo-fuzz (`cargo install cargo-fuzz --version 0.13.2 --locked`):

```sh
sh .github/scripts/fuzz.sh raster 60   # one target for 60 seconds; `all` runs every target at once
```

The first build takes several minutes. What stops a run is saved under `fuzz/artifacts/<target>/`, and `sh .github/scripts/fuzz.sh <target> <file>` runs it again under the same limits. To keep a finding, copy the file to `crates/vigia/tests/fixtures/fuzz/<target>/`, where `cargo nextest run -p vigia --test fuzz` replays it, and fix it there.

The `fuzz` workflow runs every target on a pull request that touches this code, and for an hour each week. It is separate from the required check, because it can find a defect that was there before your change. Read a red run on its own: its log names the target, and the `fuzz-crashes` artifact holds the input.

PDF pictures are on by default, in the release binaries, `cargo install vigia` and every build from a checkout. `--no-default-features` builds vigia without them, and then a changed PDF shows as binary.

The suites run under nextest with its `ci` profile, which runs every test and reports every failure in one pass; `cargo test`, and nextest without that profile, stop at the first failure. The release gates run under `cargo test`, as CI runs them. CI sets `VIGIA_BUDGET_SLACK=3` on every step, because its shared runners are slow.

A pull request runs fmt, clippy and the tests on Linux, macOS and Windows, a build on the minimum Rust version, the dependency check, the docs build and the suites that read documents. A pull request that changes only documents, skills, templates or images runs only the documents job. The slow suites run nightly on `main` and can be dispatched on a branch: the budgets in release on all three platforms, the musl binary Linux ships, the build without PDFs, the check for a C toolchain, the forks' own suites and the benches compile. A test that holds a frame to a fixed number of milliseconds is judged only there, in release; in a pull request's debug run it still checks the work it counts.

The dependency check reads `deny.toml`. It fails on a known advisory, a licence outside the allowed list, any crate it bans for needing a C toolchain (outside dev-dependencies), and any source other than crates.io. It runs on every pull request that changes code, and weekly on `main`, because a new advisory needs no code change. An ignored advisory carries its reason in `deny.toml`.

## What this project will not do

What this project will not do is listed in [the constitution](.specify/memory/constitution.md#non-goals-permanent).

## Licence

By contributing you agree that the project's licence terms also apply to your contribution.

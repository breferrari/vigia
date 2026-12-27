# vigia

A live diff **monitor** for the terminal. Not a review tool.

`vigia` is Portuguese: a watchman, and in nautical use a porthole. The window you look through. Also the verb: `vigia .` reads as "watch this."

## Start here

| To | Do |
|---|---|
| See what is next | The list under [What can be taken](#what-can-be-taken). The first row is the next task |
| Take it and ship it | `/next-task`, which checks the backlog against the spec before it starts. With a task id it takes or continues that task, and with a title it starts work that has no task yet |
| Build a whole feature | `/speckit-implement`, which goes through its tasks phase by phase |
| Read a task | `tools/backlog task view VIGIA-12 --plain` |
| Find a rule | `specs/README.md` says which file holds each section of the spec. Rulings are in `backlog/decisions/`, overruled ones in `backlog/docs/Revocations.md` |
| Shape a new feature | `/speckit-specify`, `/speckit-clarify`, `/speckit-plan`, then `/speckit-tasks` once the reader approves the plan. `CONTRIBUTING.md` has the steps under How work moves |
| Check a feature | `/speckit-analyze` reads its spec, plan and tasks before the first task is taken. `/speckit-converge` compares the code with them once each of its tasks is Done or has the label `waits` |
| Record a finding | Make a task with `tools/backlog task create`. Never a GitHub issue: issues are where users report |
| Ask the reader to decide | What holds up a feature or a task: a [question](#questions) on the task. What vigia should do apart from that: a task labelled `decision`, and build nothing for it until it is ruled |
| Check before a push | The commands under Running things in `CONTRIBUTING.md`, and `sh .claude/scripts/selftest.sh` after a change under `.claude/` |

Change a task with `tools/backlog`, not an editor. The skills are in `.claude/skills/`, and `.agents/skills` is the same folder. Read the rest of this file before the first change.

<a id="what-can-be-taken"></a>

## What can be taken

After `git fetch --prune`:

```sh
node -e '
const run = c => require("child_process").execSync(c, { encoding: "utf8", maxBuffer: 1 << 26 })
const main = {}; let task = {}
for (const line of run("git grep -hE \"^((id|status|updated_date): |  - waits$)\" origin/main -- backlog").replace(/[\x27"]/g, "").split("\n")) {
  const [key, value] = line.split(": "); if (key === "id") task = main[value.toUpperCase()] = {}; else if (line === "  - waits") task.waits = true; else task[key] ??= value
}
JSON.parse(run("tools/backlog task list --json")).tasks
  .filter(t => t.status === "To Do" && main[t.id] && main[t.id].updated_date == t.updatedAt && !main[t.id].waits && !t.labels.includes("waits") && !t.needsFeedback && t.dependencies.every(d => main[d.toUpperCase()]?.status === "Done"))
  .sort((a, b) => a.ordinal - b.ordinal).forEach(t => console.log(t.id, t.title, t.labels.join(" ")))'
```

It has each To Do task on `origin/main`, in the order of its `ordinal`, when all it depends on is Done on `origin/main` and it has no open question and no label `waits`. A task that another branch changed is left out until that branch is merged. A dependency that is Done only on another branch does not count, because a new worktree does not have it yet. `tools/backlog task list --ready` does not look at any of that.

A task with the label `waits` waits for something that is not work here, such as a person, a release elsewhere or a result. Its description starts with `Waits for`. Nobody takes it unless somebody names it, and whoever brings what it waits for takes the label off.

What only the reader can try, such as how a colour looks in their terminal, is a task of its own with that label. It depends on the build, so the build can be Done without it, and it says what to try. Nobody claims it. Record what the try showed on the branch of the work at hand, or on a [`tasks-` branch](#several-at-once):

- It worked: `tools/backlog task edit vigia-N --append-notes "..." --check-ac <index> -s Done`.
- It showed a fault: a note that says what failed, and a task for the fix, which this one then depends on. It stays To Do.

<a id="several-at-once"></a>

## Several at once

Agents work side by side, each in its own worktree and branch, and none has to know what the others do.

- A branch `task-N` means that somebody has that task. The name has nothing after the number, so the second push of the same claim is rejected.
- A task is held while it is In Progress, by its assignee, and only the branch that holds it edits it, answers to its questions included. `tools/backlog task view` shows both: look before you edit a task you do not hold.
- A task made for later, such as an accepted finding, goes on the branch of the work at hand and reaches `main` with it. With no work at hand, make a branch from `origin/main` named `tasks-` and a few words, with the feature's name where there is one, such as `tasks-012-sample-gaps`. Commit the tasks, push, open the pull request, and stop there: they can be taken once it is merged.
- The tool gives the next free id, and it sees every worktree of this clone and every pushed branch. Push what you created, all of it at once, before you build on it.
- The tool refuses some edits of a task that another branch changed, and not all. If two branches did change one, git reports a conflict in its file. Keep both changes, but only one of each line in the header, because the tool does not find a task with a doubled one. Two new questions get two headings: give the second the next number. Look at it with `tools/backlog task view` before you commit.

### The same id twice

Two clones that have not pushed can give one id to two tasks. It shows when the push of a claim is rejected, or after a fetch, when `tools/backlog task list` says "Conflicting task IDs across branches". A doubled document or decision shows only in `tools/backlog doc list` and `tools/backlog decision list`.

First rule out what looks the same. An old local copy of a merged branch gives that message too, and so does a reference to a branch that is gone from the remote. Run `git fetch --prune`, remove the local branch if its pull request is merged, and go on only if the message is still there. Never give a task that is on `main` a new id, unless both sides are merged.

For one task that began with a title, remove what you made and start again. For the tasks of a feature, give them new ids. If one side is merged, the other does it. If neither is, whoever notices does it, and pushes at once so that the other sees it. Do it before you bring `main` in. It touches no file of the other branch:

```sh
git fetch
tools/backlog config set checkActiveBranches false   # the tool now sees this checkout alone
tools/backlog task demote vigia-N                    # each task you made; the answer names its draft
tools/backlog doc archive doc-N                      # a document you made, if its id is double
tools/backlog doc delete doc-N
tools/backlog decision archive decision-N            # and a decision
tools/backlog decision delete decision-N
tools/backlog config set checkActiveBranches true
tools/backlog draft promote draft-N                  # each of them, in the same order: it gets a free id
```

A task keeps its text and state, and the dependencies between your tasks follow. Create the document and the decision again with the new task ids in their text, link them with `--add-doc` and `--add-decision`, and change the old ids in the spec's files too. If the branch has an old id in its name, rename it with `git branch -m`. Do not use `tools/backlog doctor --fix` for this: it goes by file name, and may renumber the task that is on `main`.

If both sides are merged, `task list` fails for everyone. On a branch from `main`, delete the backlog files of the side that keeps its ids, do the same steps for the other side, bring the deleted files back with `git restore`, and open a pull request.

## The tasks of one feature

A feature's tasks are the ones that refer to its folder, `specs/NNN-name/`. `--search` does not look at references, so use this, once as it is and once with `--completed`:

```sh
tools/backlog task list --json | node -e 'for (const t of JSON.parse(require("fs").readFileSync(0)).tasks) if (t.references.some(r => r.includes("specs/NNN-name/"))) console.log(t.id, t.status, t.title)'
```

The list also reads other branches. `tools/backlog task view vigia-N --plain` shows one task in full, with its labels, what it waits for and its criteria. A task whose first spec reference is another feature belongs to that one, and this reference is context. A task that begins with "Shape" ends when the feature's tasks exist. It is not one to build, so leave it out when you build. While one is open, its feature is not complete. Whoever takes it goes through `/speckit-specify`, `/speckit-clarify` if something is open, `/speckit-plan`, `/speckit-tasks` and `/speckit-analyze`, all in its one pull request, and waits for the reader's approval of the spec, then of the plan, then of the list of tasks.

A milestone is a phase of vigia, as `decision-1` rules, and never a feature: a feature's tasks are found by their reference. The label `phase-N` is a step inside one feature.

### The plan of tasks

What a feature's tasks have in common is one document in the backlog, named "Plan of tasks: NNN-name". It has the goal, the independent test and the checkpoint of each phase, the dependencies, the parallel examples and the implementation strategy. It names the tasks by id and never says their state. `/speckit-tasks` writes it once, and the "Shape" task and every task the feature has then link to it. No other step edits it. A task added later links to it too, and says in its own description what the document would have said: its purpose, and the checkpoint or test it is checked against.

```sh
tools/backlog doc list --search "Plan of tasks: NNN-name" --plain
tools/backlog doc view doc-N --plain
```

### Name the feature

Spec Kit's scripts read the current feature from `SPECIFY_FEATURE_DIRECTORY` or from `.specify/feature.json`, which git ignores. A new worktree has no such file, and an old one can name another feature. So put the feature's folder in front of the call:

```sh
SPECIFY_FEATURE_DIRECTORY=specs/NNN-name .specify/scripts/bash/check-prerequisites.sh --json
```

Take it from what the reader named, or else from the task's reference to its spec. If neither says, ask. Do not export it: `/speckit-specify` always makes a new folder, and would take this one.

<a id="questions"></a>

### Questions

A question that holds up a feature or a task is on a task, also when the spec has it in its text. The spec keeps its text and its answers, and the backlog shows what is open. A fact that only a try can show, such as what a terminal does, is not such a question: it stays in the spec's open questions and becomes a criterion of a task the reader tries.

```sh
tools/backlog task ask vigia-N "Which key opens it? (FR-003)"
tools/backlog task list --needs-feedback --plain
tools/backlog task answer vigia-N 1 "The o key"
```

It goes on the task it blocks. While that task does not exist, it goes on the feature's "Shape" task. If the feature has none, create it:

```sh
tools/backlog task create "Shape <feature>" -m "<phase title>" --ref specs/NNN-name/spec.md \
  --ac "The reader approved spec.md" --ac "The reader approved plan.md" \
  --ac "The plan is split into tasks"
```

Before the feature has a folder, leave out `--ref`: `/speckit-specify` adds it. If a "Shape" task led to the spec, use that one. `/speckit-plan` ticks the first criterion. `/speckit-tasks` ticks the other two and sets the task Done. The spec, the plan and the tasks reach `main` in its pull request, before any of the feature's build tasks is taken.

### Decisions

What a plan chooses, a ruling the reader gives in answer to a question, and a choice a task needed his yes for are recorded in `backlog/decisions/`, in the form of the records that are there. The rule that must hold goes in the spec first. The record has the evidence: Context names the spec or the task it came from, Decision ends with `Ruled <date>, reader|session. User-facing: <sentence|none>`, and Alternatives has each rejected option with its reason.

A ruling that answers a question on a task, which links the two:

```sh
tools/backlog task promote-answer vigia-N 1 --title "<title>"
tools/backlog decision edit decision-N -s accepted --context "..." --decision "..." --consequences "..." --alternatives "..."
```

Any other decision:

```sh
tools/backlog decision create "<title>" -s proposed --context "..." --decision "..." --consequences "..." --alternatives "..."
tools/backlog decision accept decision-N
```

Accept it only after the reader's yes. After a no, `tools/backlog decision reject decision-N` keeps it as rejected. An answer that only states a fact is not a decision. A ruling that is withdrawn moves word for word to `backlog/docs/Revocations.md`.

### Research

Research for a feature's plan is that feature's `research.md`. Research that belongs to no feature yet is a note in `docs/research/`, named like the ones there. It gives a source for each claim, and says what it could not verify. It has a task, like other work. A note states facts and decides nothing: what is decided from it is a decision, as above.

## What this is, in one paragraph

You run an AI coding agent in one pane and `vigia` in the pane beside it. It shows the working-tree diff as it changes, continuously, without being touched. It is ambient. It is closer to `btop` than to a git client: you read state from shape and colour, glance away, and glance back.

## The product class is the whole thesis

`vigia` is **monitor-class**: already open, rarely touched, correct with zero input, cheap for days, glanceable. It is not a **reviewer**: something you launch per changeset to step through, annotate and decide on.

That distinction is not stylistic. It generates every budget in the spec, and those budgets are the product.

**If a change makes `vigia` a better reviewer at the cost of an invariant, the change is wrong.** Reject it and say why.

## Stack — settled, do not relitigate

| Layer | Choice | Why |
|---|---|---|
| TUI | `ratatui` + `crossterm` | `bottom`, a btop-class system monitor, runs exactly this pair. `crossterm` is the only backend with Windows plus cross-platform mouse. `termion` is Unix-only |
| Git | `gix` | In-process diff. No `git diff` subprocess per tick |
| Watch | `notify` | Native FS events per platform, which I1 requires instead of a timer. Pure Rust: no `cc` on any tier-1 target. Coalescing is ours, not its debouncer crate |
| Highlighting | `syntect` | Pure Rust, so no C toolchain in CI. What `delta` and `bat` use |
| Release | `cargo-dist` | Cross-platform binaries + Homebrew formula + GH workflow |

Everything above is pure Rust on purpose: `--target x86_64-unknown-linux-musl` gives a static binary with no cross-toolchain, and macOS/Windows are tier-1. **Choosing tree-sitter over `syntect` reintroduces a C toolchain**: that is a spec change, not an implementation detail.

**Reading a dependency's source: address it, never search for it.** `ratatui` 0.30 splits into `ratatui-core`, `ratatui-crossterm` and `ratatui-widgets`, so the types this project draws against most often (`Buffer`, `Cell`, the layout solver) live in a **transitive** crate that is not in this workspace. Its source is in the Cargo registry cache, behind a hash-suffixed index directory and a version-suffixed crate directory. Both of these are instant:

```bash
ls ~/.cargo/registry/src/*/ratatui-core-*/src/buffer/          # the sources, addressed directly
cargo metadata --format-version 1 | jq -r '.packages[] | select(.name=="ratatui-core") | .manifest_path'
```

**Never run `find /` on Windows.** Under Git Bash `/` is the MSYS root, which mounts the Windows registry as directories under `/proc`, so the walk never terminates, and `~/.cargo` is not under it anyway. `.claude/scripts/scan-guard.mjs` refuses the call. Bound any exploratory scan with `timeout`, and prefer Glob or Grep pointed at an explicit path.

`gix` was the least-precedented dependency here, so Phase 1 proved it before anything was built on top. **Proven 2026-07-30:** hunk boundaries match `git diff -U3` exactly and every Phase 1 budget holds with room. Evidence and the one constraint it came with are in spec §10.

## Method: spec-driven, drift-enforced

The spec (`specs/README.md` maps its sections) is the source of truth. Code is written against it.

1. If the code and the spec disagree, **stop.** One of them is wrong. Decide which, and change that one deliberately, in its own commit.
2. Every invariant in the spec has a test that fails when it is violated. An invariant without a failing test is a wish. The spec and `backlog/decisions/` have no size cap: `package.rs` fails only when an invariant id leaves the table.
3. Performance budgets are tests, not aspirations. The thesis is a measurable claim, so a regression past budget **fails the build**.

Do not add a dependency, a flag, or a subcommand that the spec does not name. Propose it, get it into the spec, then build it.

## Where design decisions live

Design rationale for this project is recorded outside this repo, reachable through the **`vigil` MCP server**. This repo declares its identity as `vigia` in `.om-project`, which is what scopes reads and writes to this project.

### Reading

| Tool | Use it for |
|---|---|
| **`search`** | The full written record: why the product class is what it is, why each dependency was chosen, which alternatives were rejected and on what evidence, what each budget was set against. **Start here.** |
| **`expand`** | Once you have a specific note, see what it links to and what links back. Cheaper and more exact than searching again for the neighbourhood. |
| **`recall`** | Short durable lessons scoped to this project. Pass `explain: true` when something you expected is missing: it distinguishes "scoped away" from "never existed". |
| **`reason`** | A judgement that needs several notes weighed against each other, for example "is what I am about to do consistent with what was decided". It spawns a second session, so it is slower and costs more. Use it only when `search` returned the notes but not the answer. |
| **`health`** | When something that should be there cannot be found. Every failure in this layer looks identical from the outside (no results), and this is what tells them apart. |
| Resources | Notes are also exposed as `vault://note/<path>` and can be read directly when the title already answers the question. |

**`recall` is empty until sessions put things in it.** Early on it returns nothing, and that is *not* evidence the record is missing. Do not conclude "there is no record" from an empty `recall`. Use `search`.

Consult the record before changing:

- the CLI surface (flags, subcommands, exit codes)
- the rendering contract (what a "diff view" includes and excludes)
- the file-watching strategy and its platform assumptions
- the performance budgets and what they were set against

If that record and this repo disagree, the record holds the *why*. Reconcile before changing behaviour.

### Writing

Two tools, and picking the wrong one is the common mistake. **The test is whether it helps someone working on a different project.**

**`remember`** stores a durable **lesson**: a constraint you discovered, a gotcha that cost time, a rule that generalises. Not status, not a task summary, not anything you resent being told again in six weeks.

- `confidence` is `verified` | `inferred` | `unverified`. Be honest: a reader trusts this field. Supply `verification` whenever you claim `verified`: how you know, that is, the test you ran or the source you read.
- `scope` decides who ever sees the memory again, and it is the field most often got wrong from this repo. Three values, and the middle one is not decoration:
  - **`project`**: true because of how *this* tool is built. `scope: "project"` with `projects: ["vigia"]`. The settle margin being two seconds is this.
  - **`platform`**: true for anyone on the same technology, whoever they are. **This repo sits on two, and they are not the same one.** A `gix`, `syntect` or `ratatui` limitation is `platforms: ["rust"]`. A `TERM`, colour-depth, ANSI or terminfo fact is `platforms: ["terminal"]`. It reaches a Go or Python TUI identically, and reaches nothing that has no terminal. Name both when both are true.
  - **`general`**: true with no platform at all: test shapes, review process, git and CI workflow, how an audit converges. It reaches **every** project the vault serves, so a fact about `TERM` filed here is served to a backend that has no terminal in it.

`general` is the easy over-claim, because it is the only one that needs no vocabulary. **If the lesson names a specific library, runtime, or environment variable, it is almost certainly `platform`.**
- `links` connects it to existing notes by title. `supersedes` corrects an earlier memory: the old one is kept and back-linked rather than deleted. **Correcting the scope of an earlier memory is a real use for it**: re-file with the right scope and supersede the original. The original keeps the reach it declared, but is served only where its correction is also served, so the narrowing takes effect and the stale, wider copy does not reach everybody on its own.
- `dry_run: true` previews first.

**`record_work`** files what happened **here** into the vault. Use it at the end of a real piece of work. Write it for a session that will not have your context and cannot re-read your diff, so fill every field you can: `summary`, `changes` (one line per file, what and why), `decisions` (especially where you rejected an alternative), `learned` (surprises and near-misses), `open` (unresolved threads that nobody is meant to assume are handled), `verification` (tests run and their result, failures stated honestly). `kind: "decision"` files it as a decision record. `informed_by` credits the notes you actually read.

**If a write is refused for tool-call markup, retry once smaller in total size** (the required fields, prose trimmed), then file the note by hand under `projects/vigia/notes/` and comment on [breferrari/obsidian-mind#244](https://github.com/breferrari/obsidian-mind/issues/244). The same fold hits `remember`. Fields you drop survive as prose but stop being queryable.

Rule of thumb: **a `gix` limitation that any Rust project can hit is a `remember`**. Note that it is `scope: "platform"` with `platforms: ["rust"]`, not `general`, which is exactly the call this section exists to get right. **"Landed the watch engine and here is what it cost" is a `record_work`.** Do both when both are true.

Before finishing work that changed or clarified a decision here, write it down.

## Bias to building

**The default is build, and a refusal needs a reason that survives being checked.** Spec §0 carries the rules for citing the record, and every reader passes it: a ruling is its reason plus a date, a reason naming an absence expires fastest, an invariant's own words have to reach the case, a budget arrives with its current headroom, and a reason that collapses reopens the question. The frame path runs at **2.4ms p50** against a 16ms budget. A cost cited without that headroom is not a measurement.

Three rules that are this file's rather than the spec's:

- **Measure the whole, not the part, and before the cost restricts anything.** Two fixtures, the same workload with and without the thing being priced, interleaved so a loaded machine moves both. A zero from a clock is a quantum until timed across enough repetitions to clear it: `GetThreadTimes` steps at 15.625ms on Windows and read a 2.60ms burst as nothing. A cap is a feature restriction and needs the same bar as a refusal. Measured in situ, a sizing cap read 17.93ms against 18.43ms unsized and was deleted.
- **What ships is what was asked for and nothing narrower.** A bound taken from a neighbouring tool's default is that tool's decision, not a ruling here ([#272](https://github.com/breferrari/vigia/issues/272) imported `delta`'s wrap cap, which he never asked for).
- **A session's own prior decision is a record of what was done, not permission withheld.** Name the reader's decisions. Never cite a session's as a constraint on him.

Size the rigor to the surface: look and feel is `/simplify` plus a screenshot. The rest is next-task's step 6.

## Rulings say who made them

Every ruling and every constant in the spec names its author:

```
Ruled 2026-08-26, reader.
Ruled 2026-08-26, session.
```

**Unattributed means a session inferred it, and an inferred ruling does not bind the reader.**

A new ruling also carries `User-facing: <one sentence>` or `User-facing: none`. A `none` ruling never appears in the README, the CHANGELOG or a PR title.

Mark the origin of the **ruling**, not of the symptom. "Reported from the pane" describes where a complaint came from and says nothing about who chose the constraint attached to it. #272's cap was reader-reported and session-decided, and writing only the first let it be quoted back at him as his own.

## Rulings can be revoked

When the reader overrules a ruling, **delete it in the same commit as the change.** Not annotated, not marked superseded, not kept with a note about what it used to say.

A rule that survives being overruled re-fires on the next session, and he argues it again from zero. #272's cap was overruled and still sat in the source, the spec and a gate a day later. If it is not deleted, the override did not happen.

## The spec is present tense

The spec says what holds now. When a ruling is replaced, the old text goes: git has it, and `backlog/decisions/` takes the trail when the trail is still needed to apply the rule.

**Annotating in place is not an option.** Kept paragraphs pile up until the contract is unreadable.

## Public language

Contract files (the spec, `backlog/`, this file, `.claude/`) keep the house style. Public files (README, CHANGELOG, CONTRIBUTING, the issue and PR templates, release notes, PR titles) use ordinary English and name what the user sees. `.github/public-dialect.txt` lists the banned phrases; `register.rs` and CI enforce it.

When a subject would be a poor release note, put `Release-note: <one sentence>` in the commit body; squash drops the PR body. Every PR carries one label, `release` or `internal`, and only `release` reaches the CHANGELOG. `Release-note: none` goes with `internal`. An `internal` title starts with its kind (`ci:`, `docs:`, `spec:`, `backlog:`, `skill:`, `test:`, `chore:`); a `release` title starts with `fix:` or `feat:`.

## Releasing

**Dispatch the `bump and release` workflow.** That is the whole procedure:

```sh
gh workflow run "bump and release" -f bump=<patch|minor|major> -f rehearse=false
```

It raises the version, commits it to `main`, builds the four target artifacts, creates the GitHub release, publishes the Homebrew formula, and runs `cargo publish --workspace`. Nothing else starts a release; a tag push is not a trigger.

Pick the level from the diff. On `0.x` a new feature **and** a breaking public API change both go in the **minor**. `patch` is for fixes that change no signature. `rehearse=true` runs the whole path and publishes nothing, and this is the way to check a change to the release machinery itself.

Do not dispatch when every PR since the last tag is `internal`: the bump refuses it, and it refuses a PR labelled neither.

**`RELEASE-SMOKE.md` is not this procedure.** It is a human pre-flight on three platforms that an agent cannot tick. Read it before a release that changes packaging, installation or the takeover.

## House rules

- **No agent-session artifacts in anything that lands in the repo.** No `claude.ai/code/session_*` URL, no `Claude-Session:` trailer, no local absolute path. Not in commit messages, PR or issue bodies, or files. `.claude/scripts/leak-guard.mjs` refuses a `gh` publish or a `git commit` carrying one, and `sh .claude/scripts/selftest.sh` exercises every guard offline.
- **No AI attribution.** No `Co-Authored-By:` naming a model, no "Generated with" footer, squash messages too.
- **No em-dashes** in anything published under Brenno's name: README prose, release notes, issue and PR bodies, commit messages. Use a period, a comma, a colon, or parentheses.
- Probe capability by behaviour, never by asking. A single green run is not evidence when the defect is non-deterministic.
- Verify the whole artifact, not just the property you were fixing.
- **Write plainly.** Comments, commits, PR and issue bodies, and replies to the reader: short sentences, common words, the fact first. No metaphor, no aphorism, no rhetoric. If a line needs a second read, rewrite it. The register of this file is not a model to copy; see Public language.
- **Code is clean: most items carry no comment.** A comment is documentation of a public item that says what its signature cannot, or a note where the code cannot explain itself: why the obvious approach is wrong, an invariant a caller must hold, a cost invisible at the call site. Not a restatement of a name, a field or a variant, not an account of which function a test helper copies, not an issue number, a ruling id or its own history. If a name needs its comment, rename it. Before a push, read every comment line the diff adds and delete each one that fails this. Ruled 2026-12-25, reader. User-facing: none. **A note, not an argument**: `// Unverified: a check would hash the whole file on every refresh.`, not `// Not verified: the checksum is compared rather than trusted, and verifying it would hash the whole file on every refresh.` Will it hold up in two years, without the session? A docblock longer than its item means one of the two is wrong.
- **A name is a label, not a sentence.** Every name: functions, types, constants, tests, branches, issue titles, headings, task titles. Two to four words, the thing itself, no *because*, no *when*. Test: `footer_words`, not `the_footer_says_sent_when_one_took_it_and_noted_when_none_did`; the sentence goes in the assert message. Issue: `Staged count rebuilt on every paint`, not `An empty pane rebuilds the staged count on every paint`. A PR title or commit subject is the one exception: a short imperative, `Skip no-op status walks`. **Most of this repository's existing names are sentences. Do not copy them.**
- **Nothing prose stops at a column. One paragraph is one line.** Markdown files, issue and PR bodies, commit message bodies: no hard wrapping anywhere. GitHub turns a single newline in a body into a real line break, so a paragraph wrapped at 80 arrives broken mid-sentence. That gave 811 forced breaks across sixteen of this repository's PRs before anyone measured it. Gated by `register.rs::no_prose_paragraph_is_hard_wrapped` over every tracked `.md`. **Code comments are the exception**: nothing renders them. Check a body with `gh api repos/OWNER/REPO/pulls/N -H "Accept: application/vnd.github.html+json" --jq '.body_html' | grep -c '<br'`.

<div align="center">

<picture>
  <source media="(prefers-color-scheme: light)" srcset="https://raw.githubusercontent.com/breferrari/vigia-assets/83732d724bc1038d133103066df5585674642309/banner-light.png">
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/breferrari/vigia-assets/83732d724bc1038d133103066df5585674642309/banner.png">
  <img src="https://raw.githubusercontent.com/breferrari/vigia-assets/83732d724bc1038d133103066df5585674642309/banner.png" alt="vigia: the pane beside your coding agent" width="100%">
</picture>

***vigia*** *(Portuguese): a watchman, the one who keeps watch. At sea, also a porthole.*

[![crates.io](https://img.shields.io/crates/v/vigia?style=for-the-badge&logo=rust&color=39c5cf&labelColor=0d1117)](https://crates.io/crates/vigia) [![downloads](https://img.shields.io/crates/d/vigia?style=for-the-badge&color=3fb950&labelColor=0d1117)](https://crates.io/crates/vigia) [![ci](https://img.shields.io/github/actions/workflow/status/breferrari/vigia/ci.yml?branch=main&style=for-the-badge&label=ci&color=3fb950&labelColor=0d1117)](https://github.com/breferrari/vigia/actions/workflows/ci.yml) [![license](https://img.shields.io/badge/license-MIT-e3b341?style=for-the-badge&labelColor=0d1117)](https://github.com/breferrari/vigia/blob/main/LICENSE) [![rust](https://img.shields.io/crates/msrv/vigia?style=for-the-badge&logo=rust&label=rust&color=f85149&labelColor=0d1117)](https://crates.io/crates/vigia)

**Your agent writes in one pane. `vigia` watches in the terminal pane beside it, and carries your words back.**

It shows the working-tree diff live, as the agent writes it. Click a line, type one sentence, and it goes to the agent that wrote that line.

`< 50 ms` to first paint · `60 fps` while files are being written · `0` wakeups while idle · legible at `40` columns · pure Rust, on macOS · Linux · Windows

</div>

<img src="https://raw.githubusercontent.com/breferrari/vigia/main/assets/preview.svg" alt="The vigia interface: a pinned list of three changed files, each row with a status letter, a path, a heat strip, a sparkline and line counts, a caret on the file being read and a dot on the one written last; under it that file's syntax highlighted diff, with a note box open under a changed line and the sentence for the agent typed in it, a scrollbar down the side, and a status bar with key hints, frame time, memory and the follow state." width="100%">

---

## 🔭 Why

**This is not a diff viewer you open.** A diff viewer shows *what changed* once, when you ask. A coding agent edits **fast**, across **many files**, often while you are reading something else. Its scrollback tells you what it *said* it did, not what actually changed on disk.

`vigia` shows what actually changed, continuously, without you touching it. It also sends a sentence from you back to the agent, tied to the line you were looking at. One pane writes. One pane watches, and answers.

|  |  |
|---|---|
| 🤖 **For the pane beside the agent** | Zero input. It follows the newest change and scrolls to it on its own |
| ✍️ **Talk back to a line** | Click a line number, type, `Enter`. Your agent gets the file, the line and your words |
| 🖼️ **Pictures, not bytes** | A changed image, SVG or PDF shows its old and new pictures side by side |
| 🕰️ **Look back without leaving** | `B` stands the pane anywhere in the branch's history, and back |
| 🪶 **Cheap enough to leave open for a week** | Zero wakeups while idle. Under 5% memory drift over 24 hours |
| 📐 **Fits half a laptop screen** | Legible at 40 columns, because that is the actual pane you have |
| ⌨️ **Nothing to learn first** | `?` draws every gesture, `m` every on/off setting. `~/.config/vigia/config` decides what it opens as |

> [!NOTE]
> **A monitor, not a reviewer.** It can browse history and send your notes to the agent, but it asks nothing of you. A reviewer is something you launch, work through and finish. `vigia` is already open, correct before you touch it, and still correct if you never do.

## ⏱️ Try it in 30 seconds

```sh
brew install breferrari/tap/vigia    # macOS and Linux
vigia                                # in the pane beside your agent, inside a repo
```

Using Claude Code? Press `m` in vigia, open the Notes tab, and press `Space` on `Claude Code`. That one press sets up everything your notes need.

No Homebrew, or on Windows? [Install](#install) has a prebuilt installer for each.

---

<a id="talk-back"></a>

## ✍️ Talk back to the line

You see a line you want changed. Click its line number, type one sentence, press `Enter`.

**Set it up with one press.** In vigia, press `m`, open the Notes tab, and press `Space` on `Claude Code`. You do it once, for every project you open.

![The vigia pane with the config menu open on the Notes tab. The Claude Code row reads ready, and the four lines under it each read yes: the agent can read your notes, a note reaches a running session, open notes are mentioned at each prompt, and notes follow the agent to its worktree.](https://raw.githubusercontent.com/breferrari/vigia/main/assets/frame-claude.svg)

The press adds vigia's MCP server and its hooks to your own Claude Code settings, not to the repository, and only what is missing. It needs `claude` on your `PATH`. Agents you start from then on have it all. [Prefer to do it by hand?](https://github.com/breferrari/vigia/blob/main/docs/NOTES.md#by-hand) Using another agent? [It has its own steps](https://github.com/breferrari/vigia/blob/main/docs/NOTES.md#other-agents).

**Then write a note:**

```
  40 +          self.deadline = Instant::now() + DEBOUNCE;
     ✎ should this reset on every event, or just the first?
```

1. **The pane writes the note first.** Each note is a file in a directory kept for this worktree under your state directory, never inside the worktree or `.git`. So a note survives a restart of the pane or the agent, and an agent in another project sees only the notes you send it.
2. **Then it hands the note to the agent.** The footer says which agent session took it, such as `sent to session1`, or what to do when none did, such as `saved · start an agent to pick it up`. The note then waits for the agent to look. `sent` means the session took the line. It does not mean the agent has read it. If the agent is waiting on a permission prompt, the note queues and is handled once you answer (observed 2026-10-20 with Claude Code 2.1.304 on macOS).
3. **The agent gets the file, the line, your words and the code around it**, as plain text:

   ```
   vigia note on src/watch.rs:40

   should this reset on every event, or just the first?

     37 |     }
     38 |     fn coalesce(&mut self, ev: Event) -> Option<Frame> {
     39 |         if self.pending.is_empty() {
   > 40 |             self.deadline = Instant::now() + DEBOUNCE;
     41 |         }
     42 |         self.pending.push(ev);
     43 |         None

   Act on it, then resolve it with the vigia MCP server: resolve(id: "65e47ff14944b-79fa-0", note: "<one line: what you did, or why you declined>"). Ask only if the note is unclear, and ask here, with options: the pane cannot answer.
   ```

4. **The agent fixes the line and resolves the note** with one line saying what it did. That line appears under your note, and then the note leaves. If it declines the note, it resolves it with the reason. If the note is unclear, it asks you in its own session, because you cannot answer in the pane.

**See your notes in one list.** Press `N`, or click `notes` or their count in the header, to open it. To write several notes before any goes out, turn off `Send each note as I write it` there: `Enter` then keeps each one, and `S` sends them all as one message. `Tab` picks which Claude Code session gets them, in this project or another. Wherever that session works, its answer shows under your note.

![The vigia pane with the notes list open from the header. The first row sends the two notes that wait to the agent named at its right end. Under it are four notes with their file and line, two to send, one seen and one sent, then the settings to show notes in the code and to send each note as it is written.](https://raw.githubusercontent.com/breferrari/vigia/main/assets/frame-notes-list.svg)

`vigia` calls no model, summarises nothing and judges nothing. It carries your words, and the agent answers.

**How it reaches the agent.** `vigia mcp` is an MCP server with four tools: `notes`, `reply` and `resolve` for the notes, and `worktree`, with which an agent says which worktree it is working in. Hooks do the rest: `vigia mcp register` records a running Claude Code session so `Enter` can post the note straight into it, and `vigia mcp pending` puts one line in front of your next prompt when a note is waiting. When a session starts an agent in a worktree of its own, the worktree menu lists that agent, and a note you pin in its worktree reaches it after its next tool call.

| | MCP server | Posted into a running session | Line before your next prompt |
|---|---|---|---|
| **Claude Code** | yes | yes | yes |
| **Any other MCP client** (Codex, for one) | yes | no | yes, with a prompt hook |

Without the live post, a note waits until the agent next calls `notes` or you send your next prompt.

**How fast.** From `Enter` to the note arriving on the session's socket. Measured 2026-10-20: 3.4 ms at the median and 21 ms at the slowest, over 32 notes on an Apple M1 Max with a release build ([how](https://github.com/breferrari/vigia/blob/main/docs/NOTES.md#how-fast-a-note-leaves)). How soon the agent acts on it after that is up to the agent.

[**Notes to the agent**](https://github.com/breferrari/vigia/blob/main/docs/NOTES.md) has what each note state means, other agents, and the small print.

---

<a id="install"></a>

## 🚀 Install

Homebrew, on macOS and Linux:

```sh
brew install breferrari/tap/vigia
```

A prebuilt binary, with no toolchain at all:

```sh
# macOS and Linux
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/breferrari/vigia/releases/latest/download/vigia-installer.sh | sh

# Windows
powershell -ExecutionPolicy Bypass -c "irm https://github.com/breferrari/vigia/releases/latest/download/vigia-installer.ps1 | iex"
```

From source, with a Rust toolchain: `cargo install vigia`.

[**Installing**](https://github.com/breferrari/vigia/blob/main/docs/INSTALL.md) covers the release archives, checking a download, and upgrading on Windows while an agent session is open.

## 🧭 Your first five minutes

1. **Point it at a repo.** `vigia` watches the tree you are in, or `vigia ~/code/some-repo`. Leave it in the pane beside your agent. There is nothing to configure and nothing to press.
2. **Let it follow.** As your agent writes, files appear in the pinned list at the top and the diff scrolls to whatever landed last. The sparkline says *when*, the heat strip says *where in the file*, the counters say *how much*.
3. **Say something about a line.** Click a line number, type, `Enter`, as in [Talk back to the line](#talk-back).
4. **Look back when you need to.** `B` lists every place the pane can stand: the live tree, the branch point, or any commit behind it. `b` brings you back to the live tree.
5. **Forget the rest.** `?` puts every gesture on screen, and `m` every on/off setting.

---

## 👀 What you see

![The vigia pane, labelled down its left side: the header naming the worktree and how many files changed; the list of changed files with their status letters, paths, sparklines and line counts, the newest marked by a pulse, and heat strips showing where in each file the changes sit; the diff of the file being read, with its heading, hunk and lines; and the status bar with key hints, frame time, memory and position.](https://raw.githubusercontent.com/breferrari/vigia/main/assets/frame-glance.svg)

Each row answers one question: the caret says where you are, the pulse `●` which file was written last, the note mark whose turn it is, the heat strip **where** in the file the change is, the sparkline **when** it changed, and the counters **how much**. The diff is syntax highlighted, and the words that changed inside a line are lit brighter than the line around them.

**A changed picture shows as pictures**. A changed image, SVG or PDF draws its old and new versions side by side, with the changed pixels marked. Terminals that draw Kitty graphics, Sixel or iTerm2 images (kitty, Ghostty, iTerm2, WezTerm, foot, Windows Terminal) draw them sharp. Everywhere else they draw in half-blocks, which need 24-bit colour.

[**Reading the pane**](https://github.com/breferrari/vigia/blob/main/docs/READING.md) explains every signal, how a file finds its language, and what the pane never selects.

## ⌨️ Keys

**Keys**

| | |
|---|---|
| `j` `k` `↑` `↓` | scroll a row |
| `n` `p` `→` `←` | next / previous file |
| `f` | follow the newest change, or stop |
| `s` | one file, or the whole diff |
| `a` | show or hide staged changes |
| `B` | everywhere else it can stand |
| `W` | the repository's other worktrees |
| `N` | your notes: send, clear, or go to one |
| `S` | send the notes that wait |
| `Ctrl+L` | redraw, and send pictures again after a tmux reattach |
| `?` `Esc` | every gesture, on screen |
| `q` | quit, after asking; `q` again quits at once |
| `Ctrl+C` | quit |

The mouse works too: the wheel scrolls what you point at, a click on a file jumps to it, and dragging the diff copies those rows. [**Keys and mouse**](https://github.com/breferrari/vigia/blob/main/docs/KEYS.md) has every key and gesture.

---

## ⚡ Promises

Budgets, not hopes. Each one has a test that fails when it is missed. Every regression **fails the build** except memory drift, which a scheduled soak checks.

| | | |
|---|---|---|
| 🔔 | **Event driven** | Zero wakeups while idle. No filesystem event, no work. Never a polling timer |
| 🚀 | **Instant start** | Under 50ms to first paint |
| 🌊 | **Streaming** | First paint under 100ms, even on a 100,000 line diff |
| 🎞️ | **60fps** | Frame time under 16ms at p99, *while files are being written* |
| ♻️ | **Incremental diff** | Re-diff cost scales with what changed, not with your worktree |
| 🖍️ | **Incremental highlight** | Re-parse cost scales with your edit, not the file |
| 🪶 | **Flat over days** | Under 5% memory drift across 24 hours. No retained temp files |
| 🧘 | **Correct untouched** | Follows the newest change and scrolls to it with no input |
| 📐 | **Narrow panes** | Legible at 40 columns |
| 🚪 | **Clean exit** | Terminal restored on every exit it can observe: the quit key, `Ctrl+C`, an error, a panic, or the first kill from outside |

## 🎨 Make it yours

**It matches your terminal out of the box.** At startup `vigia` asks your terminal whether its background is dark or light and picks the matching palette. There is nothing to set up.

**To make it yours, write a theme file** at `~/.config/vigia/theme`. Start from a built-in palette (`dark`, `light` or `ansi`) and change only what you want:

```ini
base            = dark
added           = #3fb950
removed         = #f85149
```

It is read every time the pane starts. [**Theme**](https://github.com/breferrari/vigia/blob/main/docs/THEME.md) lists every colour you can set.

**Settings** (staged changes, wrapping, the note rows, when notes are sent, how pictures are drawn, the update check, what the pane opens as) live in `~/.config/vigia/config`. Press `m` in the pane to switch them, and every change you make there is saved to that file. An edit you save to the file yourself is applied at once.

For a single run, `VIGIA_THEME` and `NO_COLOR` still work, and so do `VIGIA_PICTURES` for how pictures are drawn and `VIGIA_UPDATE=off` for the update check. `pictures` and `update` set the same things in the config file. [**Configuration**](https://github.com/breferrari/vigia/blob/main/docs/CONFIG.md) covers them.

---

## 📚 Documentation

| | |
|---|---|
| [Notes to the agent](https://github.com/breferrari/vigia/blob/main/docs/NOTES.md) | Setting up notes, what each state means, other agents |
| [Reading the pane](https://github.com/breferrari/vigia/blob/main/docs/READING.md) | Every signal on screen, highlighting, changes inside a line |
| [Keys and mouse](https://github.com/breferrari/vigia/blob/main/docs/KEYS.md) | Every key and gesture, and the small print |
| [Installing](https://github.com/breferrari/vigia/blob/main/docs/INSTALL.md) | Every install path, checking a download, upgrading on Windows |
| [Configuration](https://github.com/breferrari/vigia/blob/main/docs/CONFIG.md) | The config file, its keys, colour depth, glyphs and themes |
| [Theme](https://github.com/breferrari/vigia/blob/main/docs/THEME.md) | Every colour the pane draws |
| [Built with](https://github.com/breferrari/vigia/blob/main/docs/ARCHITECTURE.md) | The dependencies, what each one does, and the numbers behind the promises |
| [mcs pack](https://github.com/breferrari/vigia/blob/main/docs/TECHPACK.md) | Installing the notes setup with `mcs` |

These pages track `main`. For a released version, browse its tag.

**About the picture at the top.** It is a mockup drawn with `VIGIA_THEME=dark`, not a screenshot, and everything in it draws in the real pane. One difference: the real header shows your worktree's name where the picture says `vigia`.

## ❓ Questions

**Does it change my repository?** No. It writes nothing into the worktree and nothing into `.git`. Your notes live in a directory for this worktree under your state directory.

**Does it need an agent?** No. It is a live diff on its own. An agent is only needed to receive your notes.

**Does it go online?** Once per start, to ask crates.io whether a newer release exists, and once more if you turn Update check on in the `m` menu. `update = off` in the config file or `VIGIA_UPDATE=off` turns it off. Nothing else leaves the machine.

**Does it need git-lfs?** No. The pane never starts `git-lfs`, and it reads an LFS image from the local LFS store.

**Does it work on Windows?** Yes. Use the PowerShell installer above. Windows Terminal 1.22 and later draws pictures sharp.

**Which terminals draw sharp pictures?**

| Pictures | Terminals |
|---|---|
| Sharp | kitty, Ghostty, iTerm2, WezTerm, Rio, foot, Windows Terminal 1.22 and later, xterm with Sixel on |
| Half-blocks | Warp, and everything else, given 24-bit colour |

Inside tmux the picture passes through to the terminal outside it.

## 🗺️ Status

Released, and built in the open, spec first. [`backlog/`](https://github.com/breferrari/vigia/tree/main/backlog) is the live plan, [`SPEC.md`](https://github.com/breferrari/vigia/blob/main/SPEC.md) the contract it is built against, and [`CHANGELOG.md`](https://github.com/breferrari/vigia/blob/main/CHANGELOG.md) every released version.

## 🏷️ The name

*Vigia* is Portuguese: a watchman, a lookout, the one who keeps watch. At sea it also means a porthole, the small round window you look through.

Both readings are the tool. It watches, and it is the window you watch through.

It is also the verb, third person. So `vigia .` reads as a sentence.

## 🤝 Contributing

Issues and pull requests are welcome, and a plain bug report needs two lines: what you expected, what happened. [`CONTRIBUTING.md`](https://github.com/breferrari/vigia/blob/main/CONTRIBUTING.md) has the rest, including the one real ask: `SPEC.md` is read before code. Some things this project will not do, such as staging, committing and rebasing, AI features of its own, git remote operations, or a GUI. [The constitution](https://github.com/breferrari/vigia/blob/main/.specify/memory/constitution.md#non-goals-permanent) lists them.

---

<div align="center">

**MIT** · Built in the open · [SPEC](https://github.com/breferrari/vigia/blob/main/SPEC.md) · [BACKLOG](https://github.com/breferrari/vigia/tree/main/backlog) · [CHANGELOG](https://github.com/breferrari/vigia/blob/main/CHANGELOG.md) · [Issues](https://github.com/breferrari/vigia/issues)

</div>

# Notes to the agent

Point at a line number in the diff and it becomes a pencil `✎`. Click it, type one sentence, press `Enter`.

```
  40 +      self.deadline = Instant::now() + DEBOUNCE;
     ✎ should this reset on every event, or just the first?
```

While you type, the box sits under the line it is about, and every key belongs to it:

![The vigia pane with the note box open under a changed line, titled with the file and line it is about, holding a half-typed sentence, with Enter sends and Esc cancels along its bottom edge.](../assets/frame-note-box.svg)

It goes to the agent in the other pane carrying the file, the line and your words. The answer comes back on a row under yours.

**Code in that answer is drawn as code.** A fenced block loses its fences, keeps its indentation where the pane has to wrap it, and takes the same colours the diff above it takes, from the grammar the fence names or the file the note is pinned to. A word in backticks loses them too. A fence means backticks, three or more, closed by at least as many, so a longer fence holds a shorter one whole; an indented block is left as words, because nothing can tell one from a list item that ran on. A fence naming a language the bundled grammars do not have is left uncoloured rather than coloured as the file it is pinned to, which the agent has just said it is not. What you copy is still what the agent wrote, backticks and all.

That is the whole of it. `vigia` calls no model, summarises nothing and judges nothing. It carries your words, and the agent answers.

## What a note says while it waits

Every note draws under its line with one word for where it stands.

Four notes on one file, each in a different state:

![The vigia pane with one changed file carrying four notes: one whose line has left the diff, drawn under the file's heading and marked gone; one the agent has answered, marked answered with its reply under it; one on the changed line, marked sent; and one whose line was edited under it, marked changed.](../assets/frame-note-states.svg)

| | |
|---|---|
| `sent` | The agent has it and has not looked yet |
| `to send` | Kept until you send it. The agent cannot see it |
| `saved` | Kept, with no agent here to take it. The box says `Enter saves` when there is none |
| `seen` | The agent has read it |
| `answered` | The agent wrote back and left the note open |
| `resolved` | The agent closed it. The notes list shows it until its answer leaves the code |
| `changed` | You edited the line underneath, so the row draws dim |
| `gone` | The line left the diff, and the note moved under the file's heading |
| `adrift` | The whole file left the diff. The footer counts it beside the position as `2 notes · 1 adrift` |

When a session other than the one `auto` picks has the note, its name comes first: `session2 · seen`.

**When the session that has a note ends**, the note says `session1 ended`. `S` then sends it to the session you prompted last. If nobody had read it yet, a session that is alone in the worktree picks it up by itself, when it starts or at its next prompt. A note that was answered stays as it is, because sending it again would remove the answer.

**No state loses a note.** An adrift one is back under its line the moment the file returns. A line's number stays lit while a note is on it, and the file's own row in the list carries `✎` while you are waiting and `↳` once the agent has answered, which is how you find one note in a run of thirty files. `c` hides the note rows without hiding those marks.

**When the agent resolves one**, its answer arrives on a row under the note, holds for a minute, and the note leaves.

**Your notes in one list.** The header counts them, `3 notes ▾`, or `2 to send ▾` while some have not gone out yet. Before you write one it says `notes ▾`. Press `N` or click it to open the list. In a narrow pane it takes the place of `1 changed`. A very narrow one has no room for it, and `N` still works.

![The vigia pane with the notes list open from the header. The first row sends the two notes that wait to the agent named at its right end. Under it are four notes with their file and line, two to send, one seen and one sent, then the settings to show notes in the code and to send each note as it is written.](../assets/frame-notes-list.svg)

| | |
|---|---|
| `Space` or click a note | Go to its line |
| `s` or click its `to send` | Send that one |
| `x` | Remove it |
| `S`, or `Space` on the first row | Send everything that waits, as one message |
| `Tab` or click the agent's name | Choose which session they go to |
| `Clear 3 notes…` | Remove them all. It asks first |

**Before the first note**, the list shows who your next note goes to. Press `Tab` to choose another session, close the list, and click a line number: the note box names the session you chose. The choice is for that one note, and then it is `auto` again. If the session ends first, the footer says so and it is `auto` again. When there is no session at all and Claude Code is not set up, the row says `connect Claude Code`, and `Space` takes you to the setting.

Turning off `Show notes in the code` also takes `notes ▾` out of the header while you have no notes, once you close the list. `N` still opens the list, so you can turn it on again there.

A note is with one session at a time. Send it to another and it moves there, and the first one no longer sees it. The first row says so before you do it: `Send 5 notes, 2 from another agent`. With two or more sessions in the worktree, the note box names the one it sends to: the one you prompted last, or for a note you are editing, the one that has it. `Tab` there picks another. If the note cannot be saved, the footer says why and the box stays open with your text.

**The agent can be in another folder.** Press `N`, then `Tab`: under `Elsewhere` are the sessions running in your other worktrees and other repositories, each with its folder. Pick one and send. It gets the full path of the folder the note is about, and its answer shows in your pane, under the note. `auto` picks one of these only when it started the agent that finished in this worktree last and nobody else works here. If that session is not allowed to edit your folder, it is told to say so in its answer and leave the note open, so you can send it to someone else. A session started before you updated vigia says `needs a new session`: start it again to send to it.

**To write several and send them together**, turn off `Send each note as I write it`, on the last row of that list or on the Notes tab of the config menu. `Enter` then keeps each note as `to send`, and `S` sends them all. Turning it on again sends nothing by itself.

**To take one back**, point at the note's left side. The cell under your pointer becomes `✕`, and clicking it withdraws the note whether or not the agent has answered. Emptying the box and pressing `Enter` does the same. On a note the agent resolved, the same click removes its answer too, before its minute is up. If the agent resolves the note just before you click, the click leaves it alone, so you see the answer.

**Where they live.** One directory per worktree under your own state directory: `$XDG_STATE_HOME/vigia/`, or `~/.local/state/vigia/`, and `%LOCALAPPDATA%\vigia\state\` on Windows. Never inside the worktree and never inside `.git`, because a monitor that wrote where it watches would wake itself.

<a id="setting-it-up"></a>

## Setting it up

**For Claude Code, it is one press.** In the pane, press `m`, open the Notes tab, and press `Space` on `Claude Code`. The four lines under it say what works and what is missing.

![The vigia pane with the config menu open on the Notes tab. The Claude Code row reads ready, and the four lines under it each read yes: the agent can read your notes, a note reaches a running session, open notes are mentioned at each prompt, and notes follow the agent to its worktree.](../assets/frame-claude.svg)

The press adds vigia's MCP server and its hooks, and only what is missing. Both go in your own Claude Code settings rather than in the repository, so one press covers every project you open. It needs `claude` on your `PATH`. A session you start afterwards has everything. One that is already open gets the hooks by itself, and needs a restart for the server.

If a Claude Code plugin supplies the hooks, press it only while an agent is running: vigia cannot see them otherwise, and would add them a second time.

Not using Claude Code? See [Other agents](#other-agents).

<a id="by-hand"></a>

### By hand

The same two pieces, without the press.

**1. Give the agent the server.** `vigia mcp` is an MCP server over stdio:

```sh
claude mcp add --scope user vigia -- vigia mcp
```

`--scope user` writes `~/.claude.json`, which covers **every project you open on this machine** and stays private to you. Claude Code tells the server which project a session is in, so that one registration finds whichever worktree you are watching, and notes are kept per worktree, so a session in another repository sees only the ones you send it.

The agent gets four tools and one resource:

| | |
|---|---|
| `notes` | Lists what is open, each with its line's current number, the line's text and three lines either side, and marks them `seen` |
| `reply` | Writes a line under a note and leaves it unresolved |
| `resolve` | Closes one. Its line is required, because that line is what you watch arrive |
| `worktree` | Says which worktree the agent is working in, when that is not the one its session started in. An agent that a session started adds `agent: true`, which leaves the session where it is |

The resource is `vigia://notes`, and the server announces every change to the store, so an agent that subscribes hears about a note the moment you send it.

**2. Reach the session already running.** With the server alone your note waits until the agent next looks. Seven hooks make it arrive instead, and they go in `~/.claude/settings.json`, which is the same scope as the line above: write them once, and every repository is covered.

```json
{
  "hooks": {
    "SessionStart": [
      { "hooks": [{ "type": "command", "command": "vigia mcp register" }] }
    ],
    "SessionEnd": [
      { "hooks": [{ "type": "command", "command": "vigia mcp register" }] }
    ],
    "UserPromptSubmit": [
      { "hooks": [{ "type": "command", "command": "vigia mcp pending" }] }
    ],
    "CwdChanged": [
      { "hooks": [{ "type": "command", "command": "vigia mcp register" }] }
    ],
    "SubagentStart": [
      { "hooks": [{ "type": "command", "command": "vigia mcp register" }] }
    ],
    "SubagentStop": [
      { "hooks": [{ "type": "command", "command": "vigia mcp register" }] }
    ],
    "PostToolUse": [
      { "hooks": [{ "type": "command", "command": "vigia mcp pending" }] }
    ]
  }
}
```

The last three are for the agents a session starts. See [Agents a session starts](#subagents).

`vigia mcp register` records the session's own socket beside the store when it starts and clears it when it ends. `Enter` then posts the note into that session directly, and a session sitting idle starts a turn on it, so the answer can arrive while you are still looking at the line. The footer says who got it, such as `sent to session1`. When nothing live did, the note is waiting in the store, and the footer says what to do: `saved · start an agent to pick it up`, `saved · prompt your agent to pick it up` when one is there but did not take it, or `saved · press m to connect Claude Code` when part of the setup is missing, and `m` then opens the menu on the row that adds it. With no Claude Code here it says `saved, but no agent got it`. Nothing is written back, so *sent* is the honest word: it says the line went, never that it arrived.

**A session is listed, and gets its notes, in the worktree it works in.** A note pinned in that worktree's pane reaches it. A new one pinned in the worktree it left does not, unless you pick that session under `Elsewhere`. The notes it already has stay with it. A subfolder or another repository does not move it. What moves it depends on how the agent got there:

| The agent | macOS and Linux | Windows |
|---|---|---|
| Enters or leaves a worktree with Claude Code's own worktree tools | Nothing to set up | Needs the extra hook below |
| Runs `cd` into another worktree and stays there | The `CwdChanged` hook | The `CwdChanged` hook |
| Works in a worktree by path and never changes directory | The agent calls `worktree` | The agent calls `worktree` |

Without the hook a row asks for, the session moves at its next prompt. The server tells the agent when to call `worktree`, and to call it again after a session is resumed. What it names holds until the session itself goes to another worktree.

**On Windows, add one more hook** beside the seven above, in the same `PostToolUse` list. `CwdChanged` does not run when the agent enters a worktree, and `vigia` cannot read where another process is there. It has not been tried on Windows yet.

```json
{ "matcher": "EnterWorktree|ExitWorktree", "hooks": [{ "type": "command", "command": "vigia mcp register" }] }
```

<a id="subagents"></a>

**An agent that a session starts gets the notes of its own worktree.** The worktree menu lists the agent there by what it was started to do, such as `↳ Take issue 19`. The note box, the notes list and the footer use the same name. A note you pin there is given to that agent after its next tool call, and only to it. If a session works in that worktree too, the note box offers the session first. The footer says `saved · Take issue 19 gets it at its next step`, because nothing is posted to an agent directly. `Tab` in the note box picks another.

- An agent that has a worktree of its own is listed there from its start.
- Two agents with names that look the same have the start of their id in front, such as `a1b2 Take issue 19`.
- vigia learns the name when the agent starts in the background, or at the agent's first tool call. Until then the menu shows its session's name, and the note box its type and session. It stays that way if Claude Code gives no description.
- Any other agent starts in its session's folder. It is listed in another worktree once it works there: it edits a file, or runs a command that builds, tests, changes files or commits, such as `cd ../repo.1 && cargo build`.
- Reading does not list an agent: opening a file, a search, `ls`, `cat`, `git log` or `git diff`. Nor does `git pull`, `git merge` or `git push`, or a command that works in two worktrees at once. So an agent that only reviews a worktree is missing from the menu there.
- Once listed, it moves when two such calls in a row are in another worktree, so one build elsewhere does not move it. Two in its session's worktree take it off the list.
- vigia cannot tell where a script or a command with a variable works, such as `cd $DIR && make`, and does not read PowerShell commands. Such an agent is listed at its next plain command or edit. An agent that calls `worktree` with `agent: true` is listed there at once.
- An agent that ends with a written answer while a note is unread is given the note first, and goes on. One that ends by handing back a report does not read it, and at times vigia cannot tell which it was. The note then stays unread and goes to its session.
- When an agent has finished, the notes it had are its session's. A new note in that worktree goes to that session, with the agent's name, so the session can resume it or do the work itself.
- An agent that works in the same worktree as its session is not listed. The session gets the notes there.
- An agent stopped by an API error can stay listed until its session ends.
- An agent whose definition sets `maxTurns` does not read a note it gets at the end of its last turn. The note says seen, and the agent stays listed until its session ends.

`PostToolUse` runs `vigia mcp pending` after every tool call. When the call is not an agent's, it stops before reading any file, unless the call starts or stops an agent. This was tried on macOS with Claude Code 2.1.355, and not yet on Windows.

**Upgrading from 1.6.0 or earlier?** The three hooks for agents are new. The `Claude Code` row on the config menu's Notes tab reads `1 to fix` until they are there: press `Space` on it, or run `mcs sync --global` if you use the tech pack. The same press adds what an upgrade from 1.4.0 lacks. On macOS and Linux the new binary is enough for the first row and the last: restart the pane, and start a new agent session so it sees the `worktree` tool. The second row needs the `CwdChanged` hook.

**Is a session already open?** It picks the hooks up by itself, and your notes reach it from its next prompt on. The server is different: only a session you start afterwards has it.

`vigia mcp pending` works without a socket. It puts one line in front of your next prompt saying what your notes are waiting on: a read, a resolve, or you, once the agent has answered one with `reply` and left it with you. Nothing at all when nothing is pending.

<details>
<summary><b>Both steps in one command, if you already use <code>mcs</code></b></summary>

<br>

[`mcs`](https://github.com/mcs-cli/mcs) is a package manager for a Claude Code setup. It is not needed for any of the above and nothing here depends on it. If you already keep your setup that way, `techpack.yaml` at the root of this repository is a pack it can install:

```sh
mcs pack add breferrari/vigia
mcs sync --global
```

**Its `--global` is the scope both steps above already use**, under another name: machine-wide for your user, writing the server into `~/.claude.json` and the hooks into `~/.claude/settings.json`. What it adds is doing both at once, installing the binary with them, and putting back whatever moved when you run `mcs sync` again after an upgrade. `mcs doctor` names anything missing and the command that fixes it.

macOS and Linux only, because the pack installs the binary through Homebrew and its hooks are shell scripts. [`docs/TECHPACK.md`](TECHPACK.md) lists every component and what each one is.

</details>

<details>
<summary><b>Putting the server in the repository instead</b></summary>

<br>

`--scope project` is the one shape here that reaches anybody but you. It writes a `.mcp.json` at the root of the repository, and you commit it, so everyone who clones gets a `vigia` server whether or not they have `vigia` installed:

```json
{
  "mcpServers": {
    "vigia": { "command": "vigia", "args": ["mcp"] }
  }
}
```

Right when the whole team watches its diffs this way, and only then. If it is just you, the user-scoped line above is the one, and it already covers every repository on the machine.

</details>

<details>
<summary><b>The small print on the hooks</b></summary>

<br>

Both commands are safe to install once and forget, which is what makes them worth putting in your user settings at all: outside a repository, with no store, or with nothing open, they do nothing and say nothing, and a hook installed there runs in every project you open.

The socket is Claude Code's own, exported to hooks from v2.1.224, and v2.1.234 on native Windows. Below those the registration finds nothing to record and `Enter` still writes the note to the store, where the server and the `pending` line both reach it.

A user-scoped server is started from your own config directory rather than from the repository, so what tells it where to look is the project Claude Code names for it. That has been dependable since v2.1.238. On anything older it falls back to its working directory, which for a user-scoped server is not your worktree, and `--scope project` is the shape that works there. When the session moves into a linked worktree and the hooks above are installed, the server follows it there on its next call. It finds the session by an id Claude Code puts in its environment, which is observed rather than documented, and without that id it stays on the project.

`vigia` is not the session's child and nothing comes back down the socket, so whether the session acted on your note, held it behind a permission prompt or dropped it is not something the pane can tell you. And a note whose line has been removed from the diff arrives carrying its anchor alone, since there is no line left to quote.

</details>

## How fast a note leaves

Measured 2026-10-20 on an Apple M1 Max, macOS 27.0.1, with a release build of `main` at ccdce3f. A script started the binary in a pseudo-terminal at 100 by 90 cells, on a scratch repository with one changed file. A listening Unix socket was registered through `vigia mcp register`, fed a `SessionStart` payload on stdin and the socket and token in its environment, the way the Claude Code hook runs it. For each note the script clicked a line number with an SGR mouse report, typed a sentence, and took the time just before writing `Enter`. It took the time again when the second line, the note's frame, arrived on the socket.

Two runs of 16 notes each, since a pane that size fits 16 note boxes. Over the 32: 0.98 ms at the fastest, 3.40 ms at the median, 12.01 ms at the 90th percentile and 20.64 ms at the slowest.

That is the part `vigia` controls: the store write, the post on its own thread and the socket write. What the agent does after the line arrives is not measured here.

<a id="other-agents"></a>

## Other agents

The server and `pending` work with any agent. The live push does not.

- **The server is plain MCP over stdio**, so any client can run it. For Codex: `codex mcp add vigia -- vigia mcp`. Claude Code tells the server which project it is in. Other clients do not, so the server serves the worktree it was started in. If your agent starts somewhere else, set the client's `cwd` for the server to the worktree. The server names the worktree in its handshake, so the agent can see which one it has.
- **`vigia mcp pending` needs nothing from its hook**, so any prompt hook that passes a command's output to the model can run it. Codex's `UserPromptSubmit` hook is one.
- **`vigia mcp register` is Claude Code's alone.** It records a socket that only Claude Code opens. Under any other agent a note waits in the store until the agent next calls `notes`, and the footer says `saved, but no agent got it`.

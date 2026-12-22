# The tech pack

`techpack.yaml` at the root of this repository packages what [Notes to the agent](NOTES.md#by-hand) sets up by hand, so that [`mcs`](https://github.com/mcs-cli/mcs) installs and maintains it instead: the server from **Give the agent the server**, and the seven hooks from **Reach the session already running**.

**macOS and Linux.** `mcs` installs the binary through Homebrew and the hooks are shell scripts, so this route does not reach Windows even though `vigia` itself is a tier-1 target there. On Windows, [the press in the pane](NOTES.md#setting-it-up) does the same.

## Installing

```sh
mcs pack add breferrari/vigia
mcs sync --global
```

`--global` is the scope [Notes to the agent](NOTES.md#by-hand) uses: it registers the server for your user and installs the hooks under `~/.claude/`, so every repository you open is covered.

## What it installs

| Component | What it is |
|---|---|
| `vigia.vigia-cli` | `brew install breferrari/tap/vigia` |
| `vigia.notes-server` | The `vigia mcp` stdio server, registered as `vigia` |
| `vigia.hook-register-start`, `-end` | `vigia mcp register`, on `SessionStart` and `SessionEnd` |
| `vigia.hook-register-cwd` | `vigia mcp register`, on `CwdChanged`, `SubagentStart` and `SubagentStop`, and `vigia mcp pending`, on `PostToolUse` |
| `vigia.hook-pending` | `vigia mcp pending`, on `UserPromptSubmit` |
| `vigia.notes` | A `CLAUDE.local.md` section on what a resolved note is held to |

The pack is useful with only the server. You can select `hook-pending` under `mcs sync --customize`. You cannot select the three register hooks, because they are one mechanism split across the events of a session and its agents: a session that records its socket and never clears it leaves a stale one behind, and one that changes directory stays listed where it was until its next prompt. The hooks install as scripts under `.claude/hooks/vigia/` and not as the bare commands [Notes to the agent](NOTES.md#by-hand) shows. `hook-register-cwd` runs the scripts from `~/.claude/`, so it needs the `--global` sync above, and its `PostToolUse` line needs `hook-pending`. `mcs pack remove` leaves its four lines in `~/.claude/settings.json`: they then do nothing, and you can delete them. A script is what mcs registers, and it lets every path exit clean: a machine without `vigia` gets a session that starts normally and says nothing. `mcs doctor` reports what is missing and the command that fixes it, and `mcs pack validate .` checks the manifest after an edit.

## Links

- [MCS CLI](https://github.com/mcs-cli/mcs)
- [Tech pack schema](https://github.com/mcs-cli/mcs/blob/main/docs/techpack-schema.md)

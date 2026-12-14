vigia 1.3.1 lets a config or theme file written by a newer version open in an older one. A key or a value this version does not know is skipped, and the rest of the file still applies, so moving between versions no longer stops the pane from starting.

It also keeps the pane up when a file or folder cannot be read. A tracked file the pane cannot read lists as changed, and a folder it cannot read is named in an alert, as git warns of it. Notes pinned in a linked worktree now reach the agent session working there.

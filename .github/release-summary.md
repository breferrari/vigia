vigia 1.3.1 starts when its config or theme file was written by a newer version. A key or a value it does not know is skipped, and the rest of the file still applies. Versions before 1.3.1 still refuse such a file, so update every install that shares the file.

It also keeps the pane up when a file or folder cannot be read. A tracked file the pane cannot read lists as changed, and a folder it cannot read is named in an alert, as git warns of it. Notes pinned in a linked worktree now reach the agent session working there.

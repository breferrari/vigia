#!/bin/bash
# Puts one line in front of the reader's next prompt saying what their notes are
# waiting on. Stdout is that line, so it is left alone: anything written here
# reaches the prompt. After a tool call it gives an agent that the session
# started the notes of its worktree, on the same terms.
set -uo pipefail
trap 'exit 0' ERR

# Runs before every prompt and after every tool call, so the quiet paths matter most. With no vigia, no
# worktree or nothing pending, it prints nothing and costs next to nothing.
command -v vigia >/dev/null 2>&1 || exit 0

vigia mcp pending || exit 0

---
id: VIGIA-28
title: Keep a note with its agent in rare races
status: To Do
assignee: []
created_date: '2026-12-24T17:14:39Z'
labels:
  - bug
milestone: m-1
dependencies: []
references:
  - https://github.com/breferrari/vigia/issues/1028
type: bug
ordinal: 28000
workflow_history:
  - at: '2026-12-24T17:14:40Z'
    status: To Do
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Five rare cases where a note can show the wrong state or go to another agent, and one where the note box says the wrong thing. No note is deleted in any of them, and each needs a coincidence. They were accepted for 1.5.0. All six come from reading the code; none has been reproduced.

1. **One session open in two terminals.** Session A runs in terminal 1 and is resumed in terminal 2, which keeps its id. Terminal 2 exits and its end hook removes A's only registration, though terminal 1 still runs it. If another agent is alone in the worktree and gets a prompt before terminal 1 does, it takes A's unread notes. The pane then shows the new agent's name. Terminal 1's next prompt registers A again.
2. **An end hook stopped at its time limit.** Claude Code gives `SessionEnd` hooks 1.5 seconds. In the worst case the hook spends 1.4 of them asking sockets and waiting for the lock. That needs a session registered on a dead terminal's socket, an old leftover mark, a wait for the lock and a change during that wait. If it is stopped before it writes its mark, neither the next start nor a prompt can link the two sessions. The note stays with the old session, which reads `ended` once a sweep removes its registration, and it can be sent again.
3. **A suspended terminal on Linux.** A connect to a unix socket whose queue is full blocks there, so `post::probe` can wait on a suspended session for longer than the hook's limit.
4. **A `/clear` between reading the agents and drawing.** The pane reads the notes after it read the agents. A session that started in between is in neither list, so its note can be marked `ended`, and an `S` waiting for that read can move it to another agent.
5. **A note read between reading the agents and drawing.** An ended agent is resumed and reads its note in that gap. The note is marked `ended` again until the agents are read next, and a waiting `S` can move it.
6. **A box on a note whose agent has ended.** With no other agent in the worktree, the box says `Enter sends`, but Enter saves the note for the next agent. The note is safe. The box needs to say `Enter saves`, and its title should not name the ended agent as the one it goes to.

For 4 and 5, reading the registered sessions again just before a note is marked or moved would close most of the gap.

Found by review on #1021, #1023 and #1029.

**From the roadmap** (Phase 12 — correct at the edges): Keep a note with its agent in rare races. **Found by review on #1021 and #1023**. Cases 4, 5 and 6 are fixed; 1, 2 and 3 are left (marked in progress)

**Comments on the issue**

*2026-12-15, breferrari:*

Cases 4, 5 and 6 are reproduced by tests and fixed in a pull request that follows. The other three stay open, and this is why.

**1. One session open in two terminals.** It can be reproduced, but it is not worth its cost for now. The first terminal registers again at its next prompt, no note is lost, and the fix adds work to the end hook, which has 1.5 seconds. Only one order has the problem: when the first terminal ends, the second already keeps its registration.

The plan, if it is taken later:

- When a session registers on a new socket while its old one is live, keep the old registration in a file beside the new one.
- When the second terminal ends, put the old one back if its socket is still live. Otherwise clear as today.
- The sweep also removes the new file.
- It costs one more file for such a session, and one more socket check in the end hook.

**2. An end hook stopped at its time limit.** Not reproduced. It needs the hook to be stopped at one exact point, after a slow socket check, an old mark and a wait for the lock.

**3. A suspended terminal on Linux.** Not reproduced. It needs a Linux machine, where connecting to a socket with a full queue waits. The standard library has no time limit for that connect, so a fix needs either a thread that is given up on or a direct system call.

*2026-12-23, breferrari:*

Plan (pre-approved by the reader for this run)

Cases 4, 5 and 6 only, in #1040. Cases 1, 2 and 3 stay open, for the reasons above.

- Rebase the branch on `main`, which has had subagents in the note box since #1049. Prove on `main` that the cases are still there by running the branch's tests on `main`'s code.
- An agent in another worktree that was killed counts as ended for the note box (decided on #1040). The watching thread already asks each socket, so it hands the answer on. The notes list keeps going by the registration, so no note moves on a failed connect alone.
- An agent that a session started has no socket. It has ended when it has finished or when its session has ended or was killed. A running one never reads as ended because nothing answers for it.
- When another pane moves the note, the open box names the agent it moved to.
- A failed read is not an answer. It is made again three times, and reads made for other reasons do not use those up. After that it is made again when the pane draws, at most every three seconds. An idle pane reads nothing.

Tests: `killed_elsewhere_silent`, `failed_read_made_again` and `failed_reads_bounded` in `crates/vigia-core/tests/others.rs`; `box_agent_killed`, `box_last_agent_killed`, `box_agent_beside` and `box_names_moved_agent` in `crates/vigia/tests/switch.rs`; and those already on the branch.
<!-- SECTION:DESCRIPTION:END -->

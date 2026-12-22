# Keys and mouse

`?` draws every gesture over the pane, keyboard and mouse side by side:

![The vigia pane with the gestures sheet open over it: every key in one column and every mouse gesture in the next, each beside what it does.](../assets/frame-sheet.svg)

**Keys**

| | |
|---|---|
| `j` `k` `↑` `↓` | scroll a row |
| `Space` `PgDn` `PgUp` | page |
| `d` `u` | half a page |
| `g` `G` | first / last file |
| `n` `p` `→` `←` | next / previous file |
| `1` to `6` | jump to that list row |
| `J` `K` | scroll the pinned list |
| `f` | follow the newest change, or stop |
| `r` | list beside the diff, or above it |
| `s` | one file, or the whole diff |
| `o` | the file list alone, no diff |
| `a` | show or hide staged changes |
| `b` | stand at the branch point, or come back to the live tree |
| `B` | everywhere else it can stand |
| `W` | the repository's other worktrees |
| `-` | back to the worktree you came from |
| `O` | that commit alone, or everything since it, that commit included |
| `w` | wrap a long line onto the row below, or clip it |
| `c` | show or hide note rows |
| `N` | your notes: send, clear, or go to one |
| `S` | send the notes that wait |
| `Enter` `Esc` | in a box: send, or cancel |
| `m` `Esc` | the config menu |
| `?` `Esc` | all of this, on screen |
| `q` | quit, after asking; `q` again quits at once |
| `Ctrl+C` | quit |

**Mouse**

| | |
|---|---|
| wheel | scroll what you point at |
| drag a bar | move that region |
| click a track | send it there |
| click `▲` `▼` | one row, and repeats held |
| click a file | jump the diff to it |
| click the position | everywhere it can stand |
| click name or count | the worktree menu, or your notes |
| drag the diff | copy those rows |
| click a line number | open a note there |
| click a note's side | take that note back |
| click `✕` | close the sheet |
| just point | it marks itself |
| `Shift`+drag | your terminal selects text |

**`B` opens the history menu**, and so does a click on `current` in the header. Pick a commit, press `Tab` to choose between everything since it, that commit included, and that commit alone, then `Space` to show it:

![The vigia pane with the history menu open from the header. The first row is what is not committed yet, then four commits with their age, id, subject, file count and line counts, then the point where the branch began. The cursor is on the second commit, with its three files listed under it. A bar down the left runs from now to that commit, and the line at the bottom says whether to show everything since it, as here, or only that commit.](../assets/frame-history.svg)

**`W` opens the worktree menu**, and so does a click on the name in the header. It lists the repository's other worktrees, with any agent in them and how recently each was written. The marks after a branch say how far it is from its upstream, as in the header: `⇡2` has two commits not pushed, `⇣1` is missing one. `Space` moves the pane to the one under the cursor, and `-` brings it back:

![The vigia pane with the worktree menu open from the header. It lists four worktrees with the agent in three of them, how recently each was written, its commits and its line counts. Marks after three of the branches say how far each is from its upstream. The cursor is on wrap, where an agent is writing now, with its three changed files listed under it.](../assets/frame-worktrees.svg)

**`m` opens the config menu**: every on/off setting, the picture protocol, the update check and the Claude Code setup, with `↑` `↓` to move and `Space` to change. Every change is saved to the config file at once, `Clean up config` removes lines this version does not use, and `Reset to defaults` puts every row back. **`?` draws every gesture on this page**, a page at a time where the pane is small. Both draw over rows that are already there, and `Esc` puts either away.

<details>
<summary><b>The small print on the keys</b></summary>

<br>

`Esc` only closes what is open and never quits. `Ctrl+D` quits like `Ctrl+C`, and `Home` / `End` are aliases for `g` / `G`, `Shift+↑` / `Shift+↓` for `J` / `K`.

**`Ctrl+L` draws the pane again, pictures included.** Press it after you reattach tmux from another terminal, where the pictures would otherwise stay blank.

**`Shift`+drag selects text because your terminal does it, not because `vigia` does.** The pane holds the mouse so the wheel and the scrollbars work, and every terminal keeps a modifier that hands selection back for as long as you hold it: `Shift` on xterm, GNOME Terminal, Konsole, Windows Terminal, kitty and WezTerm, and **`Option`** on iTerm2, checked by hand on Windows Terminal. You get the terminal's own highlight and the terminal's own clipboard, which means it works over SSH and inside tmux. What it copies is what is on screen, so a path the pane had to shorten is copied short.

**Dragging the diff is for that case.** It sends the rows rather than the cells, so a line the pane clipped arrives whole, a line `w` wrapped arrives as one line, and a file heading arrives as its path however short the pane drew it. Let go and it is sent, and the footer says what went. Your terminal has to allow it: the escape it uses is off by default in a few of them, there is no reply to read, and so nothing can promise it arrived.

The digits count **rows on screen**, not files in the repository: `3` is the third row the list is drawing, so it means a different file once you have scrolled the list with `J`. A digit naming a row that is not drawn does nothing at all, and neither does `n` at the last changed file or `p` at the first.

It shows the working tree against the **index**, untracked files included, and it follows whatever changed last until you scroll away. With nothing to show it says so, and says where the work went if it went to the index.

</details>

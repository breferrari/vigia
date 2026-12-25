# Changelog

Every released version of `vigia`, newest first. The date is the day the release was cut.

Each version lists the pull requests labelled `release`, one line each: what the pane shows or does, a key or gesture, a theme, installation, or the MCP tools. Internal work such as CI, tests and documentation is not listed.

## [1.12.0] - 2026-12-25

- A large file that was moved and edited still shows as a rename after you switch to another worktree and back.
- On Windows, vigia answers sooner while thousands of new files are in the diff.
- Nothing changes in use. The tests can now drive the whole pane.
- A test's list of source files is the right length again. Nothing the program does changes.
- The code that reads pictures, notes and terminal replies is now tested with generated input.
- `vigia-core`, the crate vigia is built on, now says that it has no stable API, and it exports fewer items.
- `Shift+Esc` now closes the history list, as `Esc` does. For users of the library, `Chrome` and `Regions` hold the open overlay in one `overlay` field.
- The build now refuses `unsafe` code outside the few functions that call the operating system or map a font file.
- The source of the event loop is split into modules. Nothing the program does changes.
- A very large grey, RGB or 16-bit picture no longer takes a gigabyte of memory to draw. It shows its size line instead.

## [1.11.0] - 2026-12-25

- You can choose the agent before you write a note, also when notes are kept to send.
- The notice shipped with the grammars lists new hashes for four grammar files whose header comment changed. No grammar changed.
- Source comments and crate manifests cite the spec by section, now that it is split into files. Nothing the program does changes.

## [1.10.0] - 2026-12-24

- Pressing Esc with a click, a mouse move, an arrow or a paste no longer presses other keys on macOS and Linux.
- An SVG of wide strokes at a tiny scale draws smaller, and no longer holds up other pictures.
- A note for an agent that was resumed, or that another hook ended, is no longer marked seen when the agent did not read it.
- A click on a line number opens the note box also when the pane changes during the click.
- An SVG of many large shapes draws smaller, and no longer holds up other pictures.
- The header shows `notes ▾` before you have written a note. It opens the notes list, where you can choose who your next note goes to before you write it.
- A note that an agent did not read before it handed back its report now goes to its session instead of being marked seen.
- A changed SVG whose patterns or masks multiply no longer holds up other pictures.
- The worktree menu, the note box and the notes list call each agent by what it was started to do, such as `Take issue 19`, instead of only by its session.
- The pane no longer stalls when a very large file is written again at the same length.
- A changed SVG nested very deep no longer ends the pane.
- The pane no longer stalls when thousands of changed files are all written again.
- An agent's answer to a note shows again after the notes folder was deleted and made again, and the footer says so once if the pane can no longer hear of the notes.
- A diff with thousands of changed files is drawn at once, and its line total and scrollbar follow when every file is counted.
- Deleting a worktree's folder and making it again no longer leaves the pane on the old one: it follows the new folder, and says `not watching` while it cannot.
- Deleting the folder of a worktree opened from the menu takes the pane back to the worktree it was launched in.
- Jumping into the middle of a large file shows its text at once instead of freezing the pane while the colours are worked out.
- vigia answers sooner while thousands of edited files are in the diff.
- A changed image shows its picture as soon as you scroll to it, instead of leaving a blank space while it is built.
- Changed SVGs draw more accurately, including filters, markers, masks, gradients and text alignment, and ones with many filters draw sharper.

## [1.9.0] - 2026-12-23

- An agent that has given its report is no longer listed as working, and new notes no longer go to it.
- A note box says `Enter saves` when the note's agent has ended and no other is there.

## [1.8.0] - 2026-12-23

- With long lines wrapped, scrolling moves one row at a time and the scrollbar's thumb keeps its length.
- The worktree menu shows an agent in the worktree it works in, also when it gets there by path, and the notes pinned there reach it.
- Files moved and edited together show as renames sooner, most of all on Windows, where 100 files could take about 10 seconds.
- Scrolling up into a large changed file no longer flashes the wrong part of it.
- A worktree added while the worktree menu is open always shows its own marks and counts.
- After an agent moves or regenerates many files, the pane redraws several times faster while those files are unstaged.
- `Ctrl+L` redraws at once, even when the terminal is behind.
- The pane keeps answering while many files change at once, as when a formatter runs. A file still to be read again is drawn dim until its new diff is ready.
- On Windows, `vigia mcp` keeps announcing notes and moves after a folder it follows is removed and made again.
- After an agent moves a large folder, the pane redraws faster until the move is staged or committed.
- The first draw is faster with many edited files when git-lfs is installed.
- A slow picture, such as a large PDF page, no longer holds up the pictures around it: each one appears as soon as it is ready.
- The pane keeps answering while an agent rewrites a large file. The file is drawn dim, with `…` in place of its line counts, until its new diff is ready.
- Removing a worktree while the pane shows it, or while the worktree menu counts it, no longer closes vigia.
- The pane no longer offers to send a note to a Claude Code session whose notes server has ended.
- The worktree menu and the history list count commits right when commit dates are out of order.
- Pressing `b` no longer freezes the pane in a large repository.

## [1.7.0] - 2026-12-23

- The worktree menu shows how many commits each branch is ahead of and behind its upstream, as `⇡2` and `⇣1`.
- The header shows how many commits your branch is ahead of and behind its upstream, as `⇡2` and `⇣1`.
- Agents that a Claude Code session starts in their own worktrees show in the worktree menu, and get the notes you pin there. To turn it on after an upgrade, press `m`, open the Notes tab and press `Space` on the `Claude Code` row.

## [1.6.0] - 2026-12-15

- In the history menu, `since` a commit now includes that commit's own changes.
- The notes list shows a note the agent resolved until its answer leaves the code, instead of saying there are no notes.
- Clicking the `✕` on a note the agent resolved removes the note and its answer.
- q asks before it quits, and Esc only closes what is open.

## [1.5.0] - 2026-12-15

vigia 1.5.0 gives your notes a list. Press `N`, or click the notes' count in the header, to see every note, go to one, send it, choose which Claude Code session gets it, or clear them all. A note you sent now reads `sent` instead of `open`.

Each note goes to one Claude Code session, the one you prompted last unless you pick another. To write several notes first and send them together, turn off `Send each note as I write it` in the list or in the config menu.

After upgrading, start new Claude Code sessions, so they run the new version. Then press `m` and open the Notes tab: it shows whether Claude Code is set up for your notes, and `Space` adds what is missing.

- The notes list shows which notes another agent has answered, and the note box says `Enter saves` when no agent is there to take the note.
- The notes list shows when the agent a note went to has ended. Send gives the note to another agent, and an agent alone in the worktree picks up one nobody read.
- After upgrading from 1.4.0, the Claude Code row on the Notes tab can read `1 to fix`. Press `Space` on it once: it adds the hook that lets your notes follow an agent that uses `cd` to enter another worktree. Start new agent sessions after the upgrade too, so they run the new version.
- An agent keeps the notes you sent it when you clear its conversation.
- Notes you send together reach Claude Code as one message, in file and line order.
- Send a note to a Claude Code session working in another folder: press `N`, then `Tab`, and pick it under `Elsewhere`. Its answer shows in your pane.
- The note box sends to one Claude Code session: the one you prompted last, or the one that already has the note you are editing. `Tab` picks another.
- Turn off `Send each note as I write it` to write several notes and send them to Claude Code together.
- Notes go to the Claude Code session you last typed in, and one press of S sends them.
- An agent sees only the notes sent to it. Start new agent sessions after upgrading: one already open shows every note until then.
- After a note, the footer says which agent got it, or what to do when none did.
- A Claude Code session that was already open when you added the hooks gets your notes from its next prompt on.
- The config menu's Notes tab shows whether Claude Code is set up for your notes, and one press adds what is missing.
- The config menu and the `?` sheet draw their title on a plain line, and the worktree menu's edge no longer leaves a gap after the arrow.
- Opening the history menu no longer freezes the pane in a large repository.
- On Linux, a worktree added while the list is being re-read no longer goes missing.
- On Windows, the worktree menu no longer keeps an old commit count after an agent commits in another worktree.
- The history menu opens with all of the branch's commits that fit, not just the newest one.

## [1.4.1] - 2026-12-15

- A Claude Code session now shows, and gets its notes, in the worktree it is working in: entering or leaving a worktree moves it with no new hook on macOS and Linux, and an agent working in a worktree by path can say so with the new worktree tool.
- The mouse wheel moves through the rows of the history, worktree and config menus.

## [1.4.0] - 2026-12-15

- With several Claude Code sessions in one worktree, the note box says which one a note goes to, and Tab picks another or all of them.
- The history menu marks commits made since it was last closed, and its branch point row says how many commits main has moved ahead.
- Each commit in the history menu shows how many files it changed and how many lines, and the commit under the cursor lists its files.
- - opens the worktree the pane was in before, and the worktree menu tags it previous.
- A worktree added while the pane missed it now shows in the worktree menu within a few seconds, and W pressed before any worktree was listed opens the menu once one is found.
- B drops a history menu from the position token: now on top, the branch's commits, and where the branch began at the bottom, with a rail showing what the diff holds.
- When the worktree the pane opened is removed, the pane goes back to the one it was launched in.
- The worktree menu no longer leaves the file list empty, or shows another worktree's files, when the cursor moves while the menu is counting the worktrees.
- Space, Enter or a click on a worktree in the worktree menu opens it in the pane.
- The worktree menu folds worktrees with nothing changed into one line that opens.
- The worktree menu lists the changed files of the worktree under the cursor.
- The worktree menu shows how many commits each worktree is ahead and how many lines it has changed.
- The worktree menu shows each worktree's agent sessions, and a session that starts while it is open appears in it.
- The worktree menu lists every worktree with its branch and how recently it was written.
- W, or a click on the worktree's name, opens a menu of the repository's other worktrees.
- A session that ended without cleaning up no longer stays a target for notes: the next session start in that worktree removes it, and that start can take about a second longer.
- The header shows a small pulse when another worktree of the same repository is being written.
- A worktree name with control characters in it shows them as dots in the header, and is marked as cut only when something drawn was lost.
- The settings menu has a Clean up config row that removes lines this version does not use, such as newer keys and typos.
- When a .gitattributes file inside a folder cannot be read, the pane leaves out that folder and lists the rest, and says which folder is left out.
- The m menu's Protocol row says which way of drawing pictures automatic chose.
- The positions list no longer drops commits from merged branches when it loads more history, starts again from the top when HEAD moves other than by new commits on the branch, and reopens at the top after closing, rather than where it was left, unless the pane stands on one of its commits.
- The sparkline's glyph style can be chosen in the config file and in the m menu's Look tab.
- On Linux, a folder that could not be read when the pane started is followed once it can be read.
- An empty stretch of a sparkline draws as a low bar instead of an underscore.
- An ignore or attributes file the pane cannot read is now named in an alert.
- On Linux, a folder in the worktree that cannot be read no longer stops the pane from following changes everywhere else.

## [1.3.1] - 2026-12-14

vigia 1.3.1 starts when its config or theme file was written by a newer version. A key or a value it does not know is skipped, and the rest of the file still applies. Versions before 1.3.1 still refuse such a file, so update every install that shares the file.

It also keeps the pane up when a file or folder cannot be read. A tracked file the pane cannot read lists as changed, and a folder it cannot read is named in an alert, as git warns of it. Notes pinned in a linked worktree now reach the agent session working there.

- A theme file written for a newer version no longer stops vigia from starting.
- A config file saved by a newer version no longer stops vigia from starting.
- A tracked file the pane cannot read, or one another program holds open on Windows, now lists as changed instead of emptying the pane.
- A folder the pane cannot read is named in an alert, as git warns of it.
- After a move into a worktree, the agent can resolve and reply to the notes pinned there.
- A note pinned in a worktree's pane reaches the session working in that worktree.

## [1.3.0] - 2026-12-13

vigia 1.3.0 adds how pictures are drawn and the update check to the `m` menu, and keeps the menu and the config file in step. The menu groups its settings under five tabs and saves each change as you make it, and an edit you save to the file yourself is applied at once.

The pane also agrees with git in more places, and stays up where it used to go blank. A moved and edited file pairs with the file git would choose, a file that git shows as binary under a diff attribute shows as binary, and a file whose name is not valid UTF-8 shows its own diff. A folder that cannot be entered no longer empties the pane, and a file rewritten with its modification time kept is diffed again.

Building vigia from source now needs Rust 1.100 or newer.

- The config menu groups its settings under five tabs, and arrows step a setting's value.
- The config menu saves every change to the config file at once, and the picture protocol and update check rows are kept there too.
- An edit you save to the config file while vigia is open is applied at once, the `hide` pattern included.
- An alert shown while another message is on the footer is no longer lost, and a key press is still answered at once.
- A moved and edited file now pairs with the file git would choose, in the live view and in a single commit.
- A folder that cannot be entered no longer empties the pane; everything outside it still shows, and an alert names the folder.
- On Windows, a file rewritten with its modification time put back is diffed again.
- On Windows, an untracked file whose name is not valid UTF-16 no longer crashes the pane; its tracked changes still show, and an alert says untracked files are not listed.
- Changed PDF pages draw with hayro 0.10's rendering fixes.
- A changed file whose name is not valid UTF-8 now shows its own diff instead of every line removed.
- On Linux and macOS, a file rewritten by a tool that keeps its modification time (cp -p, rsync -t, touch -r) now shows its new diff instead of the old one.
- A file under a diff driver that sets no binary option, such as diff=python or a name with no config, now shows as binary when its bytes are, as git shows it.
- A binary file moved onto a path whose .gitattributes sets diff now shows as binary, as git shows it, and a file whose old path sets diff no longer turns binary when it moves.
- The staged count beside an empty pane no longer shows a folder of moved, edited images as twice its size.
- A path re-added with `git add -N` shows as a staged deletion, as git shows it.
- A file that only a symlinked .gitignore ignores is listed, since git does not follow that link.
- After an agent deletes or moves many files at once, the pane settles in a couple of redraws instead of one per few dozen files.
- An idle pane no longer redraws every two seconds after more than 32 files are deleted whose old contents the repository cannot read.
- Highlights COBOL, CUE, Caddyfile and JCL, and colours async and await in Rust as keywords.
- When an agent moves or regenerates many files at once, the pane no longer redraws slowly for a minute or more afterwards.
- A file renamed from a path marked -diff in .gitattributes now shows as binary, as git shows it.
- On macOS and Linux, a paste into the pane no longer runs as commands, and a paste into a note goes in whole, line breaks included.
- Building vigia from source now needs Rust 1.100 or newer.
- Updates the JSON library behind the agent connection and the update check past three reported security issues (RUSTSEC-2026-0649, -0650, -0659).

## [1.2.3] - 2026-10-26

- An agent asks you in its own session, and only when a note is unclear. It no longer asks under the note, where you cannot answer.

## [1.2.2] - 2026-10-21

- The scrollbar's thumb keeps one length while you scroll over pictures.

## [1.2.1] - 2026-10-21

- Pictures draw at their true size, shrink to fit a narrow pane instead of disappearing, and are sharp on a Retina Mac whose terminal does not report its cell size.

## [1.2.0] - 2026-10-21

vigia 1.2.0 shows pictures. A changed image appears as its old and new versions side by side, with the changed pixels marked: PNG, JPEG, GIF, WebP, SVG, and the first changed page of a PDF. It uses the terminal's image protocol where there is one (Kitty graphics, Sixel, iTerm2) and coloured half blocks where there isn't. Every build draws them, `cargo install vigia` included.

Pictures stay out of the way. They go to the terminal between frames, so scrolling and typing stay responsive while a large one is still arriving. Ctrl+L redraws the pane and sends its pictures again, and a font zoom redraws them at the new size. The mask colour has its own theme key, `picture_changed`.

Moved files read the way git reads them. A file that was moved and edited shows as a rename when git would call it one, text included, and a move of a few hundred similar files keeps every rename. An image moved and changed shows as a rename with both pictures, and a Git LFS file moved without an edit shows as a rename too. An LFS image redraws when its object arrives.

Markdown files with fenced code blocks highlight up to twelve times faster. The release archives are attested, and each binary carries its crate list. Building from source needs Rust 1.99 or newer.

Known limits: inside herdr, scrolling over pictures can still stutter briefly, because herdr redraws every picture on each frame. Ghostty 1.3 receives pictures uncompressed, because its decoder crashes on some compressed streams; this lifts when a Ghostty release ships its new decoder.

- A changed PDF now shows the first page that changed, old and new side by side with the changed pixels marked, in every build, `cargo install vigia` included.
- Pictures in a terminal with Kitty graphics keep arriving while a key is held, without holding the key back.
- vigia no longer crashes Ghostty 1.3.1 when it shows pictures.
- Ghostty 1.3 and earlier is sent pictures uncompressed.
- vigia no longer crashes Ghostty 1.3.1 when it shows pictures.
- Ghostty 1.3 and earlier is sent pictures uncompressed.
- A move of up to a few hundred similar files now shows every file as a rename.
- An LFS file moved without an edit now shows as a rename.
- An LFS image's first object arriving in a repository now redraws it, where on Linux it could wait for the next change.
- A text file that was moved and partly reordered now shows as a rename, as git shows it.
- Scrolling over pictures in a terminal with Kitty graphics no longer waits for a picture's upload, which goes out between frames.
- A renamed image or binary file now keeps showing as a rename however long the pane has been open.
- Photographs sent to a terminal with Kitty graphics skip a compression pass that saved little.
- Markdown files with fenced code blocks highlight up to twelve times faster.
- The pane keeps answering keys while the terminal is slow to draw, and quitting no longer waits for a terminal that has stopped reading.
- Updates the TLS certificate checks behind the update check, dropping certificate authorities that are no longer trusted.
- Scrolling back over pictures in kitty, Ghostty and other Kitty-graphics terminals no longer sends them again, and they are sent compressed where the terminal supports it, so scrolling over pictures no longer stalls.
- Themes can set the colour of a picture's changed pixels with `picture_changed`; by default it is unchanged.
- Each release archive now carries a GitHub build attestation, and each binary embeds the list of crates it was built from.
- Updates a cache library the screen uses, past a reported memory-safety bug (RUSTSEC-2026-0253).
- With a picture on screen, the scrollbar's thumb is the right length.
- Updates the TLS library behind the update check to a version without known security advisories.
- An image stored with Git LFS redraws when `git lfs fetch` brings its content, with no edit to the file.
- After a font zoom or a move to another screen, pictures are drawn again at the new size.
- Ctrl+L redraws the pane, and after a tmux reattach it sends the pictures again.
- An image renamed and edited now shows as a rename, with its old and new pictures, where it showed as a deletion and an addition.
- A repository using Git LFS lists its changes even when git-lfs is not installed, and the pane never starts git-lfs.
- Scrolling moves through a picture or a long note one row at a time.
- A changed SVG now shows its old and new pictures side by side, with the changed pixels marked, in place of its text diff.
- A malformed image that crashes its decoder no longer closes the pane; its line says the image could not be decoded.
- On macOS, vigia no longer waits for a keypress at startup in a terminal that does not report its background colour.
- In terminals with Kitty graphics, Sixel or iTerm2 images, a changed image now draws at full resolution, at any colour depth.
- A changed image now shows its old and new pictures side by side, with the changed pixels marked, in terminals with 24-bit colour.
- A changed PNG, JPEG, GIF or WebP now shows its format, dimensions and file size instead of the word binary, including images stored with Git LFS.
- A changed BMP, ICO, TIFF, QOI or TGA image also shows its format, dimensions and file size instead of the word binary.
- Building vigia from source now needs Rust 1.99 or newer.

## [1.1.0] - 2026-10-01

- An answer the agent quotes as code no longer freezes the pane for the length of the block when it arrives.
- Each file's heat strip is projected once per change instead of on every frame.

## [1.0.1] - 2026-09-30

- An edit to .git/info/exclude or to the core.excludesFile target now changes which files wake the pane without a restart.
- After a write to more than 256 files at once, the pane shows activity on the most recent of them, and the same ones every time.
- A path that core.excludesFile stops ignoring now wakes the pane without a restart.
- Changing core.autocrlf while the pane is open now updates the file list, not just the diffs.
- Read a path an unrun driver cleans as binary
- Wake on config writes and follow them in every frame

## [1.0.0] - 2026-09-30

- Follow config and info/attributes changes in a running pane
- Raise the heat strip to 48 slices on wide panes
- Sample a short file's heat at each slice's middle
- Stop reading a file once its first window says binary
- Read WT_SESSION in WSL too, outside a multiplexer
- Let .gitattributes decide what is binary before the bytes do
- Lay the regions out again when an overlay opens mid-batch
- Give a row one character walk across all its runs
- Paint nothing for pointer motion that moved no mark
- Take the footer's second line only for a hint to fill
- Keep a hidden path from waking the watch
- Let a theme set the caret row's weight
- Hold a step down at the end of the diff
- Add a system palette built from the terminal's own colours
- Mark only the burst's last write, and never a directory
- Serve other agents and say noted when unregistered

## [0.50.1] - 2026-09-29

- Less CPU on an empty pane. After `git reset --hard` to a clean tree, the pane no longer recounts staged changes on every redraw.
- Internal: plain-writing rules for contributors. (#547)

## [0.50.0] - 2026-09-28

- Leave a note on a range of lines: press a line number and drag. The box opens under the last line and names the range, for example `path:12-15`. `Esc` during the drag cancels it.
- The agent's writes no longer animate over the diff, so a burst of writes no longer makes the pane blink. The pulse and the heat strip still show where they landed.
- The `m` settings menu labels each row with a short name: Follow changes, Left rail, Single file, File list only, Staged changes, Wrap lines, Notes, File icons, Path links, Save settings, Reset to defaults. Config file keys are unchanged.
- Less CPU while idle. A write to `.git/index` that changes no entry no longer starts a git status scan, and a scan over many untracked files is faster (164.6ms to 10.1ms over 6,000 files).
- Dependencies updated to their latest releases, including gix 0.88. The tinyvec version pin is removed.
- The mcs tech pack drops two fields mcs no longer reads, so the pack validates without warnings.
- Internal: a code comment rewritten.

## [0.49.0] - 2026-09-13

- Code in the agent's answer is drawn as code. Fenced blocks lose their fences and are syntax highlighted; words in backticks lose the backticks. Copying still gives the exact text the agent wrote.
- `O` switches between everything since a commit and that one commit alone. The header shows `only <id>`. In that view follow, notes, `a`, the sparkline and the pulse are off.

## [0.48.0] - 2026-09-11

- Press `B`, or click the position in the header, to open a list of places the pane can show: the working tree, the branch point, and every commit behind it. Pick one with the arrows and `Enter`. A `▾` after the position says the list is there.
- The mcs tech pack's description now says what vigia is.

## [0.47.0] - 2026-09-11

- Toggles can be remembered between runs: turn on `remember between runs` in the `m` menu (named `Save settings` since 0.50.0). `reset to defaults` restores the defaults.
- `m` opens a settings menu that shows every toggle and its current state. Change one with the arrows and `Space`, or with the mouse.
- Internal: the design decision behind the settings menu. No change to the pane. (#513)

## [0.46.0] - 2026-09-10

- `b` shows the diff since the branch point instead of the working tree. The header says where the pane is, for example `current` or `since main`.
- New `hide` setting in `~/.config/vigia/config`: a regular expression for paths to keep out of the pane, for example `hide = ^target/|\.lock$`. The header counts hidden files.
- An mcs tech pack installs the notes server and its hooks: `mcs pack add breferrari/vigia`, then `mcs sync --global`.
- Internal: repository documents that record events no longer count toward the prose byte budget. (#502)
- Internal: test suite checked for tests that compute their own expected value. (#500)

## [0.45.0] - 2026-09-10

- `o` shows the file list alone, without the diff. `overview = on` in the config file starts there.
- The `?` sheet starts with a short description of what the pane is.

## [0.44.0] - 2026-09-09

- Windows upgrade: the moved-aside binary always has one name, `vigia.exe.old`, and vigia deletes it on its next start. Upgrades no longer leave copies behind.
- A note box on a narrow pane now wraps its text to the box's real width. Before, text broke early and left empty columns.
- The README's Windows upgrade steps now rename the running binary instead of stopping the servers, so open agent sessions keep working.
- The header's total lines up with the `+` and `-` columns of the file rows.
- Internal: the release-notes filter keeps changes that name a key. (#487)

## [0.43.0] - 2026-09-09

- The header shows the total lines added and removed across all changed files.
- Point at a note's left side and click the `✕` to take the note back. The `?` sheet lists this.
- Drag-to-copy works inside tmux, with no tmux configuration.
- Dragging over a note copies the note and the agent's reply. The box's border copies nothing.
- The file list marks which files hold a note (`✎` waiting, `↳` answered, `✓` resolved), and the heat strip marks where in the file.
- A resolved note's answer now stays for a minute instead of a few seconds, and nothing animates while it stays.
- A note's box looks the same whether or not the agent answered, and the answer's arrow hangs from the box's left edge.
- Internal: the manual release checklist covers the copy paths. (#480)
- Internal: 0.42.0's notes corrected to list what it removed. (#470)

## [0.42.0] - 2026-09-08

- The masthead is removed. The churn band, the `m` key that showed it and the `masthead` setting in `~/.config/vigia/config` are all gone, and the rows the band took go back to the diff. The per-file sparkline and heat strip are unchanged.
- `vigia-core` drops `Churn`, `History::worktree_churn` and `View::worktree_churn` from its public API, which is why this is a minor rather than a patch.

## [0.41.0] - 2026-09-08

- The box arrives in a receipt's time, and the answer's stem waits for an answer

## [0.40.0] - 2026-09-08

- A resolved note shows the agent's line before it leaves, and a tab wraps where it draws

## [0.39.0] - 2026-09-07

- The note is enclosed, its answer descends from it, and the pane's motions move to the DSL
- The guard reads a release's notes, and stops refusing their path
- A release says what changed, and CHANGELOG.md lists every version

## [0.38.0] - 2026-09-07

### Changed

- Notes draw in six inks of their own, so a note reads as a note rather than as diff.
- The prompt line says what each note is waiting on.

## [0.37.0] - 2026-09-07

### Added

- Notes on a diff line. The line number becomes a note icon under the pointer, and the note draws in a bordered box under its line.
- `vigia mcp` serves those notes to a coding agent over stdio, from a store kept per worktree.
- Enter posts a note straight into the running session's socket.
- The pane wakes on its own when the agent writes to the note store.

### Fixed

- A file changed in both the staged and the unstaged run takes one note placement, not one per run.

## [0.36.0] - 2026-09-04

### Fixed

- A file's height is recounted when it settles rather than at the next event, so the scrollbar stops sizing itself against a file still being written.
- The scrollbar a wrapped diff draws when it is shorter than its region is now reachable by the pointer.

## [0.35.2] - 2026-09-04

### Changed

- The footer's text crossfades, eased at both ends and long enough to watch.

## [0.35.1] - 2026-09-04

### Changed

- Every footer voice moves on the glyph channel, and moves for long enough to see.

## [0.35.0] - 2026-09-04

### Added

- The pane says so when a newer version of `vigia` has been published.

### Changed

- The footer gets three voices, and each arrives and leaves in its own way.

## [0.34.0] - 2026-09-04

### Changed

- A change arrives by coalescing rather than appearing all at once.

## [0.33.1] - 2026-09-03

### Fixed

- A fresh dependency resolve no longer picks up tinyvec 1.13.0, which does not compile.

## [0.33.0] - 2026-09-03

### Changed

- Letting go of a drag sends the selected rows, so the separate `y` step is gone.
- `Esc` closes the gestures sheet.

### Fixed

- A page step and the scrollbar thumb count rows of the diff rather than rows of the pane.
- One entry that cannot be read is one entry, not a broken frame.

## [0.32.0] - 2026-09-03

### Added

- Drag over the diff to select rows, and `y` sends their real text rather than what the terminal happens to have on screen.
- `y` copies the caret file's path.
- The gestures sheet says that text can be selected, which had been true and undocumented.

### Fixed

- The masthead graph's spike no longer sits inside the band.

## [0.31.1] - 2026-08-26

### Fixed

- The caret mark stays on the last edited file.
- gix 0.87, off the version that needed a yanked crate.

## [0.31.0] - 2026-08-26

### Added

- `w` wraps a long line so it can be read to its end, capped at two rows.

## [0.30.3] - 2026-08-26

### Fixed

- A list that is entirely staged says so, and reads as staged.

## [0.30.2] - 2026-08-26

### Fixed

- A file is never drawn without the label of the run it belongs to.

## [0.30.1] - 2026-08-26

### Fixed

- The pane stops showing what is no longer there.

## [0.30.0] - 2026-08-26

### Added

- Theming. A theme file decides what the pane is allowed to look like, and every theme key has a documented row.
- File paths are clickable links in terminals that support OSC 8.

### Changed

- The showcase look becomes the default.
- Colour ramps interpolate in Oklab, so their steps read evenly.
- Block glyphs use octants on terminals known to draw them, chosen by terminal version.
- The diff colours follow the delta formula.

## [0.29.1] - 2026-08-25

### Changed

- The staged mark moves onto the kind letter, which gives a column back to the path.

## [0.29.0] - 2026-08-25

### Added

- `a` draws the staged run beside the unstaged one.

## [0.28.0] - 2026-08-25

### Added

- The pane starts in the view the reader configured rather than in the built-in default.

### Fixed

- The gestures sheet names the two gestures it had been leaving out.

## [0.27.0] - 2026-08-25

### Added

- `s` pins the diff to one file.
- `←` and `→` move between changed files.

### Fixed

- The gestures sheet swallows the key press that closes it, so the press no longer reaches the pane behind.

## [0.26.0] - 2026-08-24

### Added

- `r` toggles the left rail.

## [0.25.1] - 2026-08-24

### Fixed

- The gestures sheet pages, so a small pane stops dropping gestures in silence.

## [0.25.0] - 2026-08-24

### Changed

- The file list becomes a left rail beside the diff.

### Fixed

- The gestures sheet spends the width it has, so a short pane stops dropping the mouse group.

## [0.24.0] - 2026-08-22

### Fixed

- The churn band's yardstick stops being set by one loud burst, and the braille rung comes back with it.

## [0.23.0] - 2026-08-22

### Changed

- Follow lands on the change itself rather than on the filename above it.
- Under a level, the churn band draws at the block rung.

### Fixed

- A screenful of prose stops costing 100ms a frame.

## [0.22.0] - 2026-08-21

### Fixed

- The frame path stops parsing under a grammar nothing has compiled, so the first Markdown file in a session no longer costs half a second on the frame that draws it.

## [0.21.0] - 2026-08-21

### Changed

- The file list deepens on a tall pane.
- The sparkline's bucket count follows the pane width.

## [0.20.1] - 2026-08-19

### Fixed

- The vendored grammars ship their licence texts, not just their names.

## [0.20.0] - 2026-08-19

### Changed

- The grammar set becomes one vetted dump covering every modern language.

## [0.19.0] - 2026-08-18

### Changed

- The churn band runs under the scrollbar, and the track moves with it.
- The glance elements draw a level.

### Fixed

- The published crate carries the licence text.

## [0.18.0] - 2026-08-18

### Changed

- The glance elements become a graph.

## [0.17.0] - 2026-08-18

### Changed

- The sparkline draws twelve buckets of ten seconds.
- The churn band draws in columns rather than in cells.

## [0.16.0] - 2026-08-18

### Added

- A braille rung above the block ramp for the sparkline.

## [0.15.0] - 2026-08-17

### Changed

- The churn band gets its left bar and reaches the bar's own column.
- The header gets air, and the sigil gets a column of its own.

## [0.14.0] - 2026-08-17

### Changed

- The gestures sheet is opaque.

## [0.13.0] - 2026-08-17

### Changed

- The bottom bar keeps `q`, `f` and `?` and nothing else.

## [0.12.0] - 2026-08-17

### Added

- `?` opens a sheet of every gesture, over the pane.

## [0.11.1] - 2026-08-17

- Internal changes only. Nothing a user of the pane can see moved.

## [0.11.0] - 2026-08-17

### Changed

- The churn band starts hidden, and `m` is how it arrives.

## [0.10.0] - 2026-08-16

### Added

- The worktree churn band, in a masthead that names the branch.
- The glance row gets slices and a colour ramp.

## [0.9.0] - 2026-08-16

### Changed

- The pointer takes the bar's colour, and the caret's row takes the bold.

## [0.8.0] - 2026-08-16

### Added

- The scrollbar thumb and every listed file take a hover mark.

## [0.7.0] - 2026-08-16

### Added

- A hover mark on the scrollbars, and the takeover asks the terminal for focus events.

## [0.6.0] - 2026-08-16

### Changed

- A scroll lights one arrow on one bar.

## [0.5.0] - 2026-08-16

### Fixed

- A drag keeps the bar it started on, and a gesture in progress is lit.
- The scrollbar's track and its buttons were invisible, at 1.24:1 contrast.

## [0.4.0] - 2026-08-15

### Added

- The scrollbar grows a step button at each end, and one click is one step.

## [0.3.0] - 2026-08-15

### Changed

- A blank row closes every file's block but the last.
- The sigil stands off its line.
- The counters take the diff's green and red, and a zero keeps the grey.

## [0.2.1] - 2026-08-15

### Fixed

- The file list draws the rank the digit keys address.

## [0.2.0] - 2026-08-14

### Added

- `n` and `p` step a file, and the digit keys name a drawn row.
- `d` and `u` are the half page.

### Changed

- The pane stands back from its own edge, and its furniture does not.

## [0.1.0] - 2026-08-09

First public release. `vigia` shows the working tree diff in a terminal pane and redraws it as the tree changes.

### Added

- The working tree diff, fullscreen, redrawn on filesystem events rather than on a timer.
- Follow mode, on by default, so the newest change is scrolled to without being asked.
- Syntax highlighting, with the first frame drawn plain so startup stays imperceptible.
- A per-file heat strip and a sparkline, over a churn history bounded to 256 paths and 120 seconds.
- Keyboard and mouse scrolling, and a scrollbar.
- 256-colour and monochrome degradation paths.
- The terminal restored on every exit the process can observe, including an external kill.
- Legible at 40 columns.
- Prebuilt binaries for Linux, macOS and Windows, `cargo install vigia`, and a Homebrew tap.
